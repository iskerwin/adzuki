//! `beancount.plugins.check_commodity`: every currency used needs a
//! `commodity` directive.
//!
//! The optional configuration is a Python dict of regular expressions,
//! context to currency, for uses to ignore. Its regular expressions are
//! Rust's (docs/deviations.md).

use rustc_hash::FxHashSet as HashSet;

use adzuki_core::data::{Directive, Error, ErrorKind, Kind, Meta, PostingCost};
use regex::Regex;

use super::pyliteral::{self, Py};
use super::{Context, Outcome};

const PRICE_CONTEXT: &str = "Price Directive Context";
const METADATA_CONTEXT: &str = "Metadata Value Context";

pub(super) fn validate_commodity_directives(
    entries: Vec<Directive>,
    _: &Context,
    config: Option<&str>,
) -> Outcome {
    let mut errors = Vec::new();
    let pairs: Vec<(String, String)> = match config.filter(|c| !c.is_empty()) {
        None => Vec::new(),
        Some(text) => match pyliteral::parse(text) {
            Ok(Py::Dict(pairs)) => {
                let mut out = Vec::new();
                for (k, v) in pairs {
                    match (k, v) {
                        (Py::Str(k), Py::Str(v)) => out.push((k, v)),
                        // `re.compile` of a non-string raises.
                        _ => return Err((entries, "a pattern is not a string".into())),
                    }
                }
                out
            }
            Ok(_) => {
                errors.push(Error {
                    kind: ErrorKind::ConfigError,
                    file: "<commodity_attr>".into(),
                    line: 0,
                    message: "Invalid configuration for check_commodity plugin; skipping.".into(),
                });
                return Ok((entries, errors));
            }
            Err(why) => return Err((entries, why)),
        },
    };
    let report = |errors: &mut Vec<Error>, message: String| {
        let meta = Meta::new("<check_commodity>", 0);
        errors.push(Error {
            kind: ErrorKind::CheckCommodityError,
            file: meta.file.to_string(),
            line: meta.line,
            message,
        });
    };
    let mut ignore: Vec<(Regex, Regex)> = Vec::new();
    for (key, value) in &pairs {
        let mut kv = Vec::new();
        for pattern in [key, value] {
            // `re.match` anchors at the start only.
            match Regex::new(&format!("^(?:{pattern})")) {
                Ok(r) => kv.push(r),
                Err(_) => report(&mut errors, format!("Invalid regexp: '{value}' for {key}")),
            }
        }
        if let (Some(v), Some(k), None) = (kv.pop(), kv.pop(), kv.pop()) {
            ignore.push((k, v));
        }
    }

    let mut commodities: HashSet<&str> = HashSet::default();
    let mut occurrences: HashSet<(&str, &str)> = HashSet::default();
    for e in &entries {
        match &e.kind {
            Kind::Commodity { currency } => {
                commodities.insert(currency);
            }
            Kind::Open {
                account,
                currencies: Some(cs),
                ..
            } => {
                for c in cs {
                    occurrences.insert((account, c));
                }
            }
            Kind::Transaction { postings, .. } => {
                for p in postings {
                    if let Some(c) = p.units.as_ref().and_then(|u| u.currency.as_option()) {
                        occurrences.insert((&p.account, c));
                    }
                    let cost = match &p.cost {
                        Some(PostingCost::Cost(c)) => Some(c.currency.as_str()),
                        Some(PostingCost::Spec(c)) => c.currency.as_option().map(String::as_str),
                        None => None,
                    };
                    if let Some(c) = cost {
                        occurrences.insert((&p.account, c));
                    }
                    // `if price:` — a zero price is false.
                    if let Some(price) = &p.price
                        && !price.number.as_option().is_some_and(|n| n.is_zero())
                        && let Some(c) = price.currency.as_option()
                    {
                        occurrences.insert((&p.account, c));
                    }
                }
            }
            Kind::Balance {
                account, amount, ..
            } => {
                if let Some(c) = amount.currency.as_option() {
                    occurrences.insert((account, c));
                }
            }
            Kind::Price { currency, amount } => {
                occurrences.insert((PRICE_CONTEXT, currency));
                if let Some(c) = amount.currency.as_option() {
                    occurrences.insert((PRICE_CONTEXT, c));
                }
            }
            _ => {}
        }
    }

    let mut issued: HashSet<&str> = HashSet::default();
    let mut ignored: HashSet<&str> = HashSet::default();
    let mut anonymous: Vec<(&str, &str)> = Vec::new();
    // in sorted order, as Python's `sorted(occurrences)`
    let mut occurrences: Vec<(&str, &str)> = occurrences.into_iter().collect();
    occurrences.sort_unstable();
    for &(context, currency) in &occurrences {
        if context == PRICE_CONTEXT || context == METADATA_CONTEXT {
            anonymous.push((context, currency));
            continue;
        }
        if commodities.contains(currency) || issued.contains(currency) {
            continue;
        }
        if ignore
            .iter()
            .any(|(k, v)| k.is_match(context) && v.is_match(currency))
        {
            ignored.insert(currency);
            continue;
        }
        report(
            &mut errors,
            format!("Missing Commodity directive for '{currency}' in '{context}'"),
        );
        issued.insert(currency);
    }
    for (context, currency) in anonymous {
        if commodities.contains(currency) || issued.contains(currency) || ignored.contains(currency)
        {
            continue;
        }
        report(
            &mut errors,
            format!("Missing Commodity directive for '{currency}' in '{context}'"),
        );
    }
    Ok((entries, errors))
}
