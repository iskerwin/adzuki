//! The occurrences of the rules, and the transactions that already record them.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use adzuki_core::Date;
use adzuki_core::data::{Directive, Kind, MetaValue, Posting};
use adzuki_edit::intent::{NewPosting, NewTxn, quoted};

use crate::rules::{Plans, Rule, Step};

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
    let mut out: Vec<Occurrence> = Vec::new();
    for rule in &plans.rules {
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
    out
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
        meta: vec![
            (NAME.to_owned(), quoted(&r.name)),
            (DAY.to_owned(), o.date.to_string()),
        ],
        postings,
        ..NewTxn::new(o.date, r.name.clone())
    }
}
