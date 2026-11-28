//! What `beancount.loader` does after booking: run the plugins
//! (`run_transformations`), then the validations.
//!
//! Plugins are native. The built-in ones run as in Python: `documents`
//! before the user's plugins, then `pad` and `balance` after them. A user
//! plugin is one of Beancount's own that adzuki has ported; any other is
//! reported (docs/deviations.md).

mod balance;
mod check_commodity;
mod documents;
mod pad;
mod validation;

use std::collections::HashSet;

use adzuki_core::data::{Directive, Error, ErrorKind, Kind, Meta};
use adzuki_syntax::options::{OptValue, Options};

use crate::FileSource;

/// The prefix of the error for a plugin adzuki knows but has not ported.
pub const UNPORTED: &str = "Plugin not ported to adzuki";

/// Beancount 3.2.3's modules that define `__plugins__`, other than the
/// three built-in ops.
const BEANCOUNT_PLUGINS: [&str; 18] = [
    "beancount.plugins.auto",
    "beancount.plugins.auto_accounts",
    "beancount.plugins.check_average_cost",
    "beancount.plugins.check_closing",
    "beancount.plugins.check_commodity",
    "beancount.plugins.check_drained",
    "beancount.plugins.close_tree",
    "beancount.plugins.coherent_cost",
    "beancount.plugins.commodity_attr",
    "beancount.plugins.currency_accounts",
    "beancount.plugins.implicit_prices",
    "beancount.plugins.leafonly",
    "beancount.plugins.noduplicates",
    "beancount.plugins.nounused",
    "beancount.plugins.onecommodity",
    "beancount.plugins.pedantic",
    "beancount.plugins.sellgains",
    "beancount.plugins.unique_prices",
];

/// What a plugin sees besides the entries.
pub struct Context<'a> {
    pub options: &'a Options,
    /// The root file, absolute (`options_map["filename"]`).
    pub filename: &'a str,
    pub fs: &'a dyn FileSource,
}

/// A plugin function's result. `Err` is an exception: Python reports it and
/// keeps the entries the function was given, which come back with it.
type Outcome = Result<(Vec<Directive>, Vec<Error>), (Vec<Directive>, String)>;

type Callback = fn(Vec<Directive>, &Context, Option<&str>) -> Outcome;

/// A module's `__plugins__`, in order.
fn module(name: &str) -> Option<&'static [Callback]> {
    Some(match name {
        "beancount.ops.documents" => &[
            documents::process_documents,
            documents::verify_document_files_exist,
        ],
        "beancount.ops.pad" => &[pad::pad],
        "beancount.ops.balance" => &[balance::check],
        "beancount.plugins.check_commodity" => &[check_commodity::validate_commodity_directives],
        _ => return None,
    })
}

/// `run_transformations` followed by `validation.validate`.
pub fn finish(
    entries: Vec<Directive>,
    errors: Vec<Error>,
    ctx: &Context,
) -> (Vec<Directive>, Vec<Error>) {
    let (entries, mut errors) = run_transformations(entries, errors, ctx);
    errors.extend(validation::validate(&entries, ctx.options));
    (entries, errors)
}

fn load_error(message: String) -> Error {
    Error {
        kind: ErrorKind::LoadError,
        file: "<load>".into(),
        line: 0,
        message,
    }
}

