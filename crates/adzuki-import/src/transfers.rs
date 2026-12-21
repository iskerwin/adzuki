//! Transfers between imported accounts: one payment seen on two statements of the same run (the checking account's
//! card repayment and the card's "payment received") made one entry, so it isn't written twice.
//!
//! ```toml
//! [transfers]
//! days = 3        # how far apart the two sides' dates may be
//! ```
//!
//! Off unless the configuration has a `[transfers]` table. Two entries are the two sides of a transfer when they
//! come from different statements, post to different accounts, each has one posting (no rule or category has given
//! it its other account yet), neither is a duplicate of a ledger entry, their amounts are the same number with
//! opposite signs in one currency, and their dates are at most `days` apart. The side dated first (on a tie, the
//! statement read first) keeps its entry and gains the other's account as its second posting; the other side is
//! marked as a duplicate of it, so it is printed commented out and never written. When a side could pair with several
//! entries, the nearest in date is taken, then the one read first; each entry pairs once at most.
//!
//! A side whose transfer the ledger already has is marked as a duplicate of the ledger's entry: one dated at most
//! `days` from it with a posting to its account of exactly its amount (a posting Beancount filled in included) and
//! a posting to another account the run's statements post to. (The
//! duplicate test before this, beangulp's, leaves out filled-in postings, so it misses the far side of a transfer
//! written with its other amount left out, which is how `--write` writes one.)

use std::sync::Arc;

use adzuki_core::data::{Directive, Kind, Posting};
use serde::Deserialize;

use crate::Extracted;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Transfers {
    #[serde(default = "three")]
    pub days: u32,
}

fn three() -> u32 {
    3
}

/// The one posting of a single-posting transaction.
fn single(d: &Directive) -> Option<&Posting> {
    match &d.kind {
        Kind::Transaction { postings, .. } if postings.len() == 1 => postings.first(),
        _ => None,
    }
}

/// Whether `a` and `b` are the two sides of one transfer (`a`'s statement and `b`'s differ).
fn sides(a: &Directive, b: &Directive, days: u32) -> bool {
    let (Some(pa), Some(pb)) = (single(a), single(b)) else {
        return false;
    };
    if pa.account == pb.account {
        return false;
    }
    let (Some(ua), Some(ub)) = (&pa.units, &pb.units) else {
        return false;
    };
    let (Some(na), Some(nb)) = (ua.number.as_option(), ub.number.as_option()) else {
        return false;
    };
    if ua.currency.as_option() != ub.currency.as_option() || na.is_zero() || !(*na + *nb).is_zero()
    {
        return false;
    }
    let far = a.date.max(b.date);
    a.date
        .min(b.date)
        .add_days(i64::from(days))
        .is_some_and(|d| far <= d)
}

/// The ledger's transfer, if any, that has `d`'s one posting, to the account and the amount, within `days`, and
/// another posting to one of `imported`.
fn in_ledger(
    d: &Directive,
    ledger: &[Arc<Directive>],
    days: u32,
    imported: &std::collections::BTreeSet<String>,
) -> Option<Arc<Directive>> {
    let p = single(d)?;
    let units = p.units.as_ref()?;
    let lo = d.date.add_days(-i64::from(days))?;
    let hi = d.date.add_days(i64::from(days))?;
    ledger
        .iter()
        .filter(|l| l.date >= lo && l.date <= hi)
        .find(|l| match &l.kind {
            Kind::Transaction { postings, .. } => {
                let same = postings.iter().any(|q| {
                    q.account == p.account
                        && q.units.as_ref().is_some_and(|u| {
                            u.currency.as_option() == units.currency.as_option()
                                && u.number
                                    .as_option()
                                    .zip(units.number.as_option())
                                    .is_some_and(|(a, b)| a == b)
                        })
                });
                same && postings
                    .iter()
                    .any(|q| q.account != p.account && imported.contains(&q.account))
            }
            _ => false,
        })
        .cloned()
}

/// Each transfer's two sides made one entry, in place, and sides the ledger has marked; returns how many were
/// joined.
pub fn join(t: &Transfers, extracted: &mut [Extracted], ledger: &[Arc<Directive>]) -> usize {
    let imported: std::collections::BTreeSet<String> = extracted
        .iter()
        .flat_map(|x| {
            x.entries
                .iter()
                .filter_map(|(d, _)| single(d).map(|p| p.account.clone()))
        })
        .collect();
    for x in extracted.iter_mut() {
        for (d, dup) in &mut x.entries {
            if dup.is_none() {
                *dup = in_ledger(d, ledger, t.days, &imported);
            }
        }
    }
    // every entry that may be a side: (statement, entry)
    let mut free: Vec<(usize, usize)> = Vec::new();
    for (s, x) in extracted.iter().enumerate() {
        for (e, (d, dup)) in x.entries.iter().enumerate() {
            if dup.is_none() && single(d).is_some() {
                free.push((s, e));
            }
        }
    }
    // in date order, then the order read
    free.sort_by_key(|&(s, e)| (extracted[s].entries[e].0.date, s, e));
    let mut taken = vec![false; free.len()];
    let mut joined = 0;
    for k in 0..free.len() {
        if taken[k] {
            continue;
        }
        let (sa, ea) = free[k];
        let a = &extracted[sa].entries[ea].0;
        let best = (k + 1..free.len())
            .filter(|&m| !taken[m] && free[m].0 != sa)
            .filter(|&m| sides(a, &extracted[free[m].0].entries[free[m].1].0, t.days))
            .min_by_key(|&m| {
                let b = &extracted[free[m].0].entries[free[m].1].0;
                ((b.date.ordinal() - a.date.ordinal()).unsigned_abs(), m)
            });
        let Some(m) = best else { continue };
        taken[k] = true;
        taken[m] = true;
        let (sb, eb) = free[m];
        let other = single(&extracted[sb].entries[eb].0)
            .expect("a single posting")
            .account
            .clone();
        let kept = &mut extracted[sa].entries[ea].0;
        if let Kind::Transaction { postings, .. } = &mut kept.kind {
            let span = postings[0].span;
            postings.push(Posting {
                account: other,
                units: None,
                cost: None,
                price: None,
                flag: None,
                meta: None,
                span,
            });
        }
        let kept = Arc::new(kept.clone());
        extracted[sb].entries[eb].1 = Some(kept);
        joined += 1;
    }
    joined
}
