//! Reports over a ledger (docs/reports.md): each equal to Fava's or beanquery's for the same ledger and parameters.

pub mod inventory;
pub mod period;
pub mod prices;
pub mod tree;

use std::sync::Arc;

use adzuki_core::Date;
use adzuki_core::data::Directive;
use adzuki_engine::Parsed;

use crate::inventory::Conversion;
use crate::period::DateRange;
use crate::prices::Prices;
use crate::tree::Tree;

/// A ledger seen through Fava's filters: the period's entries, and the prices of the whole ledger.
pub struct Filtered<'a> {
    pub ledger: &'a Parsed,
    pub entries: Vec<Arc<Directive>>,
    pub range: Option<DateRange>,
    pub prices: Prices,
}

impl<'a> Filtered<'a> {
    /// The entries of `range` as Fava's time filter makes them (Beancount's `clamp_opt`), or all of them.
    pub fn new(ledger: &'a Parsed, range: Option<DateRange>) -> Self {
        let entries = match range {
            Some(r) => adzuki_query::summarize::clamp(
                ledger.directives.clone(),
                r.begin,
                r.end,
                &ledger.options,
            ),
            None => ledger.directives.clone(),
        };
        Self {
            ledger,
            entries,
            range,
            prices: Prices::new(ledger.directives.iter().map(|d| &**d)),
        }
    }

    /// The day prices are taken on: the period's last day, or none (the latest price).
    pub fn price_date(&self) -> Option<Date> {
        self.range.map(|r| r.end_inclusive())
    }

    pub fn tree(&self) -> Tree {
        Tree::new(self.entries.iter().map(|d| &**d))
    }
}

/// The trial balance: the root of the account tree, every account under it, as JSON.
pub fn trial_balance(f: &Filtered, conversion: &Conversion) -> String {
    f.tree().json("", conversion, &f.prices, f.price_date())
}
