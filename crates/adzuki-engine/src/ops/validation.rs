//! `beancount.ops.validation.validate`: the basic validations, in order.

use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};
use std::sync::Arc;

use adzuki_core::Decimal;
use adzuki_core::data::{Amount, Directive, Error, ErrorKind, Kind, Maybe, MetaValue};
use adzuki_core::inventory::Inventory;
use adzuki_core::path;
use adzuki_syntax::options::Options;

use super::balance::amount_str;
use super::{entry_accounts, error};
use crate::booking::{TolOptions, infer_with, weight};

pub fn validate(
    entries: &[Arc<Directive>],
    options: &Options,
    kept: Option<&std::cell::RefCell<Balanced>>,
) -> Vec<Error> {
    let mut errors = Vec::new();
    open_close(entries, &mut errors);
    active_accounts(entries, &mut errors);
    currency_constraints(entries, &mut errors);
    duplicate_balances(entries, &mut errors);
    duplicate_commodities(entries, &mut errors);
    documents_paths(entries, &mut errors);
    transaction_balances(entries, options, kept, &mut errors);
    errors
}

fn invalid(errors: &mut Vec<Error>, d: &Directive, message: String) {
    errors.push(error(ErrorKind::ValidationError, &d.meta, message));
}

fn open_close(entries: &[Arc<Directive>], errors: &mut Vec<Error>) {
    let mut opened: HashMap<&str, &Directive> = HashMap::default();
    let mut closed: HashSet<&str> = HashSet::default();
    for e in entries {
        match &e.kind {
            Kind::Open { account, .. } => {
                if opened.contains_key(account.as_str()) {
                    invalid(errors, e, format!("Duplicate open directive for {account}"));
                } else {
                    opened.insert(account, e);
                }
            }
            Kind::Close { account } => {
                if closed.contains(account.as_str()) {
                    invalid(
                        errors,
                        e,
                        format!("Duplicate close directive for {account}"),
                    );
                    continue;
                }
                match opened.get(account.as_str()) {
                    Some(open) if e.date < open.date => invalid(
                        errors,
                        e,
                        format!(
                            "Internal error: closing date for {account} appears before opening date"
                        ),
                    ),
                    Some(_) => {}
                    None => invalid(
                        errors,
                        e,
                        format!("Unopened account {account} is being closed"),
                    ),
                }
                closed.insert(account);
            }
            _ => {}
        }
    }
}

fn active_accounts(entries: &[Arc<Directive>], errors: &mut Vec<Error>) {
    let mut active: HashSet<&str> = HashSet::default();
    let mut opened: HashSet<&str> = HashSet::default();
    let mut pairs: Vec<(&str, &Directive)> = Vec::new();
    for e in entries {
        match &e.kind {
            Kind::Open { account, .. } => {
                active.insert(account);
                opened.insert(account);
            }
            Kind::Close { account } => {
                active.remove(account.as_str());
            }
            _ => {
                let after_close = matches!(
                    e.kind,
                    Kind::Balance { .. } | Kind::Document { .. } | Kind::Note { .. }
                );
                for account in entry_accounts(e) {
                    if !active.contains(account) && !(after_close && opened.contains(account)) {
                        pairs.push((account, e));
                    }
                }
            }
        }
    }
    for (account, e) in pairs {
        let message = if opened.contains(account) {
            format!("Invalid reference to inactive account '{account}'")
        } else {
            format!("Invalid reference to unknown account '{account}'")
        };
        invalid(errors, e, message);
    }
}

fn currency_constraints(entries: &[Arc<Directive>], errors: &mut Vec<Error>) {
    // The last `open` with currencies wins, as in Python's dict comprehension.
    let mut allowed: HashMap<&str, &Vec<String>> = HashMap::default();
    for e in entries {
        if let Kind::Open {
            account,
            currencies: Some(cs),
            ..
        } = &e.kind
            && !cs.is_empty()
        {
            allowed.insert(account, cs);
        }
    }
    for e in entries {
        let Kind::Transaction { postings, .. } = &e.kind else {
            continue;
        };
        for p in postings {
            let Some(cs) = allowed.get(p.account.as_str()) else {
                continue;
            };
            let currency = p.units.as_ref().and_then(|u| u.currency.as_option());
            if !currency.is_some_and(|c| cs.contains(c)) {
                let shown = currency.map_or("MISSING", String::as_str);
                invalid(
                    errors,
                    e,
                    format!("Invalid currency {shown} for account '{}'", p.account),
                );
            }
        }
    }
}

