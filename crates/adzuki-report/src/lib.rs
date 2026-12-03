//! Reports over a ledger (docs/reports.md): each equal to Fava's or beanquery's for the same ledger and parameters.

pub mod budgets;
pub mod cashflow;
pub mod charts;
pub mod gains;
pub mod holdings;
pub mod inventory;
pub mod journal;
pub mod options;
pub mod period;
pub mod prices;
pub mod register;
pub mod returns;
pub mod stats;
#[cfg(test)]
mod testing;
pub mod tree;

use std::sync::Arc;

use adzuki_core::Date;
use adzuki_core::data::Directive;
use adzuki_engine::Parsed;

use crate::budgets::Budgets;
use crate::inventory::Conversion;
use crate::options::FavaOptions;
use crate::period::DateRange;
use crate::prices::Prices;
use crate::tree::{Tree, View};

/// A ledger seen through Fava's filters: the period's entries, and the prices of the whole ledger.
pub struct Filtered<'a> {
    pub ledger: &'a Parsed,
    pub entries: Vec<Arc<Directive>>,
    pub range: Option<DateRange>,
    pub prices: Prices,
    pub fava: FavaOptions,
    pub budgets: Budgets,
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
        let fava = FavaOptions::new(ledger.directives.iter().map(|d| &**d));
        Self {
            ledger,
            entries,
            range,
            prices: Prices::new(ledger.directives.iter().map(|d| &**d)),
            fava,
            budgets: Budgets::new(ledger.directives.iter().map(|d| &**d), fava.fiscal_year_end),
        }
    }

    /// The day prices are taken on: the period's last day, or none (the latest price).
    pub fn price_date(&self) -> Option<Date> {
        self.range.map(|r| r.end_inclusive())
    }

    pub fn tree(&self) -> Tree {
        Tree::new(self.entries.iter().map(|d| &**d))
    }

    /// How balances are shown with `conversion`: on the period's last day, with costs under `at_value`.
    pub fn view<'b>(&'b self, conversion: &'b Conversion) -> View<'b> {
        View {
            conversion,
            prices: &self.prices,
            date: self.price_date(),
            with_cost: *conversion == Conversion::AtValue,
        }
    }
}

/// The trial balance: the root of the account tree, every account under it.
pub fn trial_balance(f: &Filtered, conversion: &Conversion) -> String {
    f.tree().json("", &f.view(conversion))
}

/// Each account's own balance, by account.
pub fn balances(f: &Filtered, conversion: &Conversion) -> String {
    f.tree().balances_json(&f.view(conversion))
}

/// The balance sheet: Assets, Liabilities and Equity, with the period closed into Equity.
pub fn balance_sheet(f: &Filtered, conversion: &Conversion) -> String {
    let mut tree = f.tree();
    tree.cap(&f.ledger.options);
    let view = f.view(conversion);
    let [assets, liabilities, equity, _, _] = f.ledger.options.root_names();
    format!(
        "[{},{},{}]",
        tree.json(assets, &view),
        tree.json(liabilities, &view),
        tree.json(equity, &view)
    )
}

/// The journal of `account`, with its subaccounts unless Fava's `account-journal-include-children` is false.
pub fn account_journal(f: &Filtered, account: &str, conversion: &Conversion) -> String {
    journal::journal(f, account, f.fava.journal_children, conversion)
}

/// The income statement: Income, the net profit, Expenses.
pub fn income_statement(f: &Filtered, conversion: &Conversion) -> String {
    let tree = f.tree();
    let view = f.view(conversion);
    let [_, _, _, income, expenses] = f.ledger.options.root_names();
    format!(
        "[{},{},{}]",
        tree.json(income, &view),
        tree.net_profit(&f.ledger.options, "Net Profit", &view),
        tree.json(expenses, &view)
    )
}
