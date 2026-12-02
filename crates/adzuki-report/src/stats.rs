//! Statistics as Fava's statistics page gives them (`get_statistics`): the period's entries by type, each account's
//! own balance in units, and balance directives for the accounts marked to be kept up to date.

use adzuki_core::Date;
use adzuki_core::data::{Directive, Kind, MetaValue};
use adzuki_query::render::json_string;

use crate::Filtered;
use crate::inventory::Conversion;
use crate::tree::{Tree, View};

/// Python's classes, in Fava's `EntriesByType` order.
const TYPES: [&str; 12] = [
    "Balance",
    "Close",
    "Commodity",
    "Custom",
    "Document",
    "Event",
    "Note",
    "Open",
    "Pad",
    "Price",
    "Query",
    "Transaction",
];

/// Python's truth of a metadata value.
fn truthy(v: &MetaValue) -> bool {
    match v {
        MetaValue::Str(s) | MetaValue::Account(s) => !s.is_empty(),
        MetaValue::Number(n) => !n.is_zero(),
        MetaValue::Bool(b) => *b,
        MetaValue::Null => false,
        MetaValue::Date(_) | MetaValue::Amount(_) | MetaValue::Tolerances(_) => true,
    }
}

/// `uptodate_status` is green: the account's last balance check passed, with no transaction (not flagged `U`) after
/// it. Entries without postings that name the account are passed over.
fn green(all: &[std::sync::Arc<Directive>], account: &str) -> bool {
    for d in all.iter().rev() {
        match &d.kind {
            Kind::Transaction { flag, postings, .. }
                if postings.iter().any(|p| p.account == account) =>
            {
                if *flag != 'U' {
                    return false;
                }
            }
            Kind::Balance {
                account: a,
                diff_amount,
                ..
            } if a == account => return diff_amount.is_none(),
            _ => {}
        }
    }
    false
}

/// `all_balance_directives`: for each account whose Open has a true `fava-uptodate-indication` and isn't green, a
/// `balance` line dated `today` per currency of its balance (the whole ledger's, in units).
fn balance_directives(f: &Filtered, today: Date) -> String {
    let all = &f.ledger.directives;
    let tree = Tree::new(all.iter().map(|d| &**d));
    // by account, in the order first opened; a later Open replaces the line only when it is marked too
    let mut lines: Vec<(&str, Option<String>)> = Vec::new();
    for d in all {
        let Kind::Open { account, .. } = &d.kind else {
            continue;
        };
        let i = match lines.iter().position(|(a, _)| a == account) {
            Some(i) => i,
            None => {
                lines.push((account, None));
                lines.len() - 1
            }
        };
        if d.meta.get("fava-uptodate-indication").is_some_and(truthy) && !green(all, account) {
            let mut s = String::new();
            for (currency, n) in tree.units(account).iter() {
                s += &format!(
                    "{today} balance {account:<28} {:>15} {currency}\n",
                    n.to_string()
                );
            }
            lines[i].1 = Some(s);
        }
    }
    lines.into_iter().filter_map(|(_, s)| s).collect()
}

/// The statistics as JSON: `{entries_by_type, balances, all_balance_directives}`.
pub fn statistics(f: &Filtered, today: Date) -> String {
    let mut counts = [0usize; TYPES.len()];
    for d in &f.entries {
        if let Some(i) = TYPES.iter().position(|t| *t == d.type_name()) {
            counts[i] += 1;
        }
    }
    let by_type: Vec<String> = TYPES
        .iter()
        .zip(counts)
        .map(|(t, n)| format!("\"{t}\":{n}"))
        .collect();
    let view = View {
        conversion: &Conversion::Units,
        prices: &f.prices,
        date: f.price_date(),
        with_cost: false,
    };
    format!(
        "{{\"entries_by_type\":{{{}}},\"balances\":{},\"all_balance_directives\":{}}}",
        by_type.join(","),
        f.tree().balances_json(&view),
        json_string(&balance_directives(f, today))
    )
}
