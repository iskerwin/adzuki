//! `adzuki check`.

use std::collections::BTreeMap;
use std::io::Write;
use std::process::ExitCode;

use adzuki_diag::{Diagnostic, Lang, diagnose, render};
use adzuki_edit::TextEdit;
use adzuki_engine::{FsSource, Stage, load};

pub fn run(ledger: &str, format: &str, lang: Option<&str>, fix: bool) -> ExitCode {
    let root = adzuki_core::path::normalize(&crate::absolute(ledger));
    let lang = match lang {
        Some("zh") => Lang::Zh,
        Some(_) => Lang::En,
        None => Lang::from_env(),
    };
    let mut loaded = load(&root, &FsSource, Stage::Full);
    if fix {
        let ds = diagnose(&loaded);
        match apply_safe_fixes(&ds) {
            Ok(0) => {}
            Ok(n) => {
                eprintln!("fixed {n} file(s)");
                loaded = load(&root, &FsSource, Stage::Full);
            }
            Err(e) => {
                eprintln!("check: {e}");
                return ExitCode::FAILURE;
            }
        }
    }
    let mut out = std::io::stdout().lock();
    match format {
        "beancount" => {
            for e in &loaded.errors {
                let _ = writeln!(out, "{}:{}: {}\n", e.file, e.line, e.message);
            }
        }
        "json" => {
            let v = adzuki_rava::api::errors(&loaded);
            let _ = writeln!(
                out,
                "{}",
                serde_json::to_string_pretty(&v).unwrap_or_default()
            );
        }
        _ => {
            let base = root.rsplit_once('/').map_or("", |(d, _)| d);
            let ds = diagnose(&loaded);
            for d in &ds {
                let _ = writeln!(out, "{}", render(d, &loaded, base, lang));
            }
            if !ds.is_empty() {
                let n = ds.len();
                let _ = writeln!(
                    out,
                    "{}",
                    match lang {
                        Lang::En => format!("{n} error{}", if n == 1 { "" } else { "s" }),
                        Lang::Zh => format!("{n} 个错误"),
                    }
                );
            }
        }
    }
    if loaded.errors.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Applies each safe fix once: a declaration needed in several places is written once, on the earliest date.
fn apply_safe_fixes(ds: &[Diagnostic]) -> Result<usize, String> {
    // key: the file and the declaration without its date; value: the earliest edit
    let mut chosen: BTreeMap<(String, String), TextEdit> = BTreeMap::new();
    for (file, e) in ds
        .iter()
        .flat_map(|d| &d.fixes)
        .filter(|f| f.safe)
        .flat_map(|f| &f.edits)
    {
        let body = e.text.trim();
        let key = (file.clone(), body.get(11..).unwrap_or(body).to_owned());
        match chosen.get(&key) {
            Some(old) if old.text.trim() <= body => {}
            _ => {
                chosen.insert(key, e.clone());
            }
        }
    }
    let mut by_file: BTreeMap<String, Vec<TextEdit>> = BTreeMap::new();
    for ((file, _), e) in chosen {
        by_file.entry(file).or_default().push(e);
    }
    for (file, edits) in &by_file {
        let text = std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
        // several declarations inserted at one place go in date order
        let mut edits = edits.clone();
        edits.sort_by(|a, b| (a.range.start, &a.text).cmp(&(b.range.start, &b.text)));
        let mut merged: Vec<TextEdit> = Vec::new();
        for e in edits {
            match merged.last_mut() {
                Some(last) if last.range == e.range && e.range.is_empty() => {
                    last.text = format!("{}{}", last.text, e.text.trim_start_matches('\n'));
                }
                _ => merged.push(e),
            }
        }
        std::fs::write(file, adzuki_edit::apply(&text, &merged))
            .map_err(|e| format!("{file}: {e}"))?;
    }
    Ok(by_file.len())
}
