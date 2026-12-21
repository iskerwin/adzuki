//! Reconciling a statement with the ledger (docs/import.md, M6c).
//!
//! A statement date is the last day the statement covers, that day included (an account's `statement_day`, as Ledger
//! X reads it). The ledger's side is the account's balance once that day has ended: every posting to the account or
//! an account under it dated that day or earlier, in units, which is what Beancount weighs a balance assertion
//! against. The assertion suggested is dated the day after, since Beancount checks one at the start of its date; it
//! carries the statement's own number, so it passes exactly when the two sides agree (to the assertion's tolerance).
//!
//! Given the statement's entries too, those it has and the ledger lacks, and those the ledger has for the account in
//! the statement's days and the statement lacks, are the unmatched entries; an entry and one on the other side match
//! when beangulp's duplicate test (two days either side, 5%) takes them as alike.

use std::sync::Arc;

use adzuki_core::data::{Amount, Directive, Kind};
use adzuki_core::{Date, Decimal};

/// Whether `account` is `of` or an account under it.
fn under(account: &str, of: &str) -> bool {
    account == of || account.strip_prefix(of).is_some_and(|r| r.starts_with(':'))
}

/// `account`'s balance in `currency` once `day` has ended, its subaccounts included.
pub fn ledger_balance(
    ledger: &[Arc<Directive>],
    account: &str,
    currency: &str,
    day: Date,
) -> Decimal {
    let mut sum = Decimal::new(false, 0, 0);
    for d in ledger {
        if d.date > day {
            continue;
        }
        let Kind::Transaction { postings, .. } = &d.kind else {
            continue;
        };
        for p in postings {
            if !under(&p.account, account) {
                continue;
            }
            let Some(u) = &p.units else { continue };
            if u.currency.as_option().map(String::as_str) != Some(currency) {
                continue;
            }
            if let Some(n) = u.number.as_option() {
                sum = sum + *n;
            }
        }
    }
    sum
}

/// One statement balance set against the ledger.
pub struct Reconciled {
    pub account: String,
    /// The statement's last day.
    pub day: Date,
    pub statement: Amount,
    pub ledger: Decimal,
    /// The assertion that records the statement's balance, as Beancount reads it.
    pub assertion: String,
}

impl Reconciled {
    pub fn agrees(&self) -> bool {
        self.statement
            .number
            .as_option()
            .is_some_and(|n| n.cmp_value(self.ledger).is_eq())
    }
}

/// The statement's balance of `account` on `day` (its last day) against the ledger's.
pub fn reconcile(
    ledger: &[Arc<Directive>],
    account: &str,
    day: Date,
    statement: Amount,
) -> Result<Reconciled, String> {
    let currency = statement
        .currency
        .as_option()
        .ok_or("a statement balance without a currency")?
        .clone();
    let after = day.next_day().ok_or("no day after the statement's last")?;
    let number = *statement
        .number
        .as_option()
        .ok_or("a statement balance without a number")?;
    let assertion = adzuki_edit::print::entry(
        &Directive {
            date: after,
            meta: adzuki_core::data::Meta::new(Arc::from(""), 0),
            kind: Kind::Balance {
                account: account.to_owned(),
                amount: Amount::new(number, currency.clone()),
                tolerance: None,
                diff_amount: None,
            },
            span: adzuki_core::Span::new(adzuki_core::FileId(u32::MAX), 0, 0),
        },
        false,
    );
    Ok(Reconciled {
        account: account.to_owned(),
        day,
        ledger: ledger_balance(ledger, account, &currency, day),
        statement,
        assertion,
    })
}

/// The statement's transactions the ledger lacks, and the ledger's transactions on `account` (or under it) dated
/// `first` to `last` that the statement lacks.
pub fn unmatched(
    statement: &[Directive],
    ledger: &[Arc<Directive>],
    account: &str,
    first: Date,
    last: Date,
) -> (Vec<Directive>, Vec<Arc<Directive>>) {
    let near = |a: Date, b: Date| {
        a.add_days(2).is_some_and(|x| b <= x) && b.add_days(2).is_some_and(|x| a <= x)
    };
    let txns: Vec<&Directive> = statement
        .iter()
        .filter(|d| matches!(d.kind, Kind::Transaction { .. }))
        .collect();
    let mine: Vec<&Arc<Directive>> = ledger
        .iter()
        .filter(|d| d.date >= first && d.date <= last)
        .filter(|d| match &d.kind {
            Kind::Transaction { postings, .. } => {
                postings.iter().any(|p| under(&p.account, account))
            }
            _ => false,
        })
        .collect();
    // each side's entry matched once at most, in date order, so two equal payments match two entries
    let mut taken = vec![false; mine.len()];
    let mut missing = Vec::new();
    for s in &txns {
        match mine
            .iter()
            .enumerate()
            .position(|(k, l)| !taken[k] && near(s.date, l.date) && crate::alike(s, l))
        {
            Some(k) => taken[k] = true,
            None => missing.push((*s).clone()),
        }
    }
    let extra = mine
        .iter()
        .zip(&taken)
        .filter(|(_, t)| !**t)
        .map(|(l, _)| Arc::clone(l))
        .collect();
    (missing, extra)
}
