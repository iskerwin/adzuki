//! Bringing to nothing what is open under a link: petty cash given back, pay that came late or is returned, and what
//! nobody will pay any more.

use std::sync::Arc;

use adzuki_core::data::{Directive, Kind};
use adzuki_core::{Date, Decimal};
use adzuki_edit::intent::{NewPosting, NewTxn};

use crate::{under, units};

#[derive(Clone, Debug)]
pub struct Settle {
    pub date: Date,
    pub payee: String,
    pub narration: String,
    pub link: Option<String>,
    /// Where it is open, and how much: more than nothing is owed by them.
    pub at: String,
    pub open: Decimal,
    pub currency: String,
    /// Where the money moves, or what takes the difference.
    pub to: String,
}

impl Settle {
    pub fn txn(&self) -> NewTxn {
        let post = |account: &str, n: Decimal| NewPosting {
            account: account.to_owned(),
            units: Some((n, self.currency.clone())),
            ..Default::default()
        };
        let payee = self.payee.trim();
        NewTxn {
            payee: (!payee.is_empty()).then(|| payee.to_owned()),
            links: self.link.iter().cloned().collect(),
            postings: vec![post(&self.at, -self.open), post(&self.to, self.open)],
            ..NewTxn::new(self.date, self.narration.clone())
        }
    }
}

/// Who paid a month's wages and into which account: from the pay under `link`, else the latest. `roots` are the
/// ledger's names of assets, liabilities, equity, income and expenses.
pub fn paid(
    entries: &[Arc<Directive>],
    link: Option<&str>,
    employer: &str,
    roots: [&str; 5],
) -> (String, String) {
    let salary = format!("{}:Salary", roots[3]);
    let receivable = format!("{}:Receivable", roots[0]);
    let mut latest = None;
    for d in entries.iter().rev() {
        let Kind::Transaction {
            payee,
            links,
            postings,
            ..
        } = &d.kind
        else {
            continue;
        };
        if !postings.iter().any(|p| under(&p.account, &salary)) {
            continue;
        }
        let this = link.is_some_and(|l| links.contains(l));
        if !this && (latest.is_some() || !links.iter().any(|l| l.starts_with("salary-"))) {
            continue;
        }
        let into = postings.iter().find(|p| {
            let own = under(&p.account, roots[0]) || under(&p.account, roots[1]);
            own && !under(&p.account, employer)
                && !under(&p.account, &receivable)
                && units(p).is_some_and(|(n, _)| !n.is_sign_negative() && !n.is_zero())
        });
        let found = (
            payee.clone().unwrap_or_default(),
            into.map_or(String::new(), |p| p.account.clone()),
        );
        if this {
            return found;
        }
        latest = Some(found);
    }
    latest.unwrap_or_default()
}

/// `2026-08` of `salary-…-202608`.
pub fn month_of(link: &str) -> Option<String> {
    let last = link.rsplit('-').next()?;
    (last.len() == 6 && last.bytes().all(|b| b.is_ascii_digit()))
        .then(|| format!("{}-{}", &last[..4], &last[4..]))
}
