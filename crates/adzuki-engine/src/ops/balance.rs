//! `beancount.ops.balance`: check `balance` assertions.
//!
//! Each account keeps its own inventory, and an assertion sums the account
//! and everything below it, the account first and then its children in
//! sorted order, merging lots as Python's `Inventory.__add__` does. The
//! order shows: a lot that reaches zero is dropped, so its exponent no longer
//! counts towards the sum written into `diff_amount`.

use std::collections::{HashMap, HashSet};

use adzuki_core::Decimal;
use adzuki_core::data::{Amount, Directive, Error, ErrorKind, Kind, Maybe};
use adzuki_core::inventory::Inventory;
use adzuki_syntax::options::{OptValue, Options};

use super::{Context, Outcome, all_accounts, error, is_under};
use crate::booking::add_posting;

/// `get_balance_tolerance`.
pub(super) fn tolerance(number: Decimal, explicit: Option<Decimal>, options: &Options) -> Decimal {
    if let Some(t) = explicit {
        return t;
    }
    let expo = number.exponent();
    if expo >= 0 {
        return Decimal::ZERO;
    }
    let multiplier = match options.get("tolerance_multiplier") {
        Some(OptValue::Decimal(m)) => *m,
        _ => Decimal::new(false, 5, -1),
    };
    let two = Decimal::new(false, 2, 0);
    Decimal::new(false, 1, 0).scaleb(expo) * (multiplier * two)
}

/// `Amount.__str__`.
pub(super) fn amount_str(number: Decimal, currency: &str) -> String {
    format!("{} {currency}", number.to_fixed())
}

/// `getters.get_account_open_close`, opens only: the earliest per account.
pub(super) fn opens(entries: &[Directive]) -> HashMap<&str, &Directive> {
    let mut out: HashMap<&str, &Directive> = HashMap::new();
    for e in entries {
        if let Kind::Open { account, .. } = &e.kind {
            match out.get(account.as_str()) {
                Some(prev) if prev.date <= e.date => {}
                _ => {
                    out.insert(account, e);
                }
            }
        }
    }
    out
}

/// The accounts an assertion on `account` sums, in `iter_children` order
/// (`realized` is sorted by components).
fn subtree<'a>(
    realized: &'a [(Vec<String>, String)],
    account: &'a str,
) -> impl Iterator<Item = &'a str> {
    realized
        .iter()
        .map(|(_, a)| a.as_str())
        .filter(move |a| is_under(a, account))
}

pub(super) fn check(entries: Vec<Directive>, ctx: &Context, _: Option<&str>) -> Outcome {
    let asserted: HashSet<String> = entries
        .iter()
        .filter_map(|e| match &e.kind {
            Kind::Balance { account, .. } => Some(account.clone()),
            _ => None,
        })
        .collect();
    let mut realized: Vec<(Vec<String>, String)> = all_accounts(&entries)
        .into_iter()
        .filter(|a| asserted.iter().any(|p| is_under(a, p)))
        .map(|a| (a.split(':').map(str::to_owned).collect(), a.to_owned()))
        .collect();
    realized.sort();
    let realized_set: HashSet<&str> = realized.iter().map(|(_, a)| a.as_str()).collect();
    let open_currencies: HashMap<String, Option<Vec<String>>> = opens(&entries)
        .into_iter()
        .map(|(a, e)| match &e.kind {
            Kind::Open { currencies, .. } => (a.to_owned(), currencies.clone()),
            _ => unreachable!(),
        })
        .collect();

    let mut balances: HashMap<String, Inventory> = HashMap::new();
    let mut errors: Vec<Error> = Vec::new();
    let mut out = Vec::with_capacity(entries.len());
    for mut entry in entries {
        match &mut entry.kind {
            Kind::Transaction { postings, .. } => {
                for p in postings.iter() {
                    if realized_set.contains(p.account.as_str()) {
                        add_posting(balances.entry(p.account.clone()).or_default(), p);
                    }
                }
            }
            Kind::Balance {
                account,
                amount,
                tolerance: tol,
                diff_amount,
            } => {
                let currency = amount.currency.as_option().cloned().unwrap_or_default();
                match open_currencies.get(account.as_str()) {
                    None => errors.push(error(
                        ErrorKind::BalanceError,
                        &entry.meta,
                        format!("Invalid reference to unknown account '{account}'"),
                    )),
                    Some(Some(cs)) if !cs.is_empty() && !cs.contains(&currency) => {
                        errors.push(error(
                            ErrorKind::BalanceError,
                            &entry.meta,
                            format!("Invalid currency '{currency}' for Balance directive: "),
                        ))
                    }
                    _ => {}
                }
                let Maybe::Some(expected) = amount.number else {
                    out.push(entry);
                    continue;
                };
                let mut total = Inventory::new();
                for a in subtree(&realized, account) {
                    if let Some(inv) = balances.get(a) {
                        for p in inv.iter() {
                            total.add(p.number, &p.currency, p.cost.as_ref());
                        }
                    }
                }
                let accumulated = total.currency_units(&currency);
                let diff = accumulated - expected;
                if diff.abs() > tolerance(expected, *tol, ctx.options) {
                    let message = format!(
                        "Balance failed for '{account}': expected {} != accumulated {} ({} {})",
                        amount_str(expected, &currency),
                        amount_str(accumulated, &currency),
                        diff.abs().to_fixed(),
                        if diff > Decimal::ZERO {
                            "too much"
                        } else {
                            "too little"
                        },
                    );
                    errors.push(error(ErrorKind::BalanceError, &entry.meta, message));
                    *diff_amount = Some(Amount::new(diff, currency));
                }
            }
            _ => {}
        }
        out.push(entry);
    }
    Ok((out, errors))
}
