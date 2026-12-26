//! Balances in the editor: an account's balance on an entry's day (hover), equal to `adzuki report balances` for a
//! period that ends that day, and each posting's running balance (inlay hints), equal to `adzuki report register`'s
//! balance column for the posting's account at units.

use std::collections::HashMap;

use adzuki_core::Date;
use adzuki_core::Decimal;
use adzuki_core::data::{Kind, Maybe, PostingCost};
use adzuki_core::inventory::Inventory;
use adzuki_engine::Parsed;
use adzuki_report::Filtered;
use adzuki_report::inventory::Totals;
use adzuki_report::period::DateRange;

/// `account`'s own balance in units at the end of `day`, as `report balances --period FIRST..DAY` shows it.
pub fn on(ledger: &Parsed, account: &str, day: Date) -> Totals {
    let first = ledger.directives.first().map_or(day, |d| d.date.min(day));
    let end = day.add_days(1).unwrap_or(day);
    let f = Filtered::new(ledger, Some(DateRange { begin: first, end }));
    f.tree().units(account)
}

/// Each posting's running balance in units after it: the balance of its account and the accounts under it, over
/// every transaction in the journal's order, kept by lot and then folded to units as the register's
/// `units(balance)` does (so a lot reduced to `3` shows `3`, not the `3.0` a plain sum might give). A posting
/// booked against several lots gets the balance after all of them. Keyed by the posting's file and the byte its span starts at, for the
/// postings written in a transaction: not padding's (which share their `pad`'s place) or a plugin's.
pub fn running(ledger: &Parsed) -> HashMap<(String, usize), Totals> {
    let mut by_account: HashMap<String, Inventory> = HashMap::new();
    let mut out = HashMap::new();
    for d in &ledger.directives {
        let Kind::Transaction { flag, postings, .. } = &d.kind else {
            continue;
        };
        let entry = d.span.range();
        for p in postings {
            let Some(u) = &p.units else { continue };
            let (Maybe::Some(n), Maybe::Some(c)) = (&u.number, &u.currency) else {
                continue;
            };
            // the posting's account and every account above it hold it
            let mut name = p.account.as_str();
            loop {
                let cost = match &p.cost {
                    Some(PostingCost::Cost(c)) => Some(c),
                    _ => None,
                };
                by_account
                    .entry(name.to_owned())
                    .or_default()
                    .add(*n, c, cost);
                match name.rfind(':') {
                    Some(i) => name = &name[..i],
                    None => break,
                }
            }
            let at = p.span.range();
            if let Some(m) = &p.meta
                && *flag != 'P'
                && entry.start < at.start
                && at.end <= entry.end
            {
                out.insert(
                    (m.file.to_string(), p.span.range().start),
                    units(&by_account[&p.account]),
                );
            }
        }
    }
    out
}

/// `units(inventory)`: the lots folded by currency, in their order.
fn units(inv: &Inventory) -> Totals {
    let mut folded: Inventory = Inventory::default();
    for p in inv.iter() {
        folded.add(p.number, &p.currency, None);
    }
    let mut t = Totals::default();
    for p in folded.iter() {
        t.add(&p.currency, p.number);
    }
    t
}

/// `10.00 CNY, 2 KITE`: the non-zero amounts, by currency.
pub fn show(t: &Totals) -> String {
    let mut parts: Vec<(&String, &Decimal)> = t.iter().filter(|(_, n)| !n.is_zero()).collect();
    parts.sort_by(|a, b| a.0.cmp(b.0));
    if parts.is_empty() {
        return "0".to_owned();
    }
    parts
        .iter()
        .map(|(c, n)| format!("{n} {c}"))
        .collect::<Vec<_>>()
        .join(", ")
}