pub fn run_transformations(
    mut entries: Vec<Directive>,
    mut errors: Vec<Error>,
    ctx: &Context,
) -> (Vec<Directive>, Vec<Error>) {
    let user: Vec<(String, Option<String>)> = match ctx.options.get("plugin") {
        Some(OptValue::List(list)) => list
            .iter()
            .filter_map(|p| match p {
                OptValue::Plugin(n, c) => Some((n.clone(), c.clone())),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    let mut plugins: Vec<(String, Option<String>)> = Vec::new();
    if ctx.options.str("plugin_processing_mode") == Some("raw") {
        plugins = user;
    } else {
        plugins.push(("beancount.ops.documents".into(), None));
        plugins.extend(user);
        plugins.push(("beancount.ops.pad".into(), None));
        plugins.push(("beancount.ops.balance".into(), None));
    }
    for (name, config) in &plugins {
        let Some(callbacks) = module(name) else {
            errors.push(load_error(if BEANCOUNT_PLUGINS.contains(&name.as_str()) {
                format!("{UNPORTED}: \"{name}\"")
            } else {
                format!("Error importing \"{name}\": adzuki runs no Python plugins")
            }));
            continue;
        };
        for callback in callbacks {
            match callback(entries, ctx, config.as_deref()) {
                Ok((e, errs)) => {
                    entries = e;
                    errors.extend(errs);
                }
                Err((e, why)) => {
                    entries = e;
                    errors.push(load_error(format!(
                        "Error applying plugin \"{name}\": {why}"
                    )));
                }
            }
        }
        entries.sort_by_key(Directive::sort_key);
    }
    (entries, errors)
}

pub(crate) fn error(kind: ErrorKind, meta: &Meta, message: String) -> Error {
    Error {
        kind,
        file: meta.file.clone(),
        line: meta.line,
        message,
    }
}

/// `account.parent_matcher(parent)`: `account` is `parent` or below it.
pub(crate) fn is_under(account: &str, parent: &str) -> bool {
    account
        .strip_prefix(parent)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(':'))
}

/// `getters.get_entry_accounts`, in the entry's order (Python returns a set).
pub(crate) fn entry_accounts(d: &Directive) -> Vec<&str> {
    let mut out: Vec<&str> = Vec::new();
    match &d.kind {
        Kind::Transaction { postings, .. } => {
            for p in postings {
                if !out.contains(&p.account.as_str()) {
                    out.push(&p.account);
                }
            }
        }
        Kind::Pad {
            account,
            source_account,
        } => {
            out.push(account);
            if source_account != account {
                out.push(source_account);
            }
        }
        Kind::Open { account, .. }
        | Kind::Close { account }
        | Kind::Balance { account, .. }
        | Kind::Note { account, .. }
        | Kind::Document { account, .. } => out.push(account),
        _ => {}
    }
    out
}

/// `getters.get_accounts`.
pub(crate) fn all_accounts(entries: &[Directive]) -> HashSet<&str> {
    entries.iter().flat_map(entry_accounts).collect()
}

#[cfg(test)]
mod tests {
    //! Expectations come from Python Beancount 3.2.3 on the same input.

    use super::*;
    use crate::{SourceError, WalkDir};
    use adzuki_core::FileId;

    /// Files that exist, and one directory tree to walk.
    struct Fake {
        files: Vec<&'static str>,
        walk: Vec<WalkDir>,
    }

    impl FileSource for Fake {
        fn read(&self, _: &str) -> Result<String, SourceError> {
            Err(SourceError::NotFound)
        }
        fn glob(&self, _: &str) -> Result<Vec<String>, SourceError> {
            Ok(Vec::new())
        }
        fn exists(&self, p: &str) -> bool {
            self.files.contains(&p)
                || self
                    .walk
                    .iter()
                    .any(|d| d.root == p || d.files.iter().any(|f| format!("{}/{f}", d.root) == p))
        }
        fn walk(&self, top: &str) -> Result<Vec<WalkDir>, SourceError> {
            Ok(self
                .walk
                .iter()
                .filter(|d| d.root.starts_with(top))
                .cloned()
                .collect())
        }
    }

    fn load(src: &str, fs: &Fake) -> (Vec<Directive>, Vec<(&'static str, String, u32)>) {
        let p = adzuki_syntax::parse(FileId(0), "/l/main.bean", src);
        let (entries, errors) = crate::booking::book(p.directives, &p.options);
        let ctx = Context {
            options: &p.options,
            filename: "/l/main.bean",
            fs,
        };
        let (entries, errors) = finish(entries, errors, &ctx);
        (
            entries,
            errors
                .into_iter()
                .map(|e| (e.kind.name(), e.file, e.line))
                .collect(),
        )
    }

    fn no_files() -> Fake {
        Fake {
            files: Vec::new(),
            walk: Vec::new(),
        }
    }

    fn diff_amounts(entries: &[Directive]) -> Vec<String> {
        entries
            .iter()
            .filter_map(|e| match &e.kind {
                Kind::Balance {
                    diff_amount: Some(a),
                    ..
                } => a.number.as_option().map(|n| n.to_string()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_lot_that_reaches_zero_loses_its_exponent() {
        // 1.50 - 1.50 drops the lot, so the 2 that follows starts afresh: 3, not 3.00.
        let src = "2024-01-01 open Assets:A\n2024-01-01 open Assets:A:B\n2024-01-01 open Income:X\n\
            2024-01-02 * \"a\"\n  Assets:A  1.50 USD\n  Income:X\n\
            2024-01-03 * \"b\"\n  Assets:A  -1.50 USD\n  Income:X\n\
            2024-01-04 * \"c\"\n  Assets:A  2 USD\n  Income:X\n\
            2024-01-05 * \"d\"\n  Assets:A:B  1 USD\n  Income:X\n\
            2024-01-06 balance Assets:A  0 USD\n";
        let (entries, errors) = load(src, &no_files());
        assert_eq!(diff_amounts(&entries), ["3"]);
        assert_eq!(errors, [("BalanceError", "/l/main.bean".into(), 16)]);
    }

    #[test]
    fn a_pad_on_a_parent_is_used_by_a_child_balance() {
        let src = "2024-01-01 open Assets:A\n2024-01-01 open Assets:A:B\n2024-01-01 open Equity:O\n\
            2024-01-02 pad Assets:A Equity:O\n\
            2024-01-03 * \"x\"\n  Assets:A:B  1.5 USD\n  Equity:O\n\
            2024-01-04 balance Assets:A:B  10.00 USD\n\
            2024-01-05 balance Assets:A  12 USD\n\
            2024-01-05 pad Assets:A:B Equity:O\n";
        let (entries, errors) = load(src, &no_files());
        let padding: Vec<_> = entries
            .iter()
            .filter_map(|e| match &e.kind {
                Kind::Transaction {
                    flag: 'P',
                    narration,
                    postings,
                    ..
                } => Some((e.meta.line, narration.clone(), postings.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(padding.len(), 1);
        let (line, narration, postings) = &padding[0];
        assert_eq!(*line, 4);
        assert_eq!(
            narration,
            "(Padding inserted for Balance of 10.00 USD for difference 8.50 USD)"
        );
        let legs: Vec<(String, String, u32)> = postings
            .iter()
            .map(|p| {
                let n = p
                    .units
                    .as_ref()
                    .and_then(|u| u.number.as_option())
                    .map(|n| n.to_string())
                    .unwrap_or_default();
                (p.account.clone(), n, p.meta.line)
            })
            .collect();
        assert_eq!(
            legs,
            [
                ("Assets:A".into(), "8.50".into(), 8),
                ("Equity:O".into(), "-8.50".into(), 8)
            ]
        );
        assert_eq!(diff_amounts(&entries), ["-8.50", "-2.00"]);
        let mut errors = errors;
        errors.sort();
        assert_eq!(
            errors,
            [
                ("BalanceError", "/l/main.bean".into(), 8),
                ("BalanceError", "/l/main.bean".into(), 9),
                ("PadError", "/l/main.bean".into(), 10),
            ]
        );
    }

    #[test]
    fn check_commodity_skips_a_zero_price() {
        // `if price:` is false for `@ 0 EUR`, so EUR is never seen.
        let src = "plugin \"beancount.plugins.check_commodity\"\n2024-01-01 commodity USD\n2024-01-01 open Assets:A\n\
            2024-01-02 * \"x\"\n  Assets:A  1 USD @ 0 EUR\n  Assets:A  -1 USD\n\
            2024-01-03 price GBP 1 JPY\n";
        let (_, errors) = load(src, &no_files());
        assert_eq!(
            errors,
            [
                ("CheckCommodityError", "<check_commodity>".into(), 0),
                ("CheckCommodityError", "<check_commodity>".into(), 0),
                ("ValidationError", "/l/main.bean".into(), 4),
            ]
        );
    }

    #[test]
    fn documents_are_found_for_known_accounts_only() {
        let fs = Fake {
            files: vec!["/l/x.pdf"],
            walk: vec![
                WalkDir {
                    root: "/l/docs".into(),
                    dirs: vec!["Assets".into()],
                    files: vec!["2024-01-01.top.pdf".into()],
                },
                WalkDir {
                    root: "/l/docs/Assets".into(),
                    dirs: vec!["Cash".into(), "Nope".into()],
                    files: vec![],
                },
                WalkDir {
                    root: "/l/docs/Assets/Cash".into(),
                    dirs: vec![],
                    files: vec![
                        "2024-01-03.stmt.pdf".into(),
                        "2024-02-30.bad.pdf".into(),
                        "notes.txt".into(),
                    ],
                },
                WalkDir {
                    root: "/l/docs/Assets/Nope".into(),
                    dirs: vec![],
                    files: vec!["2024-01-03.x.pdf".into()],
                },
            ],
        };
        let src = "option \"documents\" \"docs\"\n2024-01-01 open Assets:Cash\n\
            2024-01-02 document Assets:Cash \"/l/x.pdf\"\n2024-01-02 document Assets:Cash \"/l/gone.pdf\"\n";
        let (entries, errors) = load(src, &fs);
        let docs: Vec<(String, u32)> = entries
            .iter()
            .filter_map(|e| match &e.kind {
                Kind::Document { filename, .. } => Some((filename.clone(), e.meta.line)),
                _ => None,
            })
            .collect();
        assert_eq!(
            docs,
            [
                ("/l/x.pdf".into(), 3),
                ("/l/gone.pdf".into(), 4),
                ("/l/docs/Assets/Cash/2024-01-03.stmt.pdf".into(), 0)
            ]
        );
        // The invalid date, then the missing file.
        assert_eq!(
            errors,
            [
                ("DocumentError", "/l/main.bean".into(), 0),
                ("DocumentError", "/l/main.bean".into(), 4)
            ]
        );
    }

    /// Deviation 9: Beancount's other plugins aren't ported, and adzuki runs
    /// no Python modules; both are a `LoadError`, and loading goes on.
    #[test]
    fn plugins_that_do_not_run_are_load_errors() {
        let src = "plugin \"beancount.plugins.leafonly\"\nplugin \"my.plugin\"\n2024-01-01 open Assets:A\n";
        let (entries, errors) = load(src, &no_files());
        assert_eq!(entries.len(), 1);
        assert_eq!(
            errors,
            [
                ("LoadError", "<load>".into(), 0),
                ("LoadError", "<load>".into(), 0)
            ]
        );
    }
}
