//! `adzuki import`: statements to entries, as beangulp 0.2.0's `extract` command makes them with `CSVImporter`s
//! configured in a TOML file; entries the ledger already has are marked duplicates. The proposal is printed; with
//! `--write` the entries that aren't duplicates go into a file of the ledger, checked as `add` checks.

use adzuki_core::data::Directive;
use adzuki_edit::apply;
use adzuki_edit::intent::insert_dated;
use adzuki_engine::write::{self, Write};
use adzuki_engine::{FsSource, Stage, load};
use adzuki_import::{Config, deduplicate, print, rules};
use std::process::ExitCode;

/// beangulp skips a file larger than this.
const TOO_LARGE: u64 = 8 * 1024 * 1024;

#[derive(clap::Args)]
pub struct Args {
    /// Statements, or folders of them.
    #[arg(required = true)]
    files: Vec<String>,
    /// The importers.
    #[arg(short, long)]
    config: String,
    /// The ledger whose entries mark duplicates.
    #[arg(short, long)]
    existing: Option<String>,
    /// Writes the entries that aren't duplicates into this file of the ledger (relative to its main file).
    #[arg(long, requires = "existing")]
    write: Option<String>,
    /// Writes even when the entries add errors.
    #[arg(long, requires = "write")]
    force: bool,
    /// Asks about each entry before writing: y writes it, n leaves it out, a writes it and every one after it, q
    /// stops and writes nothing. Answers are read from standard input, one a line; its end is q.
    #[arg(long, requires = "write")]
    review: bool,
}

/// Files under each path: a folder walked with its names sorted, a file as given.
fn walk(paths: &[String]) -> Vec<String> {
    fn folder(dir: &std::path::Path, out: &mut Vec<String>) {
        let Ok(read) = std::fs::read_dir(dir) else {
            return;
        };
        let mut items: Vec<_> = read.flatten().map(|e| e.path()).collect();
        items.sort();
        let (dirs, files): (Vec<_>, Vec<_>) = items.into_iter().partition(|p| p.is_dir());
        out.extend(files.iter().map(|f| f.to_string_lossy().into_owned()));
        for d in dirs {
            folder(&d, out);
        }
    }
    let mut out = Vec::new();
    for p in paths {
        // click's `resolve_path`: the real path, symbolic links followed
        let real = std::fs::canonicalize(p)
            .map_or_else(|_| p.clone(), |r| r.to_string_lossy().into_owned());
        let path = std::path::Path::new(&real);
        if path.is_dir() {
            folder(path, &mut out);
        } else {
            out.push(real);
        }
    }
    out
}

pub fn run(a: Args) -> ExitCode {
    match import(a) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("import: {e}");
            ExitCode::FAILURE
        }
    }
}

