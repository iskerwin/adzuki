//! Recurring transactions nobody has planned yet, found in what the ledger already has.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use adzuki_core::data::{Directive, Kind};
use adzuki_core::{Date, Decimal};
use adzuki_edit::intent::quoted;

use crate::occur::{DAY, Occurrence, State, looks_like};
use crate::rules::{Every, Plans, Step};

/// How many of the last ones are looked at.
const LAST: usize = 6;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    pub name: String,
    pub payee: Option<String>,
    pub every: Every,
    /// The next one.
    pub first: Date,
    pub varies: bool,
    /// The last transaction's.
    pub legs: Vec<(String, Decimal, String)>,
    pub seen: usize,
    pub last: Date,
    /// Where they are among the entries, the first of them first.
    pub at: Vec<usize>,
}

impl Suggestion {
    /// The directive to write.
    pub fn directive(&self) -> String {
        let mut s = format!(
            "{} custom \"recurring\" {} \"{}\"",
            self.first,
            quoted(&self.name),
            self.every.step.word()
        );
        // two postings: the second takes the rest
        let elide = self.legs.len() == 2 && self.legs[0].2 == self.legs[1].2;
        for (i, (account, n, c)) in self.legs.iter().enumerate() {
            s.push_str(&format!(" {account}"));
            if !(elide && i == 1) {
                s.push_str(&format!(" {n} {c}"));
            }
        }
        s.push('\n');
        if let Some(p) = &self.payee {
            s.push_str(&format!("  payee: {}\n", quoted(p)));
        }
        if self.every.n > 1 {
            s.push_str(&format!("  every: {}\n", self.every.n));
        }
        if self.varies {
            s.push_str("  varies: TRUE\n");
        }
        s
    }
}

/// The interval whose length every gap is near, and how far off one may be.
fn interval(gaps: &[i64]) -> Option<(Every, i64, i64)> {
    let e = |n, step| Every { n, step };
    [
        (e(1, Step::Week), 7, 1),
        (e(2, Step::Week), 14, 2),
        (e(1, Step::Month), 30, 5),
        (e(2, Step::Month), 61, 6),
        (e(1, Step::Quarter), 91, 8),
        (e(2, Step::Quarter), 182, 10),
        (e(1, Step::Year), 365, 14),
    ]
    .into_iter()
    .find(|(_, days, off)| gaps.iter().all(|g| (g - days).abs() <= *off))
}

/// The occurrence after `last`: on the day of the month most of `days` were on, the later of two as common.
fn after(every: Every, last: Date, days: &[Date]) -> Option<Date> {
    if matches!(every.step, Step::Day | Step::Week) {
        return every.nth(last, 1);
    }
    let day = (1..=31u8).max_by_key(|n| days.iter().filter(|d| d.day == *n).count())?;
    // counted from the first, whose month has every day
    let next = every.nth(Date { day: 1, ..last }, 1)?;
    (0..4).find_map(|back| Date::new(next.year.into(), next.month.into(), i64::from(day) - back))
}

struct Seen<'a> {
    at: usize,
    date: Date,
    name: &'a str,
    legs: Vec<(&'a str, Decimal, &'a str)>,
}

