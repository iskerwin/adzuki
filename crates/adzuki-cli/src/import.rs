//! `adzuki import`: statements to entries, as beangulp 0.2.0's `extract` command makes them with `CSVImporter`s
//! configured in a TOML file; entries the ledger already has are marked duplicates. The proposal is printed; with
//! `--write` the entries that aren't duplicates go into a file of the ledger, checked as `add` checks.

use adzuki_core::data::Directive;
use adzuki_edit::apply;
use adzuki_edit::intent::insert_dated;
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
    if accepted.is_empty() {
        eprintln!("import: nothing to write");
        return Ok(code);
    }
    let target = crate::ledger_write::target(root, file);
    let mut new = crate::ledger_write::read(&target)?;
    for e in &accepted {
        new = apply(
            &new,
            &[insert_dated(
                &new,
                e.date,
                &adzuki_edit::print::entry(e, false),
            )],
        );
    }
    let change = crate::ledger_write::prepare(root, &target, new)?;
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
    change.commit()?;
    eprintln!("import: {} entries written to {target}", accepted.len());
    Ok(code)
}