fn import(a: Args) -> Result<ExitCode, String> {
    // beangulp's arguments must exist (click's `exists=True`): usage, before anything is read
    for p in a.files.iter().chain(&a.existing) {
        if std::fs::metadata(p).is_err() {
            eprintln!("import: {p}: no such file or folder");
            return Ok(ExitCode::from(2));
        }
    }
    let text = std::fs::read_to_string(&a.config).map_err(|e| format!("{}: {e}", a.config))?;
    let config = Config::parse(&text).map_err(|e| format!("{}: {e}", a.config))?;
    let names: Vec<String> = config.importers.iter().map(|i| i.name.clone()).collect();
    let compiled =
        rules::compile(&config.rules, &names).map_err(|e| format!("{}: {e}", a.config))?;
    let root = a
        .existing
        .as_ref()
        .map(|l| adzuki_core::path::normalize(&crate::absolute(l)));
    let ledger = match &root {
        Some(r) => {
            let loaded = load(r, &FsSource, Stage::Full);
            if a.write.is_some() && !loaded.unread.is_empty() {
                return Err(format!(
                    "not writing: {} files of {r} weren't read: {}",
                    loaded.unread.len(),
                    loaded.unread.join(", ")
                ));
            }
            loaded.directives
        }
        None => Vec::new(),
    };
    let mut failed = 0;
    let mut statements = Vec::new();
    for path in walk(&a.files) {
        if std::fs::metadata(&path).is_ok_and(|m| m.len() > TOO_LARGE) {
            continue;
        }
        let found = config.identify(&path).and_then(|i| match i {
            None => Ok(None),
            Some(i) => {
                let bytes = std::fs::read(&path).map_err(|e| format!("{path}: {e}"))?;
                let entries =
                    adzuki_import::extract(i, &path, &bytes).map_err(|e| format!("{path}: {e}"))?;
                Ok(Some((path.clone(), i.account.clone(), entries)))
            }
        });
        match found {
            Ok(Some(s)) => statements.push(s),
            Ok(None) => {}
            Err(e) => {
                eprintln!("import: {e}");
                failed += 1;
            }
        }
    }
    let mut extracted = deduplicate(statements, &ledger);
    // one payment on two statements made one entry, before rules give either side another account
    if let Some(t) = &config.transfers {
        let joined = adzuki_import::transfers::join(t, &mut extracted, &ledger);
        if joined > 0 {
            eprintln!("import: {joined} transfer(s) between the statements joined");
        }
    }
    // rules after the marking, as a beangulp hook runs (see `rules`)
    rules::apply(&compiled, &mut extracted, |path| {
        config
            .identify(path)
            .ok()
            .flatten()
            .map(|i| i.name.clone())
            .unwrap_or_default()
    });
    print!("{}", print(&extracted));
    let code = if failed > 0 {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    };

    let (Some(root), Some(file)) = (&root, &a.write) else {
        return Ok(code);
    };
    if failed > 0 {
        eprintln!("import: not written; {failed} statement(s) couldn't be read");
        return Ok(code);
    }
    let accepted: Vec<&Directive> = extracted
        .iter()
        .flat_map(|x| &x.entries)
        .filter(|(_, dup)| dup.is_none())
        .map(|(e, _)| e)
        .collect();
    let accepted = if a.review {
        match review(accepted) {
            Some(kept) => kept,
            None => {
                eprintln!("import: stopped; nothing written");
                return Ok(code);
            }
        }
    } else {
        accepted
    };
    if accepted.is_empty() {
        eprintln!("import: nothing to write");
        return Ok(code);
    }
    let target = write::target(root, file);
    let was = write::read(&target)?;
    let mut now = was.clone().unwrap_or_default();
    for e in &accepted {
        now = apply(
            &now,
            &[insert_dated(
                &now,
                e.date,
                &adzuki_edit::print::entry(e, false),
            )],
        );
    }
    let change = write::prepare(
        root,
        vec![Write {
            path: target.clone(),
            was,
            now,
        }],
    )?;
    for e in &change.added {
        eprintln!("{}:{}: {}", e.file, e.line, e.message);
    }
    if !change.added.is_empty() && !a.force {
        eprintln!(
            "import: not written; the entries add {} error(s) (--force writes them anyway)",
            change.added.len()
        );
        return Ok(ExitCode::FAILURE);
    }
    change.commit().map_err(|e| e.to_string())?;
    eprintln!("import: {} entries written to {target}", accepted.len());
    Ok(code)
}

/// The entries the person accepts, asked one by one on standard error, answered on standard input; `None` when they
/// stop (q, or the input ends).
fn review(entries: Vec<&Directive>) -> Option<Vec<&Directive>> {
    use std::io::{BufRead, Write};
    let stdin = std::io::stdin();
    let mut lines = stdin.lock().lines();
    let mut kept = Vec::new();
    let total = entries.len();
    let mut all = false;
    for (n, e) in entries.into_iter().enumerate() {
        if all {
            kept.push(e);
            continue;
        }
        loop {
            eprint!(
                "\n{}\nWrite this entry ({} of {total})? [y]es, [n]o, [a]ll from here, [q]uit without writing: ",
                adzuki_edit::print::entry(e, false).trim_end(),
                n + 1
            );
            let _ = std::io::stderr().flush();
            let answer = lines.next()?.ok()?;
            match answer.trim() {
                "y" | "yes" => {
                    kept.push(e);
                    break;
                }
                "n" | "no" => break,
                "a" | "all" => {
                    kept.push(e);
                    all = true;
                    break;
                }
                "q" | "quit" => return None,
                _ => eprintln!("y, n, a or q"),
            }
        }
    }
    eprintln!();
    Some(kept)
}
