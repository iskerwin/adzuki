//! Statistics as Fava's statistics page gives them (`get_statistics`): the period's entries by type, each account's
//! own balance in units, and balance directives for the accounts marked to be kept up to date.

use std::collections::HashMap;

use adzuki_core::Date;
use adzuki_core::data::{Kind, MetaValue};
use adzuki_engine::Parsed;
use adzuki_query::render::json_string;

use crate::Filtered;
use crate::inventory::Conversion;
use crate::journal::accounts;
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

/// What the last entry of an account that its balance rests on says (Fava's `uptodate_status`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    /// A balance check that passed.
    Passed,
    /// A balance check that failed.
    Failed,
    /// A transaction, with no check after it.
    Unchecked,
}

/// Where an opened account stands, in the whole ledger.
pub struct AccountState {
    pub account: String,
    /// The last entry about it, unless that closes it.
    pub last: Option<Date>,
    /// For accounts whose `open` has `fava-uptodate-indication`.
    pub standing: Option<Standing>,
    /// `balance` directives with today's balance, for those of them that haven't just been checked.
    pub to_check: Option<String>,
}

/// The opened accounts, in the order of their first `open`.
pub fn account_states(ledger: &Parsed, today: Date) -> Vec<AccountState> {
    let all = &ledger.directives;
    let mut last: HashMap<&str, Option<Date>> = HashMap::new();
    let mut standing: HashMap<&str, Standing> = HashMap::new();
    for d in all.iter().rev() {
        match &d.kind {
            Kind::Transaction { flag: 'U', .. } => {}
            Kind::Transaction { postings, .. } => {
                for p in postings {
                    last.entry(&p.account).or_insert(Some(d.date));
                    standing.entry(&p.account).or_insert(Standing::Unchecked);
                }
            }
            kind => {
                let closes = matches!(kind, Kind::Close { .. });
                for a in accounts(d) {
                    last.entry(a).or_insert((!closes).then_some(d.date));
                }
                if let Kind::Balance {
                    account,
                    diff_amount,
                    ..
                } = kind
                {
                    let s = if diff_amount.is_some() {
                        Standing::Failed
                    } else {
                        Standing::Passed
                    };
                    standing.entry(account).or_insert(s);
                }
            }
        }
    }
    let mut tree = None;
    let mut states: Vec<AccountState> = Vec::new();
    let mut places: HashMap<&str, usize> = HashMap::new();
    for d in all {
        let Kind::Open { account, .. } = &d.kind else {
            continue;
        };
        let i = *places.entry(account).or_insert_with(|| {
            states.push(AccountState {
                account: account.clone(),
                last: last.get(account.as_str()).copied().flatten(),
                standing: None,
                to_check: None,
            });
            states.len() - 1
        });
        if !d.meta.get("fava-uptodate-indication").is_some_and(truthy) {
            continue;
        }
        states[i].standing = standing.get(account.as_str()).copied();
        if states[i].standing != Some(Standing::Passed) {
            let tree = tree.get_or_insert_with(|| Tree::new(all.iter().map(|d| &**d)));
            let mut s = String::new();
            for (currency, n) in tree.units(account).iter() {
                s += &format!(
                    "{today} balance {account:<28} {:>15} {currency}\n",
                    n.to_string()
                );
            }
            states[i].to_check = Some(s);
        }
    }
    states
}

/// How many of the entries there are of each type, by Beancount's name for it; none left out.
pub fn counts(f: &Filtered) -> [(&'static str, usize); 12] {
    let mut counts = TYPES.map(|t| (t, 0));
    for d in &f.entries {
        if let Some(c) = counts.iter_mut().find(|(t, _)| *t == d.type_name()) {
            c.1 += 1;
        }
    }
    counts
}

/// The statistics as JSON: `{entries_by_type, balances, all_balance_directives}`.
pub fn statistics(f: &Filtered, today: Date) -> String {
    let by_type: Vec<String> = counts(f)
        .iter()
        .map(|(t, n)| format!("\"{t}\":{n}"))
        .collect();
    let states = account_states(f.ledger, today);
    let to_check: String = states.into_iter().filter_map(|s| s.to_check).collect();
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
        json_string(&to_check)
    )
}
