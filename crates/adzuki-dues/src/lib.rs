//! What others owe, read from plain entries as Ledger X writes them (docs/daily.md): money advanced and claimed back,
//! petty cash, and what people lent, borrowed or paid for each other. The accounts are the ones the ledger names with
//! `custom "adzuki-report" KEY ACCOUNT`.

pub mod accounts;
pub mod claims;
pub mod people;
pub mod settle;

use adzuki_core::data::MetaValue;

/// Money by currency, in the order the currencies are met.
pub type Sums = Vec<(String, adzuki_core::Decimal)>;

pub(crate) fn add(sums: &mut Sums, currency: &str, n: adzuki_core::Decimal) {
    match sums.iter_mut().find(|(c, _)| c == currency) {
        Some((_, m)) => *m = *m + n,
        None => sums.push((currency.to_owned(), n)),
    }
}

/// A posting's number and currency.
pub(crate) fn units(p: &adzuki_core::data::Posting) -> Option<(adzuki_core::Decimal, &str)> {
    let u = p.units.as_ref()?;
    Some((*u.number.as_option()?, u.currency.as_option()?))
}

/// A text, trimmed; none when there is nothing in it.
pub(crate) fn said(v: Option<&MetaValue>) -> Option<&str> {
    match v {
        Some(MetaValue::Str(s) | MetaValue::Account(s)) => Some(s.trim()).filter(|s| !s.is_empty()),
        _ => None,
    }
}

pub(crate) fn under(account: &str, root: &str) -> bool {
    (account.strip_prefix(root)).is_some_and(|r| r.is_empty() || r.starts_with(':'))
}

fn last_part(account: &str) -> &str {
    account.rsplit(':').next().unwrap_or(account)
}
