//! `FROM … OPEN ON d CLOSE [ON d] CLEAR`: a period's entries as Beancount's `ops/summarize.py` makes them for
//! beanquery (`open_opt`, `close_opt`, `clear_opt`, in that order).
//!
//! - OPEN ON d: what the entries before `d` leave unbalanced at cost goes to the previous-conversions account; the
//!   income and expense balances before `d` go to the previous-earnings account (and balance assertions after `d` on
//!   those accounts are dropped); then everything before `d` is replaced by the accounts still open, the last price of
//!   each pair, and one "Opening balance for '…' (Summarization)" entry per account against the opening-balances
//!   account, all on the day before.
//! - CLOSE [ON d]: entries on or after `d` are dropped (without a date, none are), and what is left unbalanced at cost
//!   goes to the current-conversions account the day before (without a date, on the last entry's date).
//! - CLEAR: the income and expense balances of all the entries go to the current-earnings account, on the last
//!   entry's date.
//!
//! [`clamp`] is Fava's time filter, Beancount's `clamp_opt`.
//!
//! Account names come from the ledger's options; accounts are taken in name order, an account's positions in the
//! order they first appeared.

use std::collections::BTreeMap;
use std::sync::Arc;

use adzuki_core::data::{Amount, Cost, Directive, Kind, Maybe, Meta, Posting, PostingCost};
use adzuki_core::inventory::{Inventory, Position};
use adzuki_core::{Date, Decimal};
use adzuki_core::{FileId, Span};
use adzuki_syntax::options::Options;

use crate::compile::Entries;

fn units(p: &Posting) -> Option<Position> {
    let u = p.units.as_ref()?;
    let (Maybe::Some(n), Maybe::Some(c)) = (&u.number, &u.currency) else {
        return None;
    };
    let cost = match &p.cost {
        Some(PostingCost::Cost(c)) => Some(c.clone()),
        _ => None,
    };
    Some(Position {
        number: *n,
        currency: c.clone(),
        cost,
    })
}

fn day_before(d: Date) -> Date {
    d.add_days(-1).unwrap_or(d)
}

fn amount(n: Decimal, c: &str) -> Amount {
    Amount {
        number: Maybe::Some(n),
        currency: Maybe::Some(c.to_owned()),
    }
}

fn posting(
    account: &str,
    number: Decimal,
    currency: &str,
    cost: Option<Cost>,
    price: Option<Amount>,
) -> Posting {
    Posting {
        account: account.to_owned(),
        units: Some(amount(number, currency)),
        cost: cost.map(PostingCost::Cost),
        price,
        flag: None,
        meta: None,
        span: Span {
            file: FileId(0),
            start: 0,
            end: 0,
        },
    }
}

fn transaction(
    date: Date,
    flag: char,
    narration: String,
    postings: Vec<Posting>,
) -> Arc<Directive> {
    // where Beancount says each step's entries come from
    let meta = match flag {
        'C' => Meta::new("<conversions>", crate::value::MINUS_ONE),
        'T' => Meta::new("<transfer_balances>", 0),
        _ => Meta::new("<summarize>", 0),
    };
    Arc::new(Directive {
        date,
        meta,
        kind: Kind::Transaction {
            flag,
            payee: None,
            narration,
            tags: Default::default(),
            links: Default::default(),
            postings,
        },
        span: Span {
            file: FileId(0),
            start: 0,
            end: 0,
        },
    })
}

/// The accounts summarization uses, from the options: `Equity:Earnings:Previous` and so on.
struct Accounts {
    income: String,
    expenses: String,
    previous_earnings: String,
    previous_balances: String,
    previous_conversions: String,
    current_earnings: String,
    current_conversions: String,
    conversion_currency: String,
}

impl Accounts {
    fn new(o: &Options) -> Self {
        let [_, _, equity, income, expenses] = o.root_names();
        let equity_leaf = |name: &str| format!("{equity}:{}", o.str(name).unwrap_or(""));
        Self {
            income: income.to_owned(),
            expenses: expenses.to_owned(),
            previous_earnings: equity_leaf("account_previous_earnings"),
            previous_balances: equity_leaf("account_previous_balances"),
            previous_conversions: equity_leaf("account_previous_conversions"),
            current_earnings: equity_leaf("account_current_earnings"),
            current_conversions: equity_leaf("account_current_conversions"),
            conversion_currency: o.str("conversion_currency").unwrap_or("NOTHING").to_owned(),
        }
    }

    fn income_statement(&self, account: &str) -> bool {
        let root = account.split(':').next().unwrap_or("");
        root == self.income || root == self.expenses
    }
}

