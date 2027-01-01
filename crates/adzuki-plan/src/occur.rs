//! The occurrences of the rules, and the transactions that already record them.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use adzuki_core::Date;
use adzuki_core::data::{Directive, Kind, MetaValue, Posting};
use adzuki_edit::intent::{NewPosting, NewTxn, quoted};

use crate::rules::{Plans, Rule, Step};
use crate::subs;

/// The metadata of a transaction written from a plan: which rule, and which of its days.
pub const NAME: &str = "recurring";
pub const DAY: &str = "recurring-date";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// The transaction (its place among the entries) says so.
    Recorded(usize),
    /// The transaction looks like it.
    Matched(usize),
    Due,
    Coming,
}

#[derive(Clone, Debug)]
pub struct Occurrence<'a> {
    pub rule: &'a Rule,
    pub date: Date,
    pub state: State,
}

impl Occurrence<'_> {
    /// Not in the ledger yet.
    pub fn open(&self) -> bool {
        matches!(self.state, State::Due | State::Coming)
    }
}

/// How far from its day a transaction can be and still be taken for it.
fn window(r: &Rule) -> i64 {
    match r.every.step {
        Step::Day if r.every.n < 7 => 0,
        Step::Day | Step::Week => 3,
        _ => 7,
    }
}

/// The line that says `o` doesn't happen.
pub fn skip(o: &Occurrence) -> String {
    let name = quoted(&o.rule.name);
    match &o.rule.sub {
        Some(_) => format!("{} custom \"{}\" {name} \"skip\"\n", o.date, subs::META),
        None => format!("{} custom \"recurring-skip\" {name}\n", o.date),
    }
}

fn has(postings: &[Posting], r: &Rule) -> bool {
    let mut used = vec![false; postings.len()];
    r.legs.iter().all(|l| {
        let hit = postings.iter().enumerate().position(|(i, p)| {
            !used[i]
                && p.account == l.account
                && p.units.as_ref().is_some_and(|u| {
                    u.currency.as_option() == Some(&l.currency)
                        && (r.varies || u.number.as_option() == Some(&l.number))
                })
        });
        hit.map(|i| used[i] = true).is_some()
    })
}

/// Whether the transaction `d` would do for one of `r`'s, but for its day.
pub(crate) fn looks_like(d: &Directive, r: &Rule) -> bool {
    let Kind::Transaction {
        payee,
        narration,
        postings,
        ..
    } = &d.kind
    else {
        return false;
    };
    let named = !r.varies
        || match &r.payee {
            Some(p) => payee.as_ref() == Some(p),
            None => *narration == r.name,
        };
    named && has(postings, r)
}

fn mark(d: &Directive) -> Option<(&str, Date)> {
    match (d.meta.get(NAME), d.meta.get(DAY)) {
        (Some(MetaValue::Str(n)), Some(MetaValue::Date(day))) => Some((n, *day)),
        _ => None,
    }
}

/// Every occurrence through `through`, by day, then name. `entries` in the ledger's order.
pub fn occurrences<'a>(
    plans: &'a Plans,
    entries: &[Arc<Directive>],
    today: Date,
    through: Date,
) -> Vec<Occurrence<'a>> {
    let mut marked: HashMap<(&str, Date), usize> = HashMap::new();
    let mut taken: HashSet<usize> = HashSet::new();
    let mut txns: Vec<(Date, usize)> = Vec::new();
    for (i, d) in entries.iter().enumerate() {
        if !matches!(d.kind, Kind::Transaction { .. }) {
            continue;
        }
        txns.push((d.date, i));
        if let Some(m) = mark(d) {
            marked.entry(m).or_insert(i);
            taken.insert(i);
        }
    }
    for s in plans.rules.iter().filter_map(|r| r.sub.as_ref()) {
        taken.extend(&s.charges);
    }
    let mut out: Vec<Occurrence> = Vec::new();
    let (subs, rules): (Vec<_>, Vec<_>) = plans.rules.iter().partition(|r| r.sub.is_some());
    for rule in rules {
        out.extend(rule.dates(through).map(|date| Occurrence {
            rule,
            date,
            state: match marked.get(&(rule.name.as_str(), date)) {
                Some(i) => State::Recorded(*i),
                None if date <= today => State::Due,
                None => State::Coming,
            },
        }));
    }
    out.sort_by(|a, b| (a.date, &a.rule.name).cmp(&(b.date, &b.rule.name)));

    // the nearest pairs first, each transaction and each occurrence once
    let mut pairs: Vec<(i64, usize, usize)> = Vec::new();
    for (o, x) in out.iter().enumerate().filter(|(_, x)| x.open()) {
        let (day, w) = (x.date.ordinal(), window(x.rule));
        let from = txns.partition_point(|(d, _)| d.ordinal() < day - w);
        for &(d, i) in txns[from..]
            .iter()
            .take_while(|(d, _)| d.ordinal() <= day + w)
        {
            if !taken.contains(&i) && looks_like(&entries[i], x.rule) {
                pairs.push(((d.ordinal() - day).abs(), o, i));
            }
        }
    }
    pairs.sort_unstable();
    for (_, o, i) in pairs {
        if out[o].open() && taken.insert(i) {
            out[o].state = State::Matched(i);
        }
    }
    for rule in subs {
        subscribed(rule, entries, today, through, &mut taken, &mut out);
    }
    out.sort_by(|a, b| (a.date, &a.rule.name).cmp(&(b.date, &b.rule.name)));
    out
}

