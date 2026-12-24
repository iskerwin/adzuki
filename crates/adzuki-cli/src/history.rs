//! `adzuki history` and `adzuki backup` (docs/planning.md). Neither changes the ledger or its repository.

use std::path::PathBuf;
use std::process::ExitCode;

use adzuki_core::path;
use adzuki_engine::{FsSource, Parsed, Stage, load};
use adzuki_history::{
    Change, Commit, Entry, Repo, backup as zip, blame, compare, history, load_at,
};
use adzuki_query::render::json_string as js;

use crate::plan::table;

#[derive(clap::Args)]
pub struct Common {
    ledger: String,
    /// JSON instead of text.
    #[arg(long)]
    json: bool,
}

#[derive(clap::Subcommand)]
pub enum History {
    /// The commits that changed the ledger's files, the latest first.
    Log {
        #[command(flatten)]
        common: Common,
        /// How many at most.
        #[arg(long, default_value_t = 30)]
        most: usize,
    },
    /// Every change to one entry, back to the commit that added it.
    Entry {
        #[command(flatten)]
        common: Common,
        /// A line of the entry: `LINE` of the main file, or `FILE:LINE`, relative to it.
        place: String,
    },
    /// The commit that last touched each entry of a file.
    Blame {
        #[command(flatten)]
        common: Common,
        /// The file, relative to the main file; default the main file.
        file: Option<String>,
    },
    /// The entries and the balances that differ between two commits, or a commit and the files as they are.
    Diff {
        #[command(flatten)]
        common: Common,
        /// The commit before; default the last one.
        #[arg(default_value = "HEAD")]
        before: String,
        /// The commit after; default the files on disk.
        after: Option<String>,
    },
}

/// The repository and the ledger's path in it.
fn open(ledger: &str) -> Result<(Repo, String), String> {
    Repo::of(&path::normalize(&crate::absolute(ledger)))
}

pub fn run(h: History) -> ExitCode {
    let out = match h {
        History::Log { common, most } => log(&common, most),
        History::Entry { common, place } => entry(&common, &place),
        History::Blame { common, file } => who(&common, file.as_deref()),
        History::Diff {
            common,
            before,
            after,
        } => diff(&common, &before, after.as_deref()),
    };
    out.unwrap_or_else(|e| {
        eprintln!("adzuki: {e}");
        ExitCode::from(2)
    })
}

fn load_disk(root: &str) -> Parsed {
    load(root, &FsSource, Stage::Full)
}

/// What follows is told of the files read only.
fn lacking(which: &str, unread: &[String]) {
    if !unread.is_empty() {
        eprintln!(
            "adzuki: {which} lacks files it includes: {}",
            unread.join(", ")
        );
    }
}

fn commit_json(c: Option<&Commit>) -> String {
    c.map_or_else(
        || "null".to_owned(),
        |c| {
            format!(
                "{{\"id\":{},\"author\":{},\"date\":{},\"subject\":{}}}",
                js(&c.id),
                js(&c.author),
                js(&c.date),
                js(&c.subject)
            )
        },
    )
}

fn entry_json(e: Option<&Entry>) -> String {
    e.map_or_else(
        || "null".to_owned(),
        |e| {
            format!(
                "{{\"file\":{},\"line\":{},\"date\":{},\"kind\":{},\"text\":{}}}",
                js(&e.file),
                e.line,
                js(&e.date.to_string()),
                js(e.kind),
                js(&e.text)
            )
        },
    )
}

fn log(c: &Common, most: usize) -> Result<ExitCode, String> {
    let (repo, root) = open(&c.ledger)?;
    let ledger = load_disk(&root);
    let mut files: Vec<&str> = ledger.files.iter().map(|f| &*f.path).collect();
    if files.is_empty() {
        files.push(&root);
    }
    let all = repo.log(&files, 0, most)?;
    if c.json {
        let all: Vec<String> = all.iter().map(|c| commit_json(Some(c))).collect();
        println!("[{}]", all.join(","));
    } else {
        let rows: Vec<Vec<String>> = (all.iter())
            .map(|c| {
                vec![
                    c.short().to_owned(),
                    c.date.clone(),
                    c.author.clone(),
                    c.subject.clone(),
                ]
            })
            .collect();
        table(&rows, &[]);
    }
    Ok(ExitCode::SUCCESS)
}

/// The change as `-` and `+` lines, those in both once.
fn lines(c: &Change) {
    let text = |e: &Option<Entry>| e.as_ref().map_or(String::new(), |e| e.text.clone());
    for (mark, l) in adzuki_history::lines(&text(&c.before), &text(&c.after)) {
        println!("  {mark} {l}");
    }
}

fn entry(c: &Common, place: &str) -> Result<ExitCode, String> {
    let (repo, root) = open(&c.ledger)?;
    let (file, line) = place.rsplit_once(':').unwrap_or(("", place));
    let line: u32 = (line.parse()).map_err(|_| format!("{place:?} is not FILE:LINE"))?;
    let file = match file {
        "" => root.clone(),
        f => path::normalize(&path::join(path::dirname(&root), f)),
    };
    let ledger = load_disk(&root);
    lacking("the ledger", &ledger.unread);
    let files: Vec<(&str, &str)> = (ledger.files.iter())
        .map(|f| (&*f.path, &*f.text))
        .collect();
    let steps = history(&repo, &files, &file, line)?;
    if c.json {
        let all: Vec<String> = (steps.iter())
            .map(|s| {
                format!(
                    "{{\"commit\":{},\"before\":{},\"after\":{}}}",
                    commit_json(s.commit.as_ref()),
                    entry_json(s.change.before.as_ref()),
                    entry_json(s.change.after.as_ref())
                )
            })
            .collect();
        println!("[{}]", all.join(","));
        return Ok(ExitCode::SUCCESS);
    }
    if steps.is_empty() {
        println!("no change found: a change older than the history here, or one git doesn't have");
    }
    for s in &steps {
        match &s.commit {
            Some(c) => println!("{}  {}  {}  {}", c.short(), c.date, c.author, c.subject),
            None => println!("not committed"),
        }
        lines(&s.change);
        println!();
    }
    Ok(ExitCode::SUCCESS)
}