/// Each account's balance over the transactions before `date` (all of them without one), accounts sorted, the empty
/// ones kept; and the index of the first entry on or after `date` (`balance_by_account`).
fn balances(
    entries: &[Arc<Directive>],
    date: Option<Date>,
) -> (BTreeMap<String, Inventory>, usize) {
    let index = date.map_or(entries.len(), |x| entries.partition_point(|d| d.date < x));
    let mut out: BTreeMap<String, Inventory> = BTreeMap::new();
    for d in &entries[..index] {
        if let Kind::Transaction { postings, .. } = &d.kind {
            for p in postings {
                let inv = out.entry(p.account.clone()).or_default();
                if let Some(pos) = units(p) {
                    inv.add(pos.number, &pos.currency, pos.cost.as_ref());
                }
            }
        }
    }
    (out, index)
}

/// A position's cost, or its units without one (`convert.get_cost`).
fn cost_of(p: &Position) -> (Decimal, String) {
    match &p.cost {
        Some(c) => (p.number * c.number, c.currency.clone()),
        None => (p.number, p.currency.clone()),
    }
}

/// One entry per account with a balance, against `other` at cost (`create_entries_from_balances`): the balance
/// itself, or its negation (`direction` false).
fn entries_from_balances(
    balances: &BTreeMap<String, Inventory>,
    date: Date,
    other: &str,
    direction: bool,
    flag: char,
    narration: &str,
) -> Vec<Arc<Directive>> {
    let sign = |n: Decimal| if direction { n } else { -n };
    balances
        .iter()
        .filter(|(_, inv)| !inv.is_empty())
        .map(|(account, inv)| {
            let mut ps = Vec::new();
            for p in inv.iter() {
                ps.push(posting(
                    account,
                    sign(p.number),
                    &p.currency,
                    p.cost.clone(),
                    None,
                ));
                let (n, c) = cost_of(p);
                ps.push(posting(other, -sign(n), &c, None, None));
            }
            transaction(date, flag, narration.replace("{account}", account), ps)
        })
        .collect()
}

/// Income and expense balances before `date` (of all the entries without one) moved to `to` (`transfer_balances`).
fn transfer(
    entries: Vec<Arc<Directive>>,
    date: Option<Date>,
    to: &str,
    acc: &Accounts,
) -> Vec<Arc<Directive>> {
    let Some(last) = entries.last().map(|d| d.date) else {
        return entries;
    };
    let (mut balances, index) = balances(&entries, date);
    balances.retain(|a, _| acc.income_statement(a));
    let on = date.map_or(last, day_before);
    let new = entries_from_balances(
        &balances,
        on,
        to,
        false,
        'T',
        "Transfer balance for '{account}' (Transfer balance)",
    );
    let mut entries = entries;
    let after: Vec<Arc<Directive>> = entries
        .split_off(index)
        .into_iter()
        .filter(
            |d| !matches!(&d.kind, Kind::Balance { account, .. } if balances.contains_key(account)),
        )
        .collect();
    entries.extend(new);
    entries.extend(after);
    entries
}

/// Python's `str(Inventory)`: its positions sorted as Beancount sorts them, in parentheses.
fn inventory_text(inv: &Inventory) -> String {
    let parts: Vec<String> = crate::value::sorted_positions(inv)
        .into_iter()
        .map(crate::value::position_text)
        .collect();
    format!("({})", parts.join(", "))
}

/// What the transactions before `date` (all without one) leave unbalanced at cost, moved to `to` (`conversions`).
fn conversions(
    entries: Vec<Arc<Directive>>,
    date: Option<Date>,
    to: &str,
    acc: &Accounts,
) -> Vec<Arc<Directive>> {
    let index = date.map_or(entries.len(), |x| entries.partition_point(|d| d.date < x));
    let mut all: Inventory = Inventory::default();
    for d in &entries[..index] {
        if let Kind::Transaction { postings, .. } = &d.kind {
            for p in postings {
                if let Some(pos) = units(p) {
                    all.add(pos.number, &pos.currency, pos.cost.as_ref());
                }
            }
        }
    }
    let mut at_cost: Inventory = Inventory::default();
    for p in all.iter() {
        let (n, c) = cost_of(p);
        at_cost.add(n, &c, None);
    }
    if at_cost.is_empty() {
        return entries;
    }
    let on = match date {
        Some(d) => day_before(d),
        None => match entries.last() {
            Some(d) => d.date,
            None => return entries,
        },
    };
    let price = amount(Decimal::new(false, 0, 0), &acc.conversion_currency);
    let ps = at_cost
        .iter()
        .map(|p| posting(to, -p.number, &p.currency, None, Some(price.clone())))
        .collect();
    let new = transaction(
        on,
        'C',
        format!("Conversion for {}", inventory_text(&all)),
        ps,
    );
    let mut entries = entries;
    entries.insert(index, new);
    entries
}

