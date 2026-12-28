//! Reports over a ledger (docs/reports.md): each equal to Fava's or beanquery's for the same ledger and parameters.

pub mod budgets;
pub mod cashflow;
pub mod charts;
pub mod filter;
pub mod gains;
pub mod holdings;
pub mod inventory;
pub mod journal;
pub mod named;
pub mod options;
pub mod period;
pub mod prices;
pub mod register;
pub mod returns;
pub mod search;
pub mod stats;
#[cfg(test)]
mod testing;
pub mod tree;
pub mod valuation;

use std::sync::Arc;

use adzuki_core::Date;
use adzuki_core::data::{Directive, Kind};
use adzuki_engine::Parsed;

use crate::budgets::Budgets;
use crate::filter::Filters;
use crate::inventory::Conversion;
use crate::options::FavaOptions;
use crate::period::DateRange;
use crate::prices::Prices;
use crate::tree::{Tree, TreeNode, View};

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
        Self::with(ledger, &Filters::default(), range)
    }

    /// The entries `filters` keep, then of those the ones of `range`: Fava's order, so a period's opening balances
    /// are of the entries kept.
    pub fn with(ledger: &'a Parsed, filters: &Filters, range: Option<DateRange>) -> Self {
        let entries = filters.apply(&ledger.directives);
        let entries = match range {
            Some(r) => adzuki_query::summarize::clamp(entries, r.begin, r.end, &ledger.options),
            None => entries,
        };
        let fava = FavaOptions::new(ledger.directives.iter().map(|d| &**d));
        Self {
            ledger,
            entries,
            range,
            prices: Prices::new(ledger.directives.iter().map(|d| &**d)),
            budgets: Budgets::new(ledger.directives.iter().map(|d| &**d), fava.fiscal_year_end),
            fava,
        }
    }

    /// The day prices are taken on: the period's last day, or none (the latest price).
    pub fn price_date(&self) -> Option<Date> {
        self.range.map(|r| r.end_inclusive())
    }

    /// What Fava runs queries over: these entries, with all the ledger's prices, each once.
    pub fn with_prices(&self) -> Vec<Arc<Directive>> {
        let price = |d: &&Arc<Directive>| matches!(d.kind, Kind::Price { .. });
        let own = self.entries.iter().filter(|d| !price(d));
        let mut all: Vec<Arc<Directive>> = own
            .chain(self.ledger.directives.iter().filter(price))
            .cloned()
            .collect();
        all.sort_by_key(|d| {
            let rank = match d.kind {
                Kind::Open { .. } => -2,
                Kind::Balance { .. } => -1,
                Kind::Document { .. } => 1,
                Kind::Close { .. } => 2,
                _ => 0,
            };
            (d.date, rank)
        });
        all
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
pub fn trial_balance(f: &Filtered, conversion: &Conversion) -> TreeNode {
    f.tree().subtree("", &f.view(conversion))
}

/// Each account's own balance, by account, as JSON.
pub fn balances(f: &Filtered, conversion: &Conversion) -> String {
    f.tree().balances_json(&f.view(conversion))
}

/// The balance sheet: Assets, Liabilities and Equity, with the period closed into Equity.
pub fn balance_sheet(f: &Filtered, conversion: &Conversion) -> [TreeNode; 3] {
    let mut tree = f.tree();
    tree.cap(&f.ledger.options);
    let view = f.view(conversion);
    let [assets, liabilities, equity, _, _] = f.ledger.options.root_names();
    [assets, liabilities, equity].map(|root| tree.subtree(root, &view))
}

/// The journal of `account`, with its subaccounts unless Fava's `account-journal-include-children` is false.
pub fn account_journal(f: &Filtered, account: &str, conversion: &Conversion) -> String {
    journal::journal(f, account, f.fava.journal_children, conversion)
}

/// The income statement: Income, the net profit, Expenses.
pub fn income_statement(f: &Filtered, conversion: &Conversion) -> [TreeNode; 3] {
    let tree = f.tree();
    let view = f.view(conversion);
    let [_, _, _, income, expenses] = f.ledger.options.root_names();
    [
        tree.subtree(income, &view),
        tree.net_profit(&f.ledger.options, NET_PROFIT, &view),
        tree.subtree(expenses, &view),
    ]
}

/// The account the income statement gives the net profit, as Fava names it.
pub const NET_PROFIT: &str = "Net Profit";

/// Several trees as a JSON array.
pub fn trees_json(trees: &[TreeNode]) -> String {
    let items: Vec<String> = trees.iter().map(TreeNode::json).collect();
    format!("[{}]", items.join(","))
}
