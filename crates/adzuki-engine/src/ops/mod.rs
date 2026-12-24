//! What `beancount.loader` does after booking: run the plugins
//! (`run_transformations`), then the validations.
//!
//! Plugins are native. The built-in ones run as in Python: `documents`
//! before the user's plugins, then `pad` and `balance` after them. A user
//! plugin is one of Beancount's own, all of which are ported; any other
//! module is reported as one that could not be imported
//! (docs/deviations.md).

mod balance;
mod check_commodity;
mod documents;
mod pad;
mod plugins;
mod pyliteral;
mod validation;
pub mod wasm;
pub use validation::Balanced;

use rustc_hash::FxHashSet as HashSet;

use adzuki_core::data::{Directive, Error, ErrorKind, Kind, Meta};
use adzuki_syntax::options::{OptValue, Options};

use crate::FileSource;
use std::sync::Arc;

/// What a plugin sees besides the entries.
pub struct Context<'a> {
    pub options: &'a Options,
    /// The root file, absolute (`options_map["filename"]`).
    pub filename: &'a str,
    pub fs: &'a dyn FileSource,
    /// A Db's transaction checks from its last load, when there is one.
    pub balanced: Option<&'a std::cell::RefCell<validation::Balanced>>,
}

/// A plugin function's result. `Err` is an exception: Python reports it and
/// keeps the entries the function was given, which come back with it.
type Outcome = Result<(Entries, Vec<Error>), (Entries, String)>;

/// The entries plugins are given and give back: shared, so one a plugin leaves as it is is not copied
/// (`Arc::make_mut` copies one it changes).
pub type Entries = Vec<Arc<Directive>>;

type Callback = fn(Entries, &Context, Option<&str>) -> Outcome;

/// Whether a plugin function takes the configuration string. Python calls
/// it with one argument more when the `plugin` directive has one, and a
/// mismatch raises `TypeError`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Arity {
    NoConfig,
    Optional,
    Required,
}

use Arity::{NoConfig, Optional, Required};

type Plugin = (Callback, Arity);

const CHECK_COMMODITY: Plugin = (check_commodity::validate_commodity_directives, Optional);
const CHECK_DRAINED: Plugin = (plugins::check_drained, NoConfig);
const COHERENT_COST: Plugin = (plugins::validate_coherent_cost, NoConfig);
const LEAFONLY: Plugin = (plugins::validate_leaf_only, NoConfig);
const NODUPLICATES: Plugin = (plugins::validate_no_duplicates, NoConfig);
const NOUNUSED: Plugin = (plugins::validate_unused_accounts, NoConfig);
const ONECOMMODITY: Plugin = (plugins::validate_one_commodity, Optional);
const SELLGAINS: Plugin = (plugins::validate_sell_gains, NoConfig);
const UNIQUE_PRICES: Plugin = (plugins::validate_unique_prices, NoConfig);
const AUTO_ACCOUNTS: Plugin = (plugins::auto_insert_open, NoConfig);
const IMPLICIT_PRICES: Plugin = (plugins::add_implicit_prices, NoConfig);

/// A module's `__plugins__`, in order: Beancount 3.2.3's ops and plugins.
fn module(name: &str) -> Option<&'static [Plugin]> {
    Some(match name {
        "beancount.ops.documents" => &[
            (documents::process_documents, NoConfig),
            (documents::verify_document_files_exist, NoConfig),
        ],
        "beancount.ops.pad" => &[(pad::pad, NoConfig)],
        "beancount.ops.balance" => &[(balance::check, NoConfig)],
        "beancount.plugins.auto" => &[AUTO_ACCOUNTS, IMPLICIT_PRICES],
        "beancount.plugins.auto_accounts" => &[AUTO_ACCOUNTS],
        "beancount.plugins.check_average_cost" => &[(plugins::validate_average_cost, Optional)],
        "beancount.plugins.check_closing" => &[(plugins::check_closing, NoConfig)],
        "beancount.plugins.check_commodity" => &[CHECK_COMMODITY],
        "beancount.plugins.check_drained" => &[CHECK_DRAINED],
        "beancount.plugins.close_tree" => &[(plugins::close_tree, NoConfig)],
        "beancount.plugins.coherent_cost" => &[COHERENT_COST],
        "beancount.plugins.commodity_attr" => &[(plugins::validate_commodity_attr, Required)],
        "beancount.plugins.currency_accounts" => {
            &[(plugins::insert_currency_trading_postings, Required)]
        }
        "beancount.plugins.implicit_prices" => &[IMPLICIT_PRICES],
        "beancount.plugins.leafonly" => &[LEAFONLY],
        "beancount.plugins.noduplicates" => &[NODUPLICATES],
        "beancount.plugins.nounused" => &[NOUNUSED],
        "beancount.plugins.onecommodity" => &[ONECOMMODITY],
        "beancount.plugins.pedantic" => &[
            CHECK_COMMODITY,
            COHERENT_COST,
            LEAFONLY,
            NODUPLICATES,
            NOUNUSED,
            ONECOMMODITY,
            SELLGAINS,
            UNIQUE_PRICES,
            CHECK_DRAINED,
        ],
        "beancount.plugins.sellgains" => &[SELLGAINS],
        "beancount.plugins.unique_prices" => &[UNIQUE_PRICES],
        _ => return None,
    })
}