/// What looks recurring, still goes on, and no plan covers; by name. `found` are the plans' occurrences.
pub fn suggest(
    plans: &Plans,
    entries: &[Arc<Directive>],
    found: &[Occurrence],
    today: Date,
) -> Vec<Suggestion> {
    let planned: HashSet<usize> = (found.iter())
        .filter_map(|o| match o.state {
            State::Recorded(i) | State::Matched(i) => Some(i),
            _ => None,
        })
        .collect();
    // a link a deleted subscription left doesn't count
    let owned: HashSet<usize> = (plans.rules.iter())
        .filter_map(|r| r.sub.as_ref())
        .flat_map(|s| s.charges.iter().copied())
        .collect();
    type Key<'a> = (Option<&'a str>, &'a str, Vec<(&'a str, &'a str, bool)>);
    let mut groups: HashMap<Key, (bool, Vec<Seen>)> = HashMap::new();
    for (i, d) in entries.iter().enumerate() {
        let Kind::Transaction {
            flag,
            payee,
            narration,
            postings,
            ..
        } = &d.kind
        else {
            continue;
        };
        if !matches!(flag, '*' | '!') || d.date > today || !(2..=6).contains(&postings.len()) {
            continue;
        }
        let payee = payee.as_deref().filter(|p| !p.is_empty());
        let name = narration.as_str();
        if payee.is_none() && name.is_empty() {
            continue;
        }
        let legs: Option<Vec<_>> = (postings.iter())
            .map(|p| {
                let u = p.units.as_ref()?;
                let (n, c) = (u.number.as_option()?, u.currency.as_option()?);
                (p.cost.is_none() && p.price.is_none()).then_some((
                    p.account.as_str(),
                    *n,
                    c.as_str(),
                ))
            })
            .collect();
        let Some(legs) = legs else { continue };
        let mut shape: Vec<_> = (legs.iter())
            .map(|(a, n, c)| (*a, *c, n.is_sign_negative()))
            .collect();
        shape.sort_unstable();
        let key = (payee, if payee.is_some() { "" } else { name }, shape);
        let g = groups.entry(key).or_default();
        g.0 |= planned.contains(&i) || d.meta.get(DAY).is_some() || owned.contains(&i);
        g.1.push(Seen {
            at: i,
            date: d.date,
            name: if name.is_empty() {
                payee.unwrap_or("")
            } else {
                name
            },
            legs,
        });
    }
    let mut out: Vec<Suggestion> = Vec::new();
    for ((payee, ..), (covered, seen)) in &groups {
        let tail = &seen[seen.len().saturating_sub(LAST)..];
        if *covered || tail.len() < 3 {
            continue;
        }
        let days: Vec<Date> = tail.iter().map(|s| s.date).collect();
        let gaps: Vec<i64> = (days.windows(2))
            .map(|w| w[1].ordinal() - w[0].ordinal())
            .collect();
        let Some((every, length, off)) = interval(&gaps) else {
            continue;
        };
        let last = &tail[tail.len() - 1];
        // a plan that starts after the last one covers none of them yet
        if (plans.rules.iter()).any(|r| looks_like(&entries[last.at], r)) {
            continue;
        }
        let Some(first) = after(every, last.date, &days) else {
            continue;
        };
        if first.ordinal() + off < today.ordinal() {
            continue;
        }
        // the amounts, posting by posting in each one's own order
        let size = |s: &Seen| s.legs[0].1.abs();
        let same = tail.iter().all(|s| {
            s.legs.len() == last.legs.len() && last.legs.iter().all(|l| s.legs.contains(l))
        });
        let least = tail.iter().map(size).min().unwrap_or(size(last));
        let most = tail.iter().map(size).max().unwrap_or(size(last));
        // within a half of the least: groceries every week are a habit, not a plan
        if !same && most + most > least + least + least {
            continue;
        }
        // how far back they go on like that: what was bought there before isn't of it
        let mut from = seen.len() - tail.len();
        while from > 0 {
            let (s, gap) = (
                &seen[from - 1],
                seen[from].date.ordinal() - seen[from - 1].date.ordinal(),
            );
            let (lo, hi) = (least.min(size(s)), most.max(size(s)));
            if (gap - length).abs() > off || hi + hi > lo + lo + lo {
                break;
            }
            from -= 1;
        }
        out.push(Suggestion {
            // what it is matched by when the amount varies and nobody is named
            name: last.name.to_owned(),
            payee: payee.map(str::to_owned),
            every,
            first,
            varies: !same,
            legs: (last.legs.iter())
                .map(|(a, n, c)| ((*a).to_owned(), *n, (*c).to_owned()))
                .collect(),
            seen: seen.len(),
            last: last.date,
            at: seen[from..].iter().map(|s| s.at).collect(),
        });
    }
    out.sort_by(|a, b| {
        (&a.name, &a.payee, a.first, &a.legs[0].0).cmp(&(&b.name, &b.payee, b.first, &b.legs[0].0))
    });
    // two of one name, or of a plan's, would replace each other: tell them apart by payee, then by number
    let mut names: HashSet<String> = plans.rules.iter().map(|r| r.name.clone()).collect();
    for s in &mut out {
        if names.contains(&s.name)
            && let Some(p) = &s.payee
        {
            s.name = format!("{p}: {}", s.name);
        }
        let base = s.name.clone();
        let mut n = 2;
        while !names.insert(s.name.clone()) {
            s.name = format!("{base} {n}");
            n += 1;
        }
    }
    out
}
