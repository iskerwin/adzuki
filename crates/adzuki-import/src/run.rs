//! One run over statements, the same for `adzuki import` and Rava's import page: the files, the entries they propose,
//! and the accepted ones put into a file's text.

use std::sync::Arc;

use adzuki_core::Date;
use adzuki_core::data::Directive;
use adzuki_edit::intent::insert_dated;

use crate::{Config, Extracted, deduplicate, extract, rules, transfers};

/// beangulp skips a file larger than this.
pub const TOO_LARGE: u64 = 8 * 1024 * 1024;

/// The configuration in a file, its rules checked.
pub fn config(path: &str) -> Result<Config, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    parse(&text).map_err(|e| format!("{path}: {e}"))
}

/// A configuration's text, its rules with it.
pub fn parse(text: &str) -> Result<Config, String> {
    let config = Config::parse(text)?;
    compiled(&config)?;
    Ok(config)
}

fn compiled(config: &Config) -> Result<Vec<rules::Compiled<'_>>, String> {
    let names: Vec<String> = config.importers.iter().map(|i| i.name.clone()).collect();
    rules::compile(&config.rules, &names)
}

/// Files under each path: a folder walked with its names sorted, a file as given.
pub fn walk(paths: &[String]) -> Vec<String> {
    fn folder(dir: &std::path::Path, out: &mut Vec<String>) {
        let Ok(read) = std::fs::read_dir(dir) else {
            return;
        };
        let mut items: Vec<_> = read.flatten().map(|e| e.path()).collect();
        items.sort();
        let (dirs, files): (Vec<_>, Vec<_>) = items.into_iter().partition(|p| p.is_dir());
        // what Excel puts beside a workbook that is open
        let lock = |f: &&std::path::PathBuf| {
            f.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("~$"))
        };
        let files = files.iter().filter(|f| !lock(f));
        out.extend(files.map(|f| f.to_string_lossy().into_owned()));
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

/// What the statements propose.
pub struct Proposal {
    pub statements: Vec<Extracted>,
    /// Why each statement that couldn't be read couldn't.
    pub failed: Vec<String>,
    /// How many transfers seen on two statements were made one entry.
    pub joined: usize,
}

/// The entries of `files` (those no importer takes are passed over), against the ledger's.
pub fn propose(
    config: &Config,
    files: &[String],
    ledger: &[Arc<Directive>],
) -> Result<Proposal, String> {
    let rules = compiled(config)?;
    let mut failed = Vec::new();
    let mut statements = Vec::new();
    for path in files {
        if std::fs::metadata(path).is_ok_and(|m| m.len() > TOO_LARGE) {
            continue;
        }
        let found = config.identify(path).and_then(|i| match i {
            None => Ok(None),
            Some(i) => {
                let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
                let entries = extract(i, path, &bytes).map_err(|e| format!("{path}: {e}"))?;
                Ok(Some((path.clone(), i.account.clone(), entries)))
            }
        });
        match found {
            Ok(Some(s)) => statements.push(s),
            Ok(None) => {}
            Err(e) => failed.push(e),
        }
    }
    let mut statements = deduplicate(statements, ledger);
    // one payment on two statements made one entry, before rules give either side another account
    let joined = config
        .transfers
        .as_ref()
        .map_or(0, |t| transfers::join(t, &mut statements, ledger));
    // rules after the marking, as a beangulp hook runs (see `rules`)
    rules::apply(&rules, &mut statements, |path| {
        let i = config.identify(path).ok().flatten();
        i.map(|i| i.name.clone()).unwrap_or_default()
    });
    Ok(Proposal {
        statements,
        failed,
        joined,
    })
}

/// `src` with entries put in by date, one after another.
pub fn insert<'a>(src: &str, entries: impl IntoIterator<Item = (Date, &'a str)>) -> String {
    let mut now = src.to_owned();
    for (date, text) in entries {
        now = adzuki_edit::apply(&now, &[insert_dated(&now, date, text)]);
    }
    now
}
