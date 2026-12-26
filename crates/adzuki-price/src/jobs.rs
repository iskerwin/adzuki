//! Which prices to fetch, as `bean-price --update` decides: for each commodity declared with `price` metadata, the
//! days from the day after its latest price up to a last date (exclusive), while the commodity is held at cost in
//! that quote currency (or always, with `inactive`), daily, on weekdays or on Fridays.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use std::borrow::Borrow;

use adzuki_core::Date;
use adzuki_core::data::{Directive, Kind, MetaValue, PostingCost};
use adzuki_core::inventory::Inventory;

use crate::spec::{self, Source};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rate {
    Daily,
    Weekday,
    Weekly,
}

#[derive(Clone, Debug)]
pub struct Options {
    /// The exclusive end: today, or `--date`.
    pub last: Date,
    pub inactive: bool,
    pub rate: Rate,
    /// Unheld stretches shorter than this many days are joined (`--update-compress`).
    pub compress: i64,
    /// Also commodities without `price` metadata, from Yahoo by their own name (`--undeclared`).
    pub undeclared: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Job {
    pub base: String,
    pub quote: String,
    /// `None`: the latest price.
    pub date: Option<Date>,
    pub sources: Vec<Source>,
}

/// The source of a commodity without `price` metadata: Yahoo, by the commodity's name.
fn default_sources(base: &str) -> Vec<Source> {
    vec![Source {
        module: "yahoo".into(),
        symbol: base.into(),
        invert: false,
    }]
}

/// `(currency, cost currency)`, the cost currency `None` for units held without cost.
type Pair = (String, Option<String>);
/// `(first day, day after the last)`; the end `None` while still held.
type Interval = (Date, Option<Date>);

/// The jobs, sorted, and warnings for `price` metadata bean-price would ignore.
pub fn jobs(entries: &[impl Borrow<Directive>], o: &Options) -> (Vec<Job>, Vec<String>) {
    let (declared, warnings) = declared(entries, Some(o.last));
    let sources: HashMap<(String, String), Vec<Source>> = declared
        .iter()
        .map(|(b, q, s)| ((b.clone(), q.clone()), s.clone()))
        .collect();
    let mut lives = lifetimes(entries);
    if o.inactive {
        let commodities: HashMap<&str, Date> = entries
            .iter()
            .map(Borrow::borrow)
            .filter_map(|d: &Directive| match &d.kind {
                Kind::Commodity { currency } => Some((currency.as_str(), d.date)),
                _ => None,
            })
            .collect();
        let currencies: Vec<(String, String)> = if o.undeclared {
            undeclared(entries, Some(o.last)).into_iter().collect()
        } else {
            declared
                .iter()
                .map(|(b, q, _)| (b.clone(), q.clone()))
                .collect()
        };
        for (base, quote) in currencies {
            let key = (base.clone(), Some(quote));
            let start = match lives.get(&key).and_then(|l| l.first()) {
                Some(&(first, _)) => first,
                // never held: from its `commodity` directive (bean-price fails without one)
                None => match commodities.get(base.as_str()) {
                    Some(&d) => d,
                    None => continue,
                },
            };
            lives.insert(key, vec![(start, None)]);
        }
    } else {
        for intervals in lives.values_mut() {
            *intervals = compress(intervals, o.compress);
        }
    }
    let latest = latest_prices(entries);
    let mut required = Vec::new();
    for (pair, intervals) in &lives {
        let (base, Some(quote)) = pair else { continue };
        let sources = match sources.get(&(base.clone(), quote.clone())) {
            Some(s) => s.clone(),
            None if o.undeclared => default_sources(base),
            None => continue,
        };
        let trimmed = match latest
            .get(&(base.clone(), quote.clone()))
            .filter(|_| base != quote)
        {
            None => trim(intervals, None, o.last),
            Some(day) => {
                let first = day.add_days(1).unwrap_or(*day);
                if first < o.last {
                    trim(intervals, Some(first), o.last)
                } else {
                    Vec::new()
                }
            }
        };
        let days = match o.rate {
            Rate::Daily => daily(&trimmed, o.last, false),
            Rate::Weekday => daily(&trimmed, o.last, true),
            Rate::Weekly => weekly(&trimmed, o.last),
        };
        required.extend(days.into_iter().map(|date| Job {
            base: base.clone(),
            quote: quote.clone(),
            date: Some(date),
            sources: sources.clone(),
        }));
    }
    required.sort();
    (required, warnings)
}

/// A declared pair: base, quote, and its sources.
pub type Declared = (String, String, Vec<Source>);

/// `(base, quote, sources)` for each `commodity` before `last` with `price` metadata, in the ledger's order.
pub fn declared(
    entries: &[impl Borrow<Directive>],
    last: Option<Date>,
) -> (Vec<Declared>, Vec<String>) {
    let mut out = Vec::new();
    let mut warnings = Vec::new();
    for d in entries.iter().map(Borrow::borrow) {
        let Kind::Commodity { currency } = &d.kind else {
            continue;
        };
        if last.is_some_and(|last| d.date >= last) {
            break;
        }
        let Some(MetaValue::Str(spec)) = d.meta.get("price") else {
            continue;
        };
        if spec.is_empty() {
            continue;
        }
        match spec::parse(spec) {
            Ok(map) => out.extend(map.into_iter().map(|(q, s)| (currency.clone(), q, s))),
            Err(e) => warnings.push(format!(
                "Ignoring currency with invalid 'price' source: {currency} ({e})"
            )),
        }
    }
    (out, warnings)
}

/// When each `(currency, cost currency)` is held in some account: Beancount's `get_commodity_lifetimes`.
fn lifetimes(entries: &[impl Borrow<Directive>]) -> BTreeMap<Pair, Vec<Interval>> {
    let mut lives: BTreeMap<Pair, Vec<Interval>> = BTreeMap::new();
    let mut held: std::collections::BTreeSet<Pair> = Default::default();
    let mut balances: HashMap<&str, Inventory> = HashMap::new();
    for d in entries.iter().map(Borrow::borrow) {
        let Kind::Transaction { postings, .. } = &d.kind else {
            continue;
        };
        let mut changed = false;
        for p in postings {
            let Some(units) = &p.units else { continue };
            let (Some(n), Some(c)) = (units.number.as_option(), units.currency.as_option()) else {
                continue;
            };
            let cost = match &p.cost {
                Some(PostingCost::Cost(c)) => Some(c),
                _ => None,
            };
            let inv = balances.entry(&p.account).or_default();
            let before = pairs(inv);
            inv.add(*n, c, cost);
            changed |= pairs(inv) != before;
        }
        if !changed {
            continue;
        }
        let now: std::collections::BTreeSet<Pair> = balances.values().flat_map(pairs).collect();
        for p in now.difference(&held) {
            lives.entry(p.clone()).or_default().push((d.date, None));
        }
        for p in held.difference(&now) {
            let last = lives
                .get_mut(p)
                .and_then(|l| l.last_mut())
                .expect("held, so begun");
            last.1 = d.date.add_days(1);
        }
        held = now;
    }
    lives
}

fn pairs(inv: &Inventory) -> std::collections::BTreeSet<Pair> {
    inv.iter()
        .map(|p| {
            (
                p.currency.clone(),
                p.cost.as_ref().map(|c| c.currency.clone()),
            )
        })
        .collect()
}

/// Joins intervals whose gap is shorter than `days`.
fn compress(intervals: &[Interval], days: i64) -> Vec<Interval> {
    let mut out = Vec::new();
    let mut it = intervals.iter().copied();
    let Some((mut begin, mut end)) = it.next() else {
        return out;
    };
    for (b, e) in it {
        // an open end (`None`) is never followed by another interval
        let gap = end.map_or(i64::MAX, |end| b.ordinal() - end.ordinal());
        if gap < days {
            end = e;
            continue;
        }
        out.push((begin, end));
        (begin, end) = (b, e);
    }
    out.push((begin, end));
    out
}

fn trim(intervals: &[Interval], start: Option<Date>, end: Date) -> Vec<Interval> {
    intervals
        .iter()
        .filter_map(|&(mut b, e)| {
            if let Some(s) = start
                && s > b
            {
                b = s;
            }
            let e = match e {
                Some(e) if e <= end => e,
                _ => end,
            };
            (b <= e).then_some((b, Some(e)))
        })
        .collect()
}

fn daily(intervals: &[Interval], last: Date, weekdays: bool) -> Vec<Date> {
    let mut out = Vec::new();
    for &(begin, end) in intervals {
        let mut day = begin;
        if weekdays {
            // a weekend start goes back to its Friday
            let back = 4 - begin.weekday();
            if back < 0 {
                day = day.add_days(back).unwrap_or(day);
            }
        }
        let end = end.unwrap_or(last);
        while day < end {
            out.push(day);
            let step = if weekdays && day.weekday() == 4 { 3 } else { 1 };
            match day.add_days(step) {
                Some(d) => day = d,
                None => break,
            }
        }
    }
    out
}

fn weekly(intervals: &[Interval], last: Date) -> Vec<Date> {
    let mut out = Vec::new();
    for &(begin, end) in intervals {
        // the Friday on or before the start
        let mut diff = 4 - begin.weekday();
        if diff >= 1 {
            diff -= 7;
        }
        let mut day = begin.add_days(diff).unwrap_or(begin);
        let end = end.unwrap_or(last);
        while day < end {
            out.push(day);
            match day.add_days(7) {
                Some(d) => day = d,
                None => break,
            }
        }
    }
    out
}

/// The latest day with a price for each `(base, quote)`, either way round, as Beancount's price map has it: of a
/// pair priced both ways, the side with fewer prices is turned around (its zero rates dropped) and appended to the
/// other; each day keeps its last rate; then every pair gets its inverse from the nonzero rates.
fn latest_prices(entries: &[impl Borrow<Directive>]) -> HashMap<(String, String), Date> {
    // each rate's day and whether it is zero, in the ledger's order
    let mut map: HashMap<(String, String), Vec<(Date, bool)>> = HashMap::new();
    for d in entries.iter().map(Borrow::borrow) {
        if let Kind::Price { currency, amount } = &d.kind
            && let (Some(n), Some(q)) = (amount.number.as_option(), amount.currency.as_option())
        {
            map.entry((currency.clone(), q.clone()))
                .or_default()
                .push((d.date, n.is_zero()));
        }
    }
    let both: Vec<(String, String)> = map
        .keys()
        .filter(|(b, q)| map.contains_key(&(q.clone(), b.clone())))
        .cloned()
        .collect();
    for (b, q) in both {
        let (Some(bq), Some(qb)) = (
            map.get(&(b.clone(), q.clone())),
            map.get(&(q.clone(), b.clone())),
        ) else {
            continue; // the other side already merged
        };
        let remove = if bq.len() < qb.len() {
            (b.clone(), q.clone())
        } else {
            (q.clone(), b.clone())
        };
        let moved = map.remove(&remove).unwrap_or_default();
        let into = map.entry((remove.1, remove.0)).or_default();
        into.extend(moved.into_iter().filter(|(_, zero)| !zero));
    }
    let mut out = HashMap::new();
    for ((b, q), rates) in &map {
        // the last rate of each day
        let days: BTreeMap<Date, bool> = rates.iter().copied().collect();
        if let Some((&d, _)) = days.last_key_value() {
            out.insert((b.clone(), q.clone()), d);
        }
        if let Some((&d, _)) = days.iter().rev().find(|(_, zero)| !**zero) {
            out.insert((q.clone(), b.clone()), d);
        }
    }
    out
}

/// The jobs for one day (`None`: the latest price), as bean-price without `--update`: the declared pairs (with
/// `undeclared`, every pair held at cost, converted or priced before it), only those held on that day unless
/// `inactive`.
pub fn jobs_at(
    entries: &[impl Borrow<Directive>],
    date: Option<Date>,
    inactive: bool,
    undeclared: bool,
) -> (Vec<Job>, Vec<String>) {
    let (declared, warnings) = declared(entries, date);
    let sources: HashMap<(String, String), Vec<Source>> = declared
        .iter()
        .map(|(b, q, s)| ((b.clone(), q.clone()), s.clone()))
        .collect();
    let mut currencies: BTreeSet<(String, String)> = if undeclared {
        self::undeclared(entries, date)
    } else {
        sources.keys().cloned().collect()
    };
    if !inactive {
        let held = balance_currencies(entries, date);
        currencies.retain(|c| held.contains(c));
    }
    let mut jobs: Vec<Job> = currencies
        .into_iter()
        .map(|(base, quote)| Job {
            sources: sources
                .get(&(base.clone(), quote.clone()))
                .cloned()
                .unwrap_or_else(|| default_sources(&base)),
            base,
            quote,
            date,
        })
        .collect();
    jobs.sort();
    (jobs, warnings)
}

/// The transactions before `date`, in order.
fn transactions_before(
    entries: &[impl Borrow<Directive>],
    date: Option<Date>,
) -> impl Iterator<Item = (&Directive, &Vec<adzuki_core::data::Posting>)> {
    entries
        .iter()
        .map(Borrow::borrow)
        .filter_map(|d: &Directive| match &d.kind {
            Kind::Transaction { postings, .. } => Some((d, postings)),
            _ => None,
        })
        .take_while(move |(d, _)| date.is_none_or(|date| d.date < date))
}

/// What `--undeclared` asks for: pairs held at cost anywhere in the ledger (bean-price doesn't stop at the date
/// for these), and pairs converted at a price or priced before `date`.
fn undeclared(
    entries: &[impl Borrow<Directive>],
    date: Option<Date>,
) -> BTreeSet<(String, String)> {
    let mut out = BTreeSet::new();
    for (_, postings) in transactions_before(entries, None) {
        for p in postings {
            let Some(c) = p.units.as_ref().and_then(|u| u.currency.as_option()) else {
                continue;
            };
            if let Some(PostingCost::Cost(cost)) = &p.cost {
                out.insert((c.clone(), cost.currency.clone()));
            }
        }
    }
    out.extend(converted_or_priced(entries, date));
    out
}

/// Pairs a posting without cost converted at a price, and pairs a `price` directive priced, before `date`.
fn converted_or_priced(
    entries: &[impl Borrow<Directive>],
    date: Option<Date>,
) -> BTreeSet<(String, String)> {
    let mut out = BTreeSet::new();
    for (_, postings) in transactions_before(entries, date) {
        for p in postings {
            if p.cost.is_some() {
                continue;
            }
            let units = p.units.as_ref().and_then(|u| u.currency.as_option());
            let price = p.price.as_ref().and_then(|a| a.currency.as_option());
            if let (Some(u), Some(q)) = (units, price) {
                out.insert((u.clone(), q.clone()));
            }
        }
    }
    let prices = entries
        .iter()
        .map(Borrow::borrow)
        .filter_map(|d: &Directive| match &d.kind {
            Kind::Price { currency, amount } => Some((d.date, currency, amount)),
            _ => None,
        })
        .take_while(|(d, _, _)| date.is_none_or(|date| *d < date));
    for (_, c, a) in prices {
        if let Some(q) = a.currency.as_option() {
            out.insert((c.clone(), q.clone()));
        }
    }
    out
}

/// Beancount's `find_balance_currencies`: the pairs held at cost on `date` (before it), and for units held without
/// cost, the pairs they were converted or priced in.
fn balance_currencies(
    entries: &[impl Borrow<Directive>],
    date: Option<Date>,
) -> BTreeSet<(String, String)> {
    let mut balances: HashMap<&str, Inventory> = HashMap::new();
    let last = entries
        .iter()
        .map(Borrow::borrow)
        .take_while(|d: &&Directive| date.is_none_or(|date| d.date < date));
    for d in last {
        let Kind::Transaction { postings, .. } = &d.kind else {
            continue;
        };
        for p in postings {
            let Some(units) = &p.units else { continue };
            let (Some(n), Some(c)) = (units.number.as_option(), units.currency.as_option()) else {
                continue;
            };
            let cost = match &p.cost {
                Some(PostingCost::Cost(c)) => Some(c),
                _ => None,
            };
            balances.entry(&p.account).or_default().add(*n, c, cost);
        }
    }
    let mut out = BTreeSet::new();
    let mut on_books = BTreeSet::new();
    for inv in balances.values() {
        for pos in inv.iter() {
            match &pos.cost {
                Some(c) => {
                    out.insert((pos.currency.clone(), c.currency.clone()));
                }
                None => {
                    on_books.insert(pos.currency.clone());
                }
            }
        }
    }
    for (base, quote) in converted_or_priced(entries, date) {
        if on_books.contains(&base) {
            out.insert((base, quote));
        }
    }
    out
}
