//! What a ledger has besides its reports: its prices, its events, and how much it is used.

use std::collections::{BTreeMap, BTreeSet};

use adzuki_core::data::{Kind, PostingCost};
use adzuki_core::{Date, Decimal};
use adzuki_engine::Parsed;
use adzuki_report::Filtered;
use adzuki_report::stats::{Standing, account_states, counts};
use adzuki_report::tree::is_under;

use crate::facts::Facts;
use crate::journal::SUMS;
use crate::whole::title;

/// A commodity, what its price is in, and the last one there is.
pub struct Pair {
    pub base: String,
    pub quote: String,
    pub last: Option<(Date, Decimal)>,
}

/// What to give prices for: what is held at cost, then the other currencies held, then what else had a price.
pub fn pairs(ledger: &Parsed, facts: &Facts) -> Vec<Pair> {
    let mut at_cost: BTreeMap<(&str, &str), Decimal> = BTreeMap::new();
    let mut held: BTreeMap<&str, Decimal> = BTreeMap::new();
    let mut last: BTreeMap<(&str, &str), (Date, Decimal)> = BTreeMap::new();
    let [assets, liabilities, ..] = ledger.options.root_names();
    for d in &ledger.directives {
        match &d.kind {
            Kind::Transaction { postings, .. } => {
                for p in postings {
                    let own = is_under(&p.account, assets) || is_under(&p.account, liabilities);
                    let Some(u) = p.units.as_ref().filter(|_| own) else {
                        continue;
                    };
                    let (Some(n), Some(c)) = (u.number.as_option(), u.currency.as_option()) else {
                        continue;
                    };
                    let sum = match &p.cost {
                        Some(PostingCost::Cost(q)) => at_cost.entry((c, &q.currency)),
                        _ => {
                            let sum = held.entry(c).or_insert(Decimal::ZERO);
                            *sum = *sum + *n;
                            continue;
                        }
                    };
                    let sum = sum.or_insert(Decimal::ZERO);
                    *sum = *sum + *n;
                }
            }
            Kind::Price { currency, amount } => {
                if let (Some(n), Some(q)) = (amount.number.as_option(), amount.currency.as_option())
                {
                    last.insert((currency, q), (d.date, *n));
                }
            }
            _ => {}
        }
    }
    let mut out: Vec<(&str, &str)> = Vec::new();
    out.extend(
        (at_cost.iter())
            .filter(|(_, n)| !n.is_zero())
            .map(|(k, _)| *k),
    );
    if let Some(base) = facts.operating_currencies.first() {
        let mine: Vec<&str> = out.iter().map(|(c, _)| *c).collect();
        let money = |c: &str| c.len() == 3 && c.bytes().all(|b| b.is_ascii_uppercase());
        let foreign = held.iter().filter(|(c, n)| {
            money(c) && n.abs() > Decimal::new(false, 5, -3) && !mine.contains(*c)
        });
        let foreign: Vec<_> = foreign.map(|(c, _)| (*c, &**base)).collect();
        out.extend(foreign);
    }
    for k in last.keys() {
        if out.len() < 40 && !out.contains(k) {
            out.push(*k);
        }
    }
    out.retain(|(a, b)| a != b);
    let one = |(base, quote): (&str, &str)| Pair {
        last: last.get(&(base, quote)).copied(),
        base: base.to_owned(),
        quote: quote.to_owned(),
    };
    out.into_iter().map(one).collect()
}

/// The prices of one commodity in another that a period has, one or more, the first day first.
pub struct Priced {
    pub base: String,
    pub quote: String,
    pub points: Vec<(Date, Decimal)>,
}

pub fn prices(f: &Filtered, facts: &Facts) -> Vec<Priced> {
    let within = |d: Date| f.range.is_none_or(|r| r.begin <= d && d < r.end);
    let pairs = f.prices.pairs(&facts.operating_currencies).into_iter();
    pairs
        .map(|(base, quote)| Priced {
            base: base.to_owned(),
            quote: quote.to_owned(),
            points: (f.prices.all(base, quote).iter())
                .filter(|(d, _)| within(*d))
                .copied()
                .collect(),
        })
        .filter(|p| !p.points.is_empty())
        .collect()
}