fn who(c: &Common, file: Option<&str>) -> Result<ExitCode, String> {
    let (repo, root) = open(&c.ledger)?;
    let file = file.map_or_else(
        || root.clone(),
        |f| path::normalize(&path::join(path::dirname(&root), f)),
    );
    let text = std::fs::read_to_string(&file).map_err(|e| format!("{file}: {e}"))?;
    let all = blame(&repo, &file, &text)?;
    if c.json {
        let all: Vec<String> = (all.iter())
            .map(|b| {
                format!(
                    "{{\"entry\":{},\"commit\":{}}}",
                    entry_json(Some(&b.entry)),
                    commit_json(b.commit.as_ref())
                )
            })
            .collect();
        println!("[{}]", all.join(","));
        return Ok(ExitCode::SUCCESS);
    }
    let rows: Vec<Vec<String>> = (all.iter())
        .map(|b| {
            let c = b.commit.as_ref();
            vec![
                c.map_or("-", |c| c.short()).to_owned(),
                c.map_or("", |c| &c.date).to_owned(),
                c.map_or("not committed", |c| &c.author).to_owned(),
                b.entry.line.to_string(),
                b.entry.head().to_owned(),
            ]
        })
        .collect();
    table(&rows, &[3]);
    Ok(ExitCode::SUCCESS)
}

fn diff(c: &Common, before: &str, after: Option<&str>) -> Result<ExitCode, String> {
    let (repo, root) = open(&c.ledger)?;
    let old = load_at(&repo, &root, &repo.commit(before)?)?;
    let new = match after {
        Some(a) => load_at(&repo, &root, &repo.commit(a)?)?,
        None => load_disk(&root),
    };
    let d = compare(&old, &new);
    lacking("the version before", &d.unread[0]);
    lacking("the version after", &d.unread[1]);
    if c.json {
        let entries: Vec<String> = (d.entries.iter())
            .map(|c| {
                format!(
                    "{{\"before\":{},\"after\":{}}}",
                    entry_json(c.before.as_ref()),
                    entry_json(c.after.as_ref())
                )
            })
            .collect();
        let balances = d.balances.as_ref().map_or_else(
            || "null".to_owned(),
            |all| {
                let all: Vec<String> = (all.iter())
                    .map(|b| {
                        format!(
                            "{{\"account\":{},\"currency\":{},\"before\":{},\"after\":{}}}",
                            js(&b.account),
                            js(&b.currency),
                            js(&b.before.to_string()),
                            js(&b.after.to_string())
                        )
                    })
                    .collect();
                format!("[{}]", all.join(","))
            },
        );
        println!(
            "{{\"entries\":[{}],\"balances\":{balances},\"errors\":[{},{}]}}",
            entries.join(","),
            d.errors[0],
            d.errors[1]
        );
    } else {
        for c in &d.entries {
            let e = c.after.as_ref().or(c.before.as_ref());
            let Some(e) = e else { continue };
            let word = match (&c.before, &c.after) {
                (None, _) => "added",
                (_, None) => "deleted",
                _ => "changed",
            };
            println!("{word}  {}:{}", e.file, e.line);
            lines(c);
            println!();
        }
        match &d.balances {
            Some(all) => {
                let rows: Vec<Vec<String>> = (all.iter())
                    .map(|b| {
                        let by = b.after - b.before;
                        let sign = if by.is_sign_negative() { "" } else { "+" };
                        vec![
                            b.account.clone(),
                            b.before.to_string(),
                            b.after.to_string(),
                            format!("{sign}{by}"),
                            b.currency.clone(),
                        ]
                    })
                    .collect();
                table(&rows, &[1, 2, 3]);
            }
            None => eprintln!("adzuki: balances are not compared, as a version lacks files"),
        }
    }
    // a version without some of its files: what is shown isn't all
    Ok(ExitCode::from(u8::from(d.balances.is_none())))
}

#[derive(clap::Args)]
pub struct Backup {
    ledger: String,
    /// The zip file to write, which must not exist yet; default the ledger's name and the date, in the current folder.
    #[arg(long)]
    output: Option<PathBuf>,
}

pub fn backup(b: &Backup) -> ExitCode {
    let made = || -> Result<ExitCode, String> {
        let root = path::normalize(&crate::absolute(&b.ledger));
        let ledger = load_disk(&root);
        if ledger.files.is_empty() {
            return Err(format!("{root} can't be read"));
        }
        let c = zip::contents(&ledger);
        let to = b.output.clone().unwrap_or_else(|| {
            let name = root.rsplit('/').next().unwrap_or("ledger");
            let name = name.rsplit_once('.').map_or(name, |(n, _)| n);
            PathBuf::from(format!("{name}-{}.zip", crate::add::today()))
        });
        zip::create(&c, &to)?;
        println!("{}: {} files", to.display(), c.files.len());
        for m in &c.missing {
            eprintln!("adzuki: not in the backup, as it can't be read: {m}");
        }
        Ok(ExitCode::from(u8::from(!c.missing.is_empty())))
    };
    made().unwrap_or_else(|e| {
        eprintln!("adzuki: {e}");
        ExitCode::from(2)
    })
}