/// The occurrences of a subscription: its charges, the last day to come up if nothing seems to have paid it, and those
/// to come. Its days are counted on from its last charge, so an older one missing was not a charge of this plan.
fn subscribed<'a>(
    rule: &'a Rule,
    entries: &[Arc<Directive>],
    today: Date,
    through: Date,
    taken: &mut HashSet<usize>,
    out: &mut Vec<Occurrence<'a>>,
) {
    let Some(sub) = &rule.sub else { return };
    let one = |date, state| Occurrence { rule, date, state };
    let charged = sub.charges.iter().map(|&i| (entries[i].date, i));
    let charged = charged.filter(|(d, _)| *d <= through);
    out.extend(charged.map(|(d, i)| one(d, State::Recorded(i))));
    let all: Vec<Date> = rule.dates(through).collect();
    let past = all.partition_point(|d| *d <= today);
    out.extend(all[past..].iter().map(|d| one(*d, State::Coming)));
    // each day of its count up to today, whether or not it is to be charged: a missed one is due, however many
    // there are, the twelve latest at most
    let days: Vec<Date> = (0..)
        .map_while(|i| rule.every.nth(rule.first, i))
        .take_while(|d| *d <= today)
        .collect();
    let owed = &all[..past];
    let first = days.len().saturating_sub(MISSED);
    for (i, &day) in days.iter().enumerate().skip(first) {
        if !owed.contains(&day) {
            continue;
        }
        let hit = paid_near(rule, entries, taken, i, day);
        if let Some(i) = hit {
            taken.insert(i);
        }
        out.push(one(day, hit.map_or(State::Due, State::Matched)));
    }
}

/// How many missed days of a subscription are offered at most.
const MISSED: usize = 12;

/// The entry that seems to pay a subscription's `i`th day: near the day, in no other period, and within a fifth
/// of its amount.
fn paid_near(
    rule: &Rule,
    entries: &[Arc<Directive>],
    taken: &HashSet<usize>,
    i: usize,
    last: Date,
) -> Option<usize> {
    let near = |i: u32| rule.every.nth(rule.first, i).map(Date::ordinal);
    let i = u32::try_from(i).unwrap_or(u32::MAX);
    let before = i.checked_sub(1).and_then(near).map_or(i64::MIN, |d| d + 1);
    let from = before.max(last.ordinal() - 5);
    let to = near(i + 1).unwrap_or(i64::MAX);
    let about = |i: usize, d: &Directive| {
        let Kind::Transaction { postings, .. } = &d.kind else {
            return false;
        };
        let Some(leg) = rule.legs.first() else {
            return false;
        };
        // within a fifth
        let near = |n: adzuki_core::Decimal| {
            let off = (n - leg.number).abs();
            let five = adzuki_core::Decimal::new(false, 5, 0);
            let cent = adzuki_core::Decimal::new(false, 1, -2);
            off <= cent || off * five <= leg.number.abs()
        };
        (from..to).contains(&d.date.ordinal())
            && !taken.contains(&i)
            && !subs::is_charge(d, None)
            && postings.iter().any(|p| {
                p.account == leg.account
                    && p.units.as_ref().is_some_and(|u| {
                        u.currency.as_option() == Some(&leg.currency)
                            && u.number.as_option().is_some_and(|n| near(*n))
                    })
            })
    };
    (entries.iter().enumerate())
        .filter(|(i, d)| about(*i, d))
        .min_by_key(|(_, d)| (d.date.ordinal() - last.ordinal()).abs())
        .map(|(i, _)| i)
}

/// The transaction that records `o`, dated its day.
pub fn new_txn(o: &Occurrence) -> NewTxn {
    let r = o.rule;
    let mut postings: Vec<NewPosting> = Vec::new();
    for l in &r.legs {
        // the elided posting once, however many currencies it takes
        if l.elided && postings.iter().any(|p| p.units.is_none()) {
            continue;
        }
        postings.push(NewPosting {
            account: l.account.clone(),
            units: (!l.elided).then(|| (l.number, l.currency.clone())),
            ..Default::default()
        });
    }
    NewTxn {
        flag: if r.varies { '!' } else { '*' },
        payee: r.payee.clone(),
        links: r.sub.iter().map(|s| s.link.clone()).collect(),
        meta: if r.sub.is_some() {
            Vec::new()
        } else {
            vec![
                (NAME.to_owned(), quoted(&r.name)),
                (DAY.to_owned(), o.date.to_string()),
            ]
        },
        postings,
        ..NewTxn::new(o.date, r.name.clone())
    }
}
