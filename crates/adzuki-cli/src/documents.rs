//! `adzuki documents` (docs/planning.md). It writes only the texts it read, in the user's cache folder.

use std::process::ExitCode;

use adzuki_core::data::Kind;
use adzuki_core::{Date, path};
use adzuki_engine::{FsSource, Parsed, Stage, load};
use adzuki_papers::{By, Cache, Entries, Facts, Failed, linked, readable, snippet};
use adzuki_query::render::json_string as js;

use crate::plan::table;

#[derive(clap::Subcommand)]
pub enum Documents {
    /// The text of one file: a PDF's own, or what is recognized in a scan or a picture.
    Text { file: String },
    /// The ledger's documents that have all the words.
    Search {
        ledger: String,
        #[arg(required = true)]
        words: Vec<String>,
        /// JSON instead of text.
        #[arg(long)]
        json: bool,
    },
    /// The entry each document is linked to, or those its text fits best.
    Match {
        ledger: String,
        /// Only this file, which needn't be a document of the ledger yet.
        file: Option<String>,
        /// JSON instead of text.
        #[arg(long)]
        json: bool,
    },
    /// Forget every text read.
    Clear,
}

struct Paper {
    file: String,
    account: String,
    date: Option<Date>,
}

fn papers(ledger: &Parsed) -> Vec<Paper> {
    let all = ledger.directives.iter().filter_map(|d| match &d.kind {
        Kind::Document {
            account, filename, ..
        } => Some(Paper {
            file: filename.clone(),
            account: account.clone(),
            date: Some(d.date),
        }),
        _ => None,
    });
    all.collect()
}

fn cache() -> Result<Cache, String> {
    Cache::user().ok_or_else(|| "there is no cache folder: set ADZUKI_CACHE".to_owned())
}

/// A document's text; nothing when it has none. A missing program ends it all.
fn read(cache: &Cache, file: &str) -> Result<Option<String>, String> {
    if !readable(file) {
        return Ok(None);
    }
    match cache.read(file) {
        Ok(t) if t.by == By::Nothing => {
            eprintln!("adzuki: {file}: {}", t.text);
            Ok(None)
        }
        Ok(t) => Ok(Some(t.text)),
        Err(e @ Failed::Missing(_)) => Err(e.to_string()),
        Err(e) => {
            eprintln!("adzuki: {file}: {e}");
            Ok(None)
        }
    }
}

fn open(ledger: &str) -> Result<(Parsed, String), String> {
    let root = path::normalize(&crate::absolute(ledger));
    let ledger = load(&root, &FsSource, Stage::Full);
    if ledger.files.is_empty() {
        return Err(format!("{root} can't be read"));
    }
    if !ledger.unread.is_empty() {
        eprintln!(
            "adzuki: the ledger lacks files it includes: {}",
            ledger.unread.join(", ")
        );
    }
    Ok((ledger, root))
}

pub fn run(d: Documents) -> ExitCode {
    let done = match d {
        Documents::Text { file } => text(&file),
        Documents::Search {
            ledger,
            words,
            json,
        } => search(&ledger, &words.join(" "), json),
        Documents::Match { ledger, file, json } => fits(&ledger, file.as_deref(), json),
        Documents::Clear => cache().map(|c| {
            println!("{} texts forgotten", c.clear());
            ExitCode::SUCCESS
        }),
    };
    done.unwrap_or_else(|e| {
        eprintln!("adzuki: {e}");
        ExitCode::from(2)
    })
}

fn text(file: &str) -> Result<ExitCode, String> {
    let t = cache()?
        .read(&path::normalize(&crate::absolute(file)))
        .map_err(|e| format!("{file}: {e}"))?;
    if t.by == By::Nothing {
        return Err(format!("{file}: {}", t.text));
    }
    println!("{}", t.text.trim_end());
    Ok(ExitCode::SUCCESS)
}

fn search(ledger: &str, words: &str, json: bool) -> Result<ExitCode, String> {
    let (ledger, root) = open(ledger)?;
    let cache = cache()?;
    let mut found = Vec::new();
    for p in papers(&ledger) {
        let Some(text) = read(&cache, &p.file)? else {
            continue;
        };
        if let Some(s) = snippet(&text, words) {
            found.push((p, s));
        }
    }
    if json {
        let all: Vec<String> = (found.iter())
            .map(|(p, s)| {
                format!(
                    "{{\"file\":{},\"account\":{},\"text\":{}}}",
                    js(&p.file),
                    js(&p.account),
                    js(s)
                )
            })
            .collect();
        println!("[{}]", all.join(","));
    } else {
        let base = path::dirname(&root);
        let rows: Vec<Vec<String>> = (found.into_iter())
            .map(|(p, s)| vec![path::relative(&p.file, base), s])
            .collect();
        table(&rows, &[]);
    }
    Ok(ExitCode::SUCCESS)
}

fn fits(ledger: &str, file: Option<&str>, json: bool) -> Result<ExitCode, String> {
    let (ledger, root) = open(ledger)?;
    let cache = cache()?;
    let mut all = papers(&ledger);
    if let Some(f) = file {
        let f = path::normalize(&crate::absolute(f));
        all.retain(|p| p.file == f);
        if all.is_empty() {
            all.push(Paper {
                file: f,
                account: String::new(),
                date: None,
            });
        }
    }
    let own = linked(&ledger.directives);
    let entries = Entries::new(&ledger.directives, &own);
    let base = path::dirname(&root);
    let (mut rows, mut objects) = (Vec::new(), Vec::new());
    for p in all {
        let (word, found) = if let Some(l) = own.get(&p.file) {
            ("linked", l.clone())
        } else {
            let text = read(&cache, &p.file)?;
            let facts = text.map(|t| Facts::new(&t)).unwrap_or_default();
            let found = entries.of(&facts, &p.account, p.date);
            let found: Vec<usize> = found.into_iter().map(|f| f.entry).collect();
            let word = if found.is_empty() { "none" } else { "fits" };
            (word, found)
        };
        let place = |i: &usize| {
            let m = &ledger.directives[*i].meta;
            format!("{}:{}", m.file, m.line)
        };
        if json {
            let places: Vec<String> = found.iter().map(|i| js(&place(i))).collect();
            objects.push(format!(
                "{{\"file\":{},\"state\":{},\"entries\":[{}]}}",
                js(&p.file),
                js(word),
                places.join(",")
            ));
            continue;
        }
        let name = path::relative(&p.file, base);
        if found.is_empty() {
            rows.push(vec![name.clone(), word.to_owned()]);
        }
        for i in &found {
            let d = &ledger.directives[*i];
            let title = match &d.kind {
                Kind::Transaction {
                    payee, narration, ..
                } => match payee {
                    Some(p) => format!("{p} {narration}"),
                    None => narration.clone(),
                },
                _ => String::new(),
            };
            let at = format!("{}:{}", path::relative(&d.meta.file, base), d.meta.line);
            rows.push(vec![
                name.clone(),
                word.to_owned(),
                d.date.to_string(),
                title,
                at,
            ]);
        }
    }
    if json {
        println!("[{}]", objects.join(","));
    } else {
        table(&rows, &[]);
    }
    Ok(ExitCode::SUCCESS)
}