fn duplicate_balances(entries: &[Arc<Directive>], errors: &mut Vec<Error>) {
    let mut seen: HashMap<(&str, Option<&String>, adzuki_core::Date), &Amount> = HashMap::default();
    for e in entries {
        let Kind::Balance {
            account, amount, ..
        } = &e.kind
        else {
            continue;
        };
        let key = (account.as_str(), amount.currency.as_option(), e.date);
        match seen.get(&key) {
            Some(prev) => {
                if *prev != amount {
                    invalid(
                        errors,
                        e,
                        "Duplicate balance assertion with different amounts".into(),
                    );
                }
            }
            None => {
                seen.insert(key, amount);
            }
        }
    }
}

fn duplicate_commodities(entries: &[Arc<Directive>], errors: &mut Vec<Error>) {
    let mut seen: HashSet<&str> = HashSet::default();
    for e in entries {
        let Kind::Commodity { currency } = &e.kind else {
            continue;
        };
        if !seen.insert(currency) {
            invalid(
                errors,
                e,
                format!("Duplicate commodity directives for '{currency}'"),
            );
        }
    }
}

fn documents_paths(entries: &[Arc<Directive>], errors: &mut Vec<Error>) {
    for e in entries {
        if let Kind::Document { filename, .. } = &e.kind
            && !path::is_absolute(filename)
        {
            invalid(errors, e, "Invalid relative path for entry".into());
        }
    }
}

/// What [`transaction_balances`] found for each transaction, kept between a Db's loads: a transaction that is
/// still the same object (the same `Arc`, held here so its address names it alone), checked under the same
/// options, is not checked again, as the check reads only the transaction and the options.
#[derive(Default)]
pub struct Balanced {
    options: Option<Options>,
    found: HashMap<usize, (Arc<Directive>, Option<String>)>,
}

fn transaction_balances(
    entries: &[Arc<Directive>],
    options: &Options,
    kept: Option<&std::cell::RefCell<Balanced>>,
    errors: &mut Vec<Error>,
) {
    let tol = TolOptions::of(options);
    let mut last = kept.and_then(|k| {
        let mut k = k.borrow_mut();
        let found = std::mem::take(&mut k.found);
        if k.options.as_ref() == Some(options) {
            Some(found)
        } else {
            k.options = Some(options.clone());
            None
        }
    });
    let mut found: HashMap<usize, (Arc<Directive>, Option<String>)> = HashMap::default();
    for e in entries {
        let Kind::Transaction { .. } = &e.kind else {
            continue;
        };
        let key = Arc::as_ptr(e) as usize;
        let message = match last.as_mut().and_then(|l| l.remove(&key)) {
            Some((_, m)) => m,
            None => unbalanced(e, &tol),
        };
        if let Some(m) = &message {
            invalid(errors, e, m.clone());
        }
        if kept.is_some() {
            found.insert(key, (e.clone(), message));
        }
    }
    if let Some(k) = kept {
        k.borrow_mut().found = found;
    }
}

/// `compute_residual` against the tolerances inferred from the postings: the message when it is too large.
fn unbalanced(e: &Directive, tol: &TolOptions<'_>) -> Option<String> {
    let Kind::Transaction { postings, .. } = &e.kind else {
        return None;
    };
    // `compute_residual`: every weight but those marked `__residual__`.
    let mut residual = Inventory::new();
    for p in postings {
        if p.meta_get("__residual__").is_some_and(truthy) {
            continue;
        }
        if let Some((Maybe::Some(n), Maybe::Some(c))) = weight(p) {
            residual.add(n, &c, None);
        }
    }
    let tolerances = infer_with(postings, tol, true);
    let small = residual
        .iter()
        .all(|r| r.number.abs() <= tolerances.get(&r.currency));
    if small {
        return None;
    }
    let shown: Vec<String> = residual
        .iter()
        .map(|r| amount_str(r.number, &r.currency))
        .collect();
    Some(format!(
        "Transaction does not balance: ({})",
        shown.join(", ")
    ))
}

fn truthy(v: &MetaValue) -> bool {
    match v {
        MetaValue::Bool(b) => *b,
        MetaValue::Null => false,
        MetaValue::Str(s) | MetaValue::Account(s) => !s.is_empty(),
        MetaValue::Number(n) => *n != Decimal::ZERO,
        _ => true,
    }
}