/// `run_transformations` followed by `validation.validate`.
pub fn finish(
    entries: Entries,
    errors: Vec<Error>,
    ctx: &Context,
) -> (Entries, Vec<Error>, Vec<wasm::Ran>) {
    let (entries, mut errors, ran) = run_transformations(entries, errors, ctx);
    errors.extend(validation::validate(&entries, ctx.options, ctx.balanced));
    (entries, errors, ran)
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
    mut entries: Entries,
    mut errors: Vec<Error>,
    ctx: &Context,
) -> (Entries, Vec<Error>, Vec<wasm::Ran>) {
    let mut ran = Vec::new();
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
        if wasm::is_wasm(name) && wasm::extended(ctx.filename) {
            let (e, r) = wasm::run(name, config.as_deref(), entries, &mut errors, ctx);
            entries = e;
            entries.sort_by_key(|d| d.sort_key());
            ran.push(r);
            continue;
        }
        let Some(callbacks) = module(name) else {
            errors.push(load_error(format!(
                "Error importing \"{name}\": adzuki runs no Python plugins"
            )));
            continue;
        };
        for &(callback, arity) in callbacks {
            let mismatch = match (arity, config) {
                (NoConfig, Some(_)) => Some("takes 2 positional arguments but 3 were given"),
                (Required, None) => Some("missing 1 required positional argument"),
                _ => None,
            };
            if let Some(why) = mismatch {
                errors.push(load_error(format!(
                    "Error applying plugin \"{name}\": TypeError: {why}"
                )));
                continue;
            }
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
        entries.sort_by_key(|d| d.sort_key());
    }
    (entries, errors, ran)
}

