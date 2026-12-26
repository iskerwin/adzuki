//! An account's journal as Fava shows it (`FavaLedger.account_journal`): each entry of the period that touches the
//! account, with the change it makes and the balance after it, both converted on the entry's date.

use adzuki_core::data::{CustomType, Directive, Kind, MetaValue};
use adzuki_query::render::json_string;

use crate::Filtered;
use crate::inventory::{Balance, Conversion, add_posting};
use crate::tree::{is_under, totals_json};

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

/// Calls `each` with every entry of the period that touches `account` (or, with `children`, a subaccount): its index
/// among the period's entries without prices, the change it makes and the balance after it.
pub fn walk<'f>(
    f: &'f Filtered,
    account: &str,
    children: bool,
    mut each: impl FnMut(usize, &'f Directive, &Balance, &Balance),
) {
    let relevant = |a: &str| {
        if children {
            is_under(a, account)
        } else {
            a == account
        }
    };
    let mut balance = Balance::default();
    for (index, d) in listed(f).enumerate() {
        let mut change = Balance::default();
        let relevant_entry = match &d.kind {
            Kind::Transaction { postings, .. } => {
                let mut any = false;
                for p in postings.iter().filter(|p| relevant(&p.account)) {
                    any = true;
                    add_posting(&mut balance, p);
                    add_posting(&mut change, p);
                }
                any
            }
            _ => accounts(d).into_iter().any(relevant),
        };
        if relevant_entry {
            each(index, d, &change, &balance);
        }
    }
}

/// The period's entries a journal lists: all but prices.
pub fn listed<'f>(f: &'f Filtered) -> impl Iterator<Item = &'f Directive> {
    let entries = f.entries.iter().map(|d| &**d);
    entries.filter(|d| !matches!(d.kind, Kind::Price { .. }))
}

/// The journal of `account` (with its subaccounts when `children`), as a JSON array of
/// `{index, date, type, change, balance}`, `index` counting the period's entries without prices.
pub fn journal(f: &Filtered, account: &str, children: bool, conversion: &Conversion) -> String {
    let mut rows = Vec::new();
    walk(f, account, children, |index, d, change, balance| {
        let at = |b: &Balance| totals_json(&conversion.apply(b, &f.prices, Some(d.date)));
        rows.push(format!(
            "{{\"index\":{index},\"date\":\"{}\",\"type\":{},\"change\":{},\"balance\":{}}}",
            d.date,
            json_string(d.type_name()),
            at(change),
            at(balance)
        ));
    });
    format!("[{}]", rows.join(","))
}
