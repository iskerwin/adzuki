//! `FROM … OPEN ON d CLOSE [ON d] CLEAR`: a period's entries as Beancount summarizes them for beanquery.
//!
//! - OPEN ON d: income and expense balances before `d` are transferred to the previous-earnings account; what the
//!   entries before `d` leave unbalanced at cost goes to the previous-conversions account; then every account's balance
//!   before `d` becomes one entry, "Opening balance for '…' (Summarization)", dated the day before, against the
//!   opening-balances account.
//! - CLOSE [ON d]: entries on or after `d` are dropped (without a date, none are), and what is left unbalanced at cost
//!   goes to the current-conversions account the day before.
//! - CLEAR: income and expense balances are transferred to the current-earnings account the day before the close.
//!
//! Account names come from the ledger's options. Transfers and summaries list an account's positions in the order
//! they first appeared; accounts are sorted by name.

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
    crate::exec::add_days(d, -1).unwrap_or(d)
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

/// Each account's balance over the transactions before `date` (all of them without one), accounts sorted.
fn balances(
    entries: &[Arc<Directive>],
    date: Option<Date>,
    keep: impl Fn(&str) -> bool,
) -> BTreeMap<String, Inventory> {
    let mut out: BTreeMap<String, Inventory> = BTreeMap::new();
    for d in entries.iter().filter(|d| date.is_none_or(|x| d.date < x)) {
        if let Kind::Transaction { postings, .. } = &d.kind {
            for p in postings.iter().filter(|p| keep(&p.account)) {
                if let Some(pos) = units(p) {
                    out.entry(p.account.clone()).or_default().add(
                        pos.number,
                        &pos.currency,
                        pos.cost.as_ref(),
                    );
                }
            }
        }
    }
    out.retain(|_, inv| !inv.is_empty());
    out
}

/// `entries` with `new` inserted after every entry dated on or before `new`'s date.
fn insert(mut entries: Vec<Arc<Directive>>, new: Vec<Arc<Directive>>) -> Vec<Arc<Directive>> {
    let Some(date) = new.first().map(|d| d.date) else {
        return entries;
    };
    let at = entries.partition_point(|d| d.date <= date);
    entries.splice(at..at, new);
    entries
}

/// Income and expense balances before `date` moved to `to`, dated the day before.
fn transfer(
    entries: Vec<Arc<Directive>>,
    date: Date,
    to: &str,
    acc: &Accounts,
) -> Vec<Arc<Directive>> {
    let on = day_before(date);
    let new: Vec<Arc<Directive>> = balances(&entries, Some(date), |a| acc.income_statement(a))
        .into_iter()
        .map(|(account, inv)| {
            let mut ps = Vec::new();
            for p in inv.iter() {
                ps.push(posting(
                    &account,
                    -p.number,
                    &p.currency,
                    p.cost.clone(),
                    None,
                ));
                ps.push(posting(to, p.number, &p.currency, p.cost.clone(), None));
            }
            transaction(
                on,
                'T',
                format!("Transfer balance for '{account}' (Transfer balance)"),
                ps,
            )
        })
        .collect();
    insert(entries, new)
}

/// Python's `str(Inventory)`: its positions sorted as Beancount sorts them, in parentheses.
fn inventory_text(inv: &Inventory) -> String {
    let mut ps: Vec<&Position> = inv.iter().collect();
    ps.sort_by(|a, b| {
        position_key(a)
            .cmp(&position_key(b))
            .then_with(|| a.number.cmp_value(b.number))
    });
    let parts: Vec<String> = ps.iter().map(|p| crate::value::position_text(p)).collect();
    format!("({})", parts.join(", "))
}

