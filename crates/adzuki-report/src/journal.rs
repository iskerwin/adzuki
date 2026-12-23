//! An account's journal as Fava shows it (`FavaLedger.account_journal`): each entry of the period that touches the
//! account, with the change it makes and the balance after it, both converted on the entry's date.

use adzuki_core::data::{CustomType, Directive, Kind, Maybe, MetaValue, PostingCost};
use adzuki_query::render::json_string;

use crate::Filtered;
use crate::inventory::{Balance, Conversion};
use crate::tree::totals_json;

/// The accounts an entry names when it has no postings (`get_entry_accounts`).
pub(crate) fn accounts(d: &Directive) -> Vec<&str> {
    match &d.kind {
        Kind::Custom { values, .. } => values
            .iter()
            .flatten()
            .filter(|(_, t)| *t == CustomType::Account)
            .filter_map(|(v, _)| match v {
                MetaValue::Str(s) | MetaValue::Account(s) => Some(s.as_str()),
                _ => None,
            })
            .collect(),
        Kind::Pad {
            account,
            source_account,
        } => vec![account, source_account],
        Kind::Open { account, .. }
        | Kind::Close { account }
        | Kind::Balance { account, .. }
        | Kind::Note { account, .. }
        | Kind::Document { account, .. } => vec![account],
        _ => Vec::new(),
    }
}

/// The journal of `account` (with its subaccounts when `children`), as a JSON array of
/// `{index, date, type, change, balance}`, `index` counting the period's entries without prices.
pub fn journal(f: &Filtered, account: &str, children: bool, conversion: &Conversion) -> String {
    let prefix = format!("{account}:");
    let relevant = |a: &str| a == account || (children && a.starts_with(&prefix));
    let mut balance = Balance::default();
    let mut rows = Vec::new();
    let entries = f
        .entries
        .iter()
        .filter(|d| !matches!(d.kind, Kind::Price { .. }));
    for (index, d) in entries.enumerate() {
        let mut change = Balance::default();
        let relevant_entry = match &d.kind {
            Kind::Transaction { postings, .. } => {
                let mut any = false;
                for p in postings.iter().filter(|p| relevant(&p.account)) {
                    any = true;
                    if let Some(u) = &p.units
                        && let (Maybe::Some(n), Maybe::Some(c)) = (&u.number, &u.currency)
                    {
                        let cost = match &p.cost {
                            Some(PostingCost::Cost(c)) => Some(c.clone()),
                            _ => None,
                        };
                        balance.add(&(c.clone(), cost.clone()), *n);
                        change.add(&(c.clone(), cost), *n);
                    }
                }
                any
            }
            _ => accounts(d).into_iter().any(relevant),
        };
        if relevant_entry {
            let at = |b: &Balance| totals_json(&conversion.apply(b, &f.prices, Some(d.date)));
            rows.push(format!(
                "{{\"index\":{index},\"date\":\"{}\",\"type\":{},\"change\":{},\"balance\":{}}}",
                d.date,
                json_string(d.type_name()),
                at(&change),
                at(&balance)
            ));
        }
    }
    format!("[{}]", rows.join(","))
}
