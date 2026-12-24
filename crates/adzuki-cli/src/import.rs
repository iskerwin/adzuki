//! `adzuki import`: statements to entries, as beangulp 0.2.0's `extract` command makes them with `CSVImporter`s
//! configured in a TOML file; entries the ledger already has are marked duplicates. The proposal is printed; with
//! `--write` the entries that aren't duplicates go into a file of the ledger, checked as `add` checks.

use adzuki_core::data::Directive;
use adzuki_engine::write::{self, Write};
use adzuki_engine::{FsSource, Stage, load};
use adzuki_import::print;
use adzuki_import::run::{self, Proposal};
use std::process::ExitCode;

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
    let config = run::config(&a.config)?;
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
    let Proposal {
        statements: extracted,
        failed,
        joined,
    } = run::propose(&config, &run::walk(&a.files), &ledger)?;
    for e in &failed {
        eprintln!("import: {e}");
    }
    let failed = failed.len();
    if joined > 0 {
        eprintln!("import: {joined} transfer(s) between the statements joined");
    }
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
    let texts: Vec<String> = accepted
        .iter()
        .map(|e| adzuki_edit::print::entry(e, false))
        .collect();
    let dated = accepted.iter().zip(&texts).map(|(e, t)| (e.date, &**t));
    let now = run::insert(was.as_deref().unwrap_or(""), dated);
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
