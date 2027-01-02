//! What the entries of a journal come to.

use adzuki_core::Decimal;
use adzuki_core::data::{Amount as Units, Directive, Kind, Maybe, Posting};
use adzuki_engine::Parsed;
use adzuki_report::Filtered;
use adzuki_report::inventory::{Balance, Conversion, Totals, add_posting};
use adzuki_report::journal::listed;

/// Where the entries that sum up the time before and after a period say they are from.
pub const SUMS: [&str; 3] = ["<summarize>", "<transfer_balances>", "<conversions>"];

/// What a transaction is, by the accounts it is between.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    Earned,
    Spent,
    /// Money that comes back to an expense.
    Refunded,
    /// From one of one's own accounts to another.
    Moved,
}

pub fn category(ledger: &Parsed, postings: &[Posting]) -> Option<Category> {
    let [assets, liabilities, _, income, expenses] = ledger.options.root_names();
    let root = |p: &Posting| p.account.split(':').next().unwrap_or("").to_owned();
    let has = |name: &str| postings.iter().any(|p| root(p) == name);
    match (has(income), has(expenses)) {
        (true, false) => Some(Category::Earned),
        // money that comes back to an expense is a refund, not an expense
        (false, true) if refunds(postings, expenses) => Some(Category::Refunded),
        (false, true) => Some(Category::Spent),
        (false, false) => (postings.len() == 2
            && postings
                .iter()
                .all(|p| [assets, liabilities].contains(&&*root(p))))
        .then_some(Category::Moved),
        (true, true) => None,
    }
}

/// Whether every expense of a transaction with an amount goes below zero.
fn refunds(postings: &[Posting], expenses: &str) -> bool {
    let mut of = postings
        .iter()
        .filter(|p| p.account.split(':').next() == Some(expenses))
        .filter_map(|p| p.units.as_ref().and_then(parts))
        .peekable();
    of.peek().is_some() && of.all(|(n, _)| n.is_sign_negative() && !n.is_zero())
}

pub fn parts(a: &Units) -> Option<(Decimal, &str)> {
    match (&a.number, &a.currency) {
        (Maybe::Some(n), Maybe::Some(c)) => Some((*n, c)),
        _ => None,
    }
}

/// What a transaction moved: its postings that add to an account, each converted on its day.
pub fn moved(d: &Directive, f: &Filtered, conversion: &Conversion) -> Totals {
    let mut sum = Totals::default();
    if let Kind::Transaction { postings, .. } = &d.kind {
        for p in postings {
            let mut one = Balance::default();
            add_posting(&mut one, p);
            for (c, n) in conversion.apply(&one, &f.prices, Some(d.date)).iter() {
                if !n.is_sign_negative() {
                    sum.add(c, *n);
                }
            }
        }
    }
    sum
}

/// The entries of a journal, the oldest first. What a search or a day finds (`found`) is what was entered, not what
/// sums up the time before.
pub fn entries<'f>(f: &'f Filtered, found: bool) -> Vec<&'f Directive> {
    listed(f)
        .filter(|d| !found || !SUMS.contains(&&*d.meta.file))
        .filter(|d| !found || f.range.is_none_or(|r| d.date >= r.begin))
        .collect()
}