/// Beancount's order of positions: common currencies first, then by name; then by cost.
fn position_key(p: &Position) -> (usize, String, String, String) {
    const ORDER: [&str; 8] = ["USD", "EUR", "JPY", "CAD", "GBP", "AUD", "NZD", "CHF"];
    let rank = ORDER
        .iter()
        .position(|c| *c == p.currency)
        .unwrap_or(ORDER.len());
    let (cn, cc) = p.cost.as_ref().map_or((String::new(), String::new()), |c| {
        (c.number.to_string(), c.currency.clone())
    });
    (rank, p.currency.clone(), cc, cn)
}

/// What the transactions before `date` leave unbalanced at cost, moved to `to` the day before.
fn conversions(
    entries: Vec<Arc<Directive>>,
    date: Date,
    to: &str,
    acc: &Accounts,
) -> Vec<Arc<Directive>> {
    let mut all: Inventory = Inventory::default();
    for d in entries.iter().filter(|d| d.date < date) {
        if let Kind::Transaction { postings, .. } = &d.kind {
            for p in postings {
                if let Some(pos) = units(p) {
                    all.add(pos.number, &pos.currency, pos.cost.as_ref());
                }
            }
        }
    }
    // the balance at cost, its positions in the balance's order
    let mut at_cost: Inventory = Inventory::default();
    for p in all.iter() {
        match &p.cost {
            Some(c) => at_cost.add(p.number * c.number, &c.currency, None),
            None => at_cost.add(p.number, &p.currency, None),
        };
    }
    if at_cost.is_empty() {
        return entries;
    }
    let zero = Decimal::new(false, 0, 0);
    let price = amount(zero, &acc.conversion_currency);
    let ps = at_cost
        .iter()
        .map(|p| posting(to, -p.number, &p.currency, None, Some(price.clone())))
        .collect();
    let new = transaction(
        day_before(date),
        'C',
        format!("Conversion for {}", inventory_text(&all)),
        ps,
    );
    insert(entries, vec![new])
}

/// The transactions before `date` replaced by one opening entry per account, the day before.
fn summarize(entries: Vec<Arc<Directive>>, date: Date, acc: &Accounts) -> Vec<Arc<Directive>> {
    let on = day_before(date);
    let summary: Vec<Arc<Directive>> = balances(&entries, Some(date), |_| true)
        .into_iter()
        .map(|(account, inv)| {
            let mut ps = Vec::new();
            for p in inv.iter() {
                ps.push(posting(
                    &account,
                    p.number,
                    &p.currency,
                    p.cost.clone(),
                    None,
                ));
                let (n, c) = match &p.cost {
                    Some(cost) => (p.number * cost.number, cost.currency.clone()),
                    None => (p.number, p.currency.clone()),
                };
                ps.push(posting(&acc.previous_balances, -n, &c, None, None));
            }
            transaction(
                on,
                'S',
                format!("Opening balance for '{account}' (Summarization)"),
                ps,
            )
        })
        .collect();
    let (before, after): (Vec<_>, Vec<_>) = entries.into_iter().partition(|d| d.date < date);
    let mut out: Vec<Arc<Directive>> = before
        .into_iter()
        .filter(|d| !matches!(d.kind, Kind::Transaction { .. }))
        .collect();
    out.extend(summary);
    out.extend(after);
    out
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
        entries = transfer(entries, open, &acc.previous_earnings.clone(), &acc);
        entries = conversions(entries, open, &acc.previous_conversions.clone(), &acc);
        entries = summarize(entries, open, &acc);
    }
    // without a date, the close is the day after the last entry
    let close = match clauses.close {
        Some(Some(d)) => Some(d),
        _ => entries
            .last()
            .and_then(|d| crate::exec::add_days(d.date, 1)),
    };
    if let Some(close) = close {
        if clauses.close.is_some() {
            entries.retain(|d| d.date < close);
            entries = conversions(entries, close, &acc.current_conversions.clone(), &acc);
        }
        if clauses.clear {
            entries = transfer(entries, close, &acc.current_earnings.clone(), &acc);
        }
    }
    entries
}