/// The events by their kind, each kind's last first.
pub fn events<'a>(f: &'a Filtered) -> BTreeMap<&'a str, Vec<(Date, &'a str)>> {
    let mut kinds: BTreeMap<&str, Vec<(Date, &str)>> = BTreeMap::new();
    for d in f.entries.iter().rev() {
        if let Kind::Event { kind, description } = &d.kind {
            kinds.entry(kind).or_default().push((d.date, description));
        }
    }
    kinds
}

/// How much is written, by day and by account.
#[derive(Default)]
pub struct Activity {
    /// How many transactions a day has.
    pub days: BTreeMap<Date, usize>,
    pub accounts: BTreeMap<String, Usage>,
    pub payees: usize,
}

#[derive(Default)]
pub struct Usage {
    pub title: String,
    /// By `2026-07`.
    pub months: BTreeMap<String, usize>,
    pub last: Option<Date>,
    pub count: usize,
}

pub fn activity(f: &Filtered) -> Activity {
    let [assets, liabilities, ..] = f.ledger.options.root_names();
    let mut activity = Activity::default();
    let mut names = BTreeSet::new();
    for d in &f.entries {
        let Kind::Transaction {
            payee, postings, ..
        } = &d.kind
        else {
            continue;
        };
        if SUMS.contains(&&*d.meta.file)
            || f.range.is_some_and(|r| d.date < r.begin || d.date >= r.end)
        {
            continue;
        }
        *activity.days.entry(d.date).or_default() += 1;
        if let Some(p) = payee.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
            names.insert(p);
        }
        // Count a split transaction once per distinct account.
        let mut seen = BTreeSet::new();
        for p in postings {
            let root = p.account.split(':').next().unwrap_or_default();
            if (root != assets && root != liabilities) || !seen.insert(&p.account) {
                continue;
            }
            let usage = activity
                .accounts
                .entry(p.account.to_string())
                .or_insert_with(|| Usage {
                    title: title(f.ledger, &p.account),
                    ..Usage::default()
                });
            usage.count += 1;
            usage.last = Some(d.date);
            *usage
                .months
                .entry(format!("{:04}-{:02}", d.date.year, d.date.month))
                .or_default() += 1;
        }
    }
    activity.payees = names.len();
    activity
}

/// An account one has or owes, when it was last written of, and what it holds by currency.
pub struct Held {
    pub account: String,
    pub last: Date,
    pub standing: Option<Standing>,
    pub units: Vec<(String, Decimal)>,
}

pub struct Statistics {
    pub activity: Activity,
    pub accounts: Vec<Held>,
    /// Whether any account is watched for when it was last checked.
    pub watched: bool,
    /// `balance` directives to copy.
    pub to_check: String,
    /// How many there are of each kind of entry, the most first.
    pub types: Vec<(&'static str, usize)>,
}

pub fn statistics(f: &Filtered, today: Date) -> Statistics {
    let [assets, liabilities, ..] = f.ledger.options.root_names();
    let tree = f.tree();
    let states = account_states(f.ledger, today);
    let mut types: Vec<_> = counts(f).into_iter().filter(|(_, n)| *n > 0).collect();
    types.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    Statistics {
        activity: activity(f),
        watched: states.iter().any(|s| s.standing.is_some()),
        to_check: (states.iter())
            .filter_map(|s| s.to_check.as_deref())
            .collect(),
        accounts: (states.into_iter())
            .filter(|s| s.account.starts_with(assets) || s.account.starts_with(liabilities))
            .filter_map(|s| {
                let units = tree.units(&s.account);
                Some(Held {
                    last: s.last?,
                    units: units.iter().map(|(c, n)| (c.to_owned(), *n)).collect(),
                    standing: s.standing,
                    account: s.account,
                })
            })
            .collect(),
        types,
    }
}