pub(crate) fn error(kind: ErrorKind, meta: &Meta, message: String) -> Error {
    Error {
        kind,
        file: meta.file.to_string(),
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

/// `getters.get_entry_accounts`, in the entry's order without repeats (Python returns a set).
pub(crate) fn entry_accounts(d: &Directive) -> impl Iterator<Item = &str> {
    let (postings, one, two): (&[adzuki_core::data::Posting], Option<&str>, Option<&str>) =
        match &d.kind {
            Kind::Transaction { postings, .. } => (postings, None, None),
            Kind::Pad {
                account,
                source_account,
            } => (
                &[],
                Some(account),
                (source_account != account).then_some(source_account.as_str()),
            ),
            Kind::Open { account, .. }
            | Kind::Close { account }
            | Kind::Balance { account, .. }
            | Kind::Note { account, .. }
            | Kind::Document { account, .. } => (&[], Some(account), None),
            _ => (&[], None, None),
        };
    postings
        .iter()
        .enumerate()
        .filter(move |(i, p)| !postings[..*i].iter().any(|q| q.account == p.account))
        .map(|(_, p)| p.account.as_str())
        .chain(one)
        .chain(two)
}

/// `getters.get_accounts`.
pub(crate) fn all_accounts(entries: &[Arc<Directive>]) -> HashSet<&str> {
    entries.iter().flat_map(|d| entry_accounts(d)).collect()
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

    fn load(src: &str, fs: &Fake) -> (Entries, Vec<(&'static str, String, u32)>) {
        let p = adzuki_syntax::parse(FileId(0), "/l/main.bean", src);
        let (entries, errors) = crate::booking::book(p.directives, &p.options);
        let ctx = Context {
            options: &p.options,
            filename: "/l/main.bean",
            fs,
            balanced: None,
        };
        let (entries, errors, _) =
            finish(entries.into_iter().map(Arc::new).collect(), errors, &ctx);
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

    fn diff_amounts(entries: &[Arc<Directive>]) -> Vec<String> {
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
                (p.account.clone(), n, p.source().line)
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
    fn modules_beancount_lacks_and_wrong_arguments_are_load_errors() {
        let src = "plugin \"my.plugin\"\nplugin \"beancount.plugins.leafonly\" \"x\"\n\
            plugin \"beancount.plugins.currency_accounts\"\n2024-01-01 open Assets:A\n";
        let (entries, errors) = load(src, &no_files());
        assert_eq!(entries.len(), 1);
        assert_eq!(errors, vec![("LoadError", "<load>".into(), 0); 3]);
    }

    #[test]
    fn close_tree_closes_open_subaccounts_and_drops_unopened_closes() {
        let src = "plugin \"beancount.plugins.close_tree\"\n\
            2024-01-01 open Assets:A:B\n2024-01-01 open Assets:A:C\n\
            2024-02-01 close Assets:A\n";
        let (entries, errors) = load(src, &no_files());
        let closes: Vec<(&str, &str)> = entries
            .iter()
            .filter_map(|e| match &e.kind {
                Kind::Close { account } => Some((account.as_str(), &*e.meta.file)),
                _ => None,
            })
            .collect();
        let tree = "<beancount.plugins.close_tree>";
        assert_eq!(closes, [("Assets:A:B", tree), ("Assets:A:C", tree)]);
        assert!(errors.is_empty());
    }

    #[test]
    fn currency_accounts_neutralize_each_currency_without_metadata() {
        let src = "plugin \"beancount.plugins.currency_accounts\" \"\"\n\
            2024-01-01 open Assets:A\n2024-01-01 open Assets:B\n\
            2024-01-02 * \"fx\"\n  Assets:A  10 EUR @ 1.1 USD\n  Assets:B  -11 USD\n";
        let (entries, errors) = load(src, &no_files());
        let Some(Kind::Transaction { postings, .. }) = entries
            .iter()
            .map(|e| &e.kind)
            .find(|k| matches!(k, Kind::Transaction { .. }))
        else {
            panic!("no transaction");
        };
        let added: Vec<(&str, String)> = postings
            .iter()
            .filter(|p| p.meta.is_none())
            .map(|p| {
                (
                    p.account.as_str(),
                    p.units
                        .as_ref()
                        .unwrap()
                        .number
                        .as_option()
                        .unwrap()
                        .to_string(),
                )
            })
            .collect();
        assert_eq!(
            added,
            [
                ("Equity:CurrencyAccounts:EUR", "-10".into()),
                ("Equity:CurrencyAccounts:USD", "11".into())
            ]
        );
        assert!(postings.iter().all(|p| p.price.is_none()));
        assert_eq!(
            entries
                .iter()
                .filter(|e| &*e.meta.file == "<currency_accounts>")
                .count(),
            2
        );
        assert!(errors.is_empty());
    }

    #[test]
    fn noduplicates_ignores_metadata_but_not_order_free_content() {
        let src = "plugin \"beancount.plugins.noduplicates\"\n2024-01-01 open Assets:A\n2024-01-01 open Income:X\n\
            2024-01-02 * \"x\" #t\n  note: \"1\"\n  Assets:A  1 USD\n  Income:X\n\
            2024-01-02 * \"x\" #t\n  Income:X  -1 USD\n  Assets:A  1 USD\n\
            2024-01-02 * \"x\"\n  Assets:A  1 USD\n  Income:X\n";
        let (_, errors) = load(src, &no_files());
        assert_eq!(errors, [("CompareError", "/l/main.bean".into(), 8)]);
    }

    #[test]
    fn check_closing_asserts_zero_the_next_day() {
        let src = "plugin \"beancount.plugins.check_closing\"\n2024-01-01 open Assets:A\n2024-01-01 open Income:X\n\
            2024-12-31 * \"x\"\n  Assets:A  -1 USD\n    closing: TRUE\n  Income:X\n";
        let (entries, errors) = load(src, &no_files());
        let balance = entries
            .iter()
            .find(|e| matches!(e.kind, Kind::Balance { .. }))
            .unwrap();
        assert_eq!(balance.date.to_string(), "2025-01-01");
        assert_eq!(&*balance.meta.file, "<check_closing>");
        assert_eq!(errors, [("BalanceError", "<check_closing>".into(), 0)]);
    }

    #[test]
    fn plugin_configurations_are_python_literals() {
        // Expected results are Python's, on the same ledger.
        let errors = |plugin: &str| {
            let src = format!(
                "{plugin}\n2024-01-01 commodity HOOL\n2024-01-01 open Assets:Cash\n2024-01-01 open Income:X\n\
                 2024-01-02 * \"x\"\n  Assets:Cash  1 HOOL\n  Income:X\n\
                 2024-01-03 * \"y\"\n  Assets:Cash  1 EUR\n  Income:X\n\
                 2024-01-04 * \"z\"\n  Assets:Cash  1 GBP\n  Income:X\n"
            );
            let (_, errors) = load(&src, &no_files());
            errors
                .into_iter()
                .map(|(kind, file, line)| format!("{kind} {file}:{line}"))
                .collect::<Vec<_>>()
        };
        let plugin =
            |name: &str, config: &str| format!("plugin \"beancount.plugins.{name}\" \"{config}\"");
        // Patterns anchor at the start, as `re.match` does: `Cash` exempts nothing.
        let unexempted = "CheckCommodityError <check_commodity>:0";
        assert_eq!(
            errors(&plugin(
                "check_commodity",
                "{'Assets:.*': 'EUR', 'Cash': 'GBP'}"
            )),
            [unexempted, unexempted]
        );
        assert_eq!(
            errors(&plugin("commodity_attr", "[]")),
            ["ConfigError <commodity_attr>:0"]
        );
        assert_eq!(
            errors(&plugin("commodity_attr", "{'name': None}")),
            ["CommodityError /l/main.bean:2"]
        );
        assert!(errors(&plugin("onecommodity", "Cash")).is_empty());
        assert_eq!(
            errors(&plugin("onecommodity", "Assets")),
            ["OneCommodityError /l/main.bean:11"]
        );
        // Evaluation beyond literals, and a value of the wrong type, are the plugin failing.
        for config in ["dict(a='b')", "'x'"] {
            assert_eq!(
                errors(&plugin("check_average_cost", config)),
                ["LoadError <load>:0"],
                "{config}"
            );
        }
    }

    /// Python's balance check adds every posting, even one whose number
    /// booking left `MISSING`; summing that currency raises, so the plugin
    /// fails and its input passes through with no balance errors.
    #[test]
    fn a_missing_number_in_a_checked_account_fails_the_balance_plugin() {
        let src = "2024-01-01 open Assets:B\n2024-01-01 open Assets:Cash\n\
            2024-01-02 * \"buy\"\n  Assets:B  2 AAPL {12.5 EUR}\n  Assets:B  HOOL {{100 USD}}\n  Assets:Cash  -25 USD\n\
            2024-01-03 balance Assets:B  1 HOOL\n2024-01-03 balance Assets:Cash  -24 USD\n";
        let (entries, mut errors) = load(src, &no_files());
        errors.sort();
        let file = || "/l/main.bean".to_owned();
        assert_eq!(
            errors,
            [
                ("BookingError", file(), 3),
                ("InterpolationError", file(), 5),
                ("LoadError", "<load>".into(), 0),
                ("ValidationError", file(), 3),
            ]
        );
        assert!(diff_amounts(&entries).is_empty());
    }

    /// A transaction checked again only when it is another object or the options changed: a kept result is used
    /// for the same entry under the same options, and the options it was found under are not reused for others.
    #[test]
    fn kept_transaction_checks_follow_the_options() {
        let text = |tol: &str| {
            format!(
                "{tol}2024-01-01 open Assets:A\n2024-01-01 open Income:X\n\
                 2024-01-02 * \"t\"\n  Assets:A  1.004 USD\n  Income:X  -1 USD\n"
            )
        };
        let messages =
            |src: &str, kept: Option<&std::cell::RefCell<Balanced>>, entries: Option<&Entries>| {
                let p = adzuki_syntax::parse(FileId(0), "/l/main.bean", src);
                let (booked, _) = crate::booking::book(p.directives, &p.options);
                let fresh: Entries = booked.into_iter().map(Arc::new).collect();
                let entries = entries.cloned().unwrap_or(fresh);
                let errors = validation::validate(&entries, &p.options, kept);
                (
                    entries,
                    errors.into_iter().map(|e| e.message).collect::<Vec<_>>(),
                )
            };
        let kept = std::cell::RefCell::new(Balanced::default());
        let strict = text("");
        let loose = text("option \"inferred_tolerance_default\" \"USD:0.01\"\n");
        let (entries, first) = messages(&strict, Some(&kept), None);
        assert_eq!(first.len(), 1, "{first:?}");
        // the same entries, the same options: the kept result
        assert_eq!(messages(&strict, Some(&kept), Some(&entries)).1, first);
        // the same entries under options that let it balance: checked again
        assert_eq!(
            messages(&loose, Some(&kept), Some(&entries)).1,
            Vec::<String>::new()
        );
        assert_eq!(
            messages(&loose, None, Some(&entries)).1,
            Vec::<String>::new()
        );
        // and back
        assert_eq!(messages(&strict, Some(&kept), Some(&entries)).1, first);
    }
}