/// Beancount's `entry_sortkey`: date, then opens and balances first and documents and closes last, then line.
fn sortkey(d: &Directive) -> (Date, i8, i64) {
    let rank = match d.kind {
        Kind::Open { .. } => -2,
        Kind::Balance { .. } => -1,
        Kind::Document { .. } => 1,
        Kind::Close { .. } => 2,
        _ => 0,
    };
    (d.date, rank, crate::value::lineno(&d.meta))
}

/// Everything before `date` replaced by the accounts still open then, the last price of each pair, and one opening
/// entry per account, the day before (`summarize`).
fn summarize(entries: Vec<Arc<Directive>>, date: Date, acc: &Accounts) -> Vec<Arc<Directive>> {
    let (balances, index) = balances(&entries, Some(date));
    let summaries = entries_from_balances(
        &balances,
        day_before(date),
        &acc.previous_balances,
        true,
        'S',
        "Opening balance for '{account}' (Summarization)",
    );
    // the open entries of accounts not closed before the date, the earliest of each, in ledger order
    let mut opens: BTreeMap<&str, (usize, &Arc<Directive>)> = BTreeMap::new();
    // the last price entry of each (currency, quote), the pairs in the order first seen
    let mut prices: Vec<((&str, &str), &Arc<Directive>)> = Vec::new();
    for (i, d) in entries[..index].iter().enumerate() {
        match &d.kind {
            Kind::Open { account, .. } => {
                if opens
                    .get(account.as_str())
                    .is_none_or(|(_, e)| d.date < e.date)
                {
                    opens.insert(account, (i, d));
                }
            }
            Kind::Close { account } => {
                opens.remove(account.as_str());
            }
            Kind::Price { currency, amount } => {
                if let Maybe::Some(q) = &amount.currency {
                    let pair = (currency.as_str(), q.as_str());
                    match prices.iter_mut().find(|x| x.0 == pair) {
                        Some(x) => x.1 = d,
                        None => prices.push((pair, d)),
                    }
                }
            }
            _ => {}
        }
    }
    let mut opens: Vec<(usize, &Arc<Directive>)> = opens.into_values().collect();
    opens.sort_by_key(|x| x.0);
    let mut prices: Vec<&Arc<Directive>> = prices.into_iter().map(|x| x.1).collect();
    prices.sort_by_key(|d| sortkey(d));
    let mut before: Vec<Arc<Directive>> = opens.into_iter().map(|(_, d)| d.clone()).collect();
    before.extend(prices.into_iter().cloned());
    before.extend(summaries);
    before.sort_by_key(|d| sortkey(d));
    let mut entries = entries;
    before.extend(entries.split_off(index));
    before
}

/// The entries of the period from `begin` to `end` (exclusive), as Beancount's `clamp_opt` makes them for Fava's time
/// filter: income and expenses before `begin` moved to the previous-earnings account, everything before it summarized
/// against the opening-balances account, entries from `end` on dropped, and what is left unbalanced at cost moved to
/// the current-conversions account. Unlike OPEN ON, no previous conversions are made.
pub fn clamp(
    entries: Vec<Arc<Directive>>,
    begin: Date,
    end: Date,
    options: &Options,
) -> Vec<Arc<Directive>> {
    let acc = Accounts::new(options);
    let mut entries = transfer(entries, Some(begin), &acc.previous_earnings, &acc);
    entries = summarize(entries, begin, &acc);
    entries.truncate(entries.partition_point(|e| e.date < end));
    conversions(entries, Some(end), &acc.current_conversions, &acc)
}

/// The entries a FROM clause with OPEN, CLOSE or CLEAR reads.
pub fn apply(
    entries: Vec<Arc<Directive>>,
    clauses: &Entries,
    options: &Options,
) -> Vec<Arc<Directive>> {
    let acc = Accounts::new(options);
    let mut entries = entries;
    if let Some(open) = clauses.open {
        entries = conversions(entries, Some(open), &acc.previous_conversions, &acc);
        entries = transfer(entries, Some(open), &acc.previous_earnings, &acc);
        entries = summarize(entries, open, &acc);
    }
    if let Some(close) = clauses.close {
        if let Some(d) = close {
            entries.truncate(entries.partition_point(|e| e.date < d));
        }
        entries = conversions(entries, close, &acc.current_conversions, &acc);
    }
    if clauses.clear {
        entries = transfer(entries, None, &acc.current_earnings, &acc);
    }
    entries
}
