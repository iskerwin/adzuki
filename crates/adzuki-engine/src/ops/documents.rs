//! `beancount.ops.documents`: find documents under the `documents`
//! directories, and check that every document's file exists.

use rustc_hash::FxHashSet as HashSet;

use adzuki_core::data::{Directive, Error, ErrorKind, Kind, Meta};
use adzuki_core::{Date, FileId, Span, path};
use adzuki_syntax::options::{OptValue, is_valid_leaf, is_valid_root};
use unicode_normalization::UnicodeNormalization;

use super::{Context, Entries, Outcome, all_accounts, error};
use std::sync::Arc;

pub(super) fn process_documents(mut entries: Entries, ctx: &Context, _: Option<&str>) -> Outcome {
    let dirs: Vec<&str> = match ctx.options.get("documents") {
        Some(OptValue::List(list)) => list
            .iter()
            .filter_map(|v| match v {
                OptValue::Str(s) => Some(s.as_str()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    let mut errors = Vec::new();
    if !dirs.is_empty() {
        let accounts: HashSet<String> = all_accounts(&entries)
            .into_iter()
            .map(str::to_owned)
            .collect();
        let mut found = Vec::new();
        for dir in dirs {
            find_documents(
                &path::normalize(dir),
                ctx,
                &accounts,
                &mut found,
                &mut errors,
            );
        }
        entries.extend(found.into_iter().map(Arc::new));
        entries.sort_by_key(|d| d.sort_key());
    }
    Ok((entries, errors))
}

pub(super) fn verify_document_files_exist(
    entries: Entries,
    ctx: &Context,
    _: Option<&str>,
) -> Outcome {
    let errors = entries
        .iter()
        .filter_map(|e| match &e.kind {
            Kind::Document { filename, .. } if !ctx.fs.exists(filename) => Some(error(
                ErrorKind::DocumentError,
                &e.meta,
                format!("File does not exist: \"{filename}\""),
            )),
            _ => None,
        })
        .collect();
    Ok((entries, errors))
}

/// `account.is_valid`: a root and at least one more component.
pub(super) fn is_valid_account(s: &str) -> bool {
    s.split_once(':')
        .is_some_and(|(root, rest)| is_valid_root(root) && is_valid_leaf(rest))
}

/// `re.match(r"(\d\d\d\d)-(\d\d)-(\d\d).(.*)", name)`, ASCII digits only.
fn dated(name: &str) -> Option<(i64, i64, i64)> {
    let b = name.as_bytes();
    let digits = |r: std::ops::Range<usize>| -> Option<i64> {
        let s = name.get(r)?;
        s.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| s.parse().ok())?
    };
    if b.len() < 11 || b[4] != b'-' || b[7] != b'-' || b[10] == b'\n' {
        return None;
    }
    Some((digits(0..4)?, digits(5..7)?, digits(8..10)?))
}

fn find_documents(
    directory: &str,
    ctx: &Context,
    accounts: &HashSet<String>,
    found: &mut Vec<Directive>,
    errors: &mut Vec<Error>,
) {
    let directory = if path::is_absolute(directory) {
        directory.to_owned()
    } else {
        path::normalize(&path::join(path::dirname(ctx.filename), directory))
    };
    let meta = || Meta::new(ctx.filename, 0);
    if !ctx.fs.exists(&directory) {
        errors.push(error(
            ErrorKind::DocumentError,
            &meta(),
            format!("Document root '{directory}' does not exist"),
        ));
        return;
    }
    let Ok(walk) = ctx.fs.walk(&directory) else {
        return;
    };
    for dir in walk {
        let rel = dir.root.get(directory.len() + 1..).unwrap_or("");
        let account: String = rel.replace('/', ":").nfkc().collect();
        if !is_valid_account(&account) || !accounts.contains(&account) {
            continue;
        }
        for name in &dir.files {
            let Some((y, m, d)) = dated(name) else {
                continue;
            };
            let Some(date) = Date::new(y, m, d) else {
                errors.push(error(
                    ErrorKind::DocumentError,
                    &meta(),
                    format!("Invalid date on document file '{name}'"),
                ));
                continue;
            };
            found.push(Directive {
                date,
                meta: meta(),
                kind: Kind::Document {
                    account: account.clone(),
                    filename: path::join(&dir.root, name),
                    tags: Default::default(),
                    links: Default::default(),
                },
                span: Span {
                    file: FileId(0),
                    start: 0,
                    end: 0,
                },
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deviation 11: Python's `\\d` takes any Unicode digit; adzuki only ASCII.
    #[test]
    fn document_names_need_an_ascii_date() {
        assert_eq!(dated("2024-01-03.stmt.pdf"), Some((2024, 1, 3)));
        assert_eq!(dated("2024-01-03-x"), Some((2024, 1, 3)));
        assert_eq!(dated("2024-01-03"), None);
        assert_eq!(dated("2024-01-03\nx"), None);
        assert_eq!(dated("２０２４-01-03.pdf"), None);
        assert!(
            is_valid_account("Assets:Cash")
                && !is_valid_account("Assets")
                && !is_valid_account("assets:X")
        );
    }
}
