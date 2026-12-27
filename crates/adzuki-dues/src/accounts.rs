//! What an account's `open` says of it beside its currencies, as Ledger X writes it (docs/accounts.md): the day its
//! statement closes, when that is due, how far it may be overdrawn; and what follows from it: cards' bills, and the
//! accounts whose balance waits to be checked against the bank's.

use std::sync::Arc;

use adzuki_core::data::{Directive, Kind, Meta, MetaValue};
use adzuki_core::{Date, Decimal};

use crate::{Sums, add, under, units};

pub const NAME: &str = "name";
/// The last day of an account's month, that day included.
pub const STATEMENT_DAY: &str = "statement_day";
pub const DUE_DAY: &str = "due_day";
pub const LIMIT: &str = "credit_limit";
pub const MINIMUM_RATE: &str = "min_payment_rate";
pub const OVERDRAWN: &str = "allow_negative";
/// The bank's own figures for a statement: `DATE custom "card-bill" ACCOUNT OWED [MINIMUM]`.
pub const BILL: &str = "card-bill";

/// An account as it was opened and closed.
pub struct Account<'a> {
    pub name: &'a str,
    /// Which of the entries opens it.
    pub entry: usize,
    pub opened: Date,
    pub closed: Option<(usize, Date)>,
    pub currencies: &'a [String],
    pub booking: Option<&'static str>,
    pub meta: &'a Meta,
}

/// Every account with an `open`, by name; of two the first.
pub fn accounts(entries: &[Arc<Directive>]) -> Vec<Account<'_>> {
    let mut out: Vec<Account> = Vec::new();
    for (i, d) in entries.iter().enumerate() {
        if let Kind::Open {
            account,
            currencies,
            booking,
        } = &d.kind
        {
            out.push(Account {
                name: account,
                entry: i,
                opened: d.date,
                closed: None,
                currencies: currencies.as_deref().unwrap_or_default(),
                booking: booking.map(|b| b.name()),
                meta: &d.meta,
            });
        }
    }
    out.sort_by(|a, b| a.name.cmp(b.name));
    out.dedup_by(|b, a| a.name == b.name);
    for (i, d) in entries.iter().enumerate() {
        if let Kind::Close { account } = &d.kind
            && let Ok(at) = out.binary_search_by(|a| a.name.cmp(account))
        {
            out[at].closed.get_or_insert((i, d.date));
        }
    }
    out
}

impl Account<'_> {
    pub fn open_on(&self, day: Date) -> bool {
        self.closed.is_none_or(|(_, d)| d > day)
    }

    /// A day of the month its `open` gives.
    pub fn day(&self, key: &str) -> Option<i64> {
        let n = number(self.meta.get(key)?)?;
        let whole = n.to_fixed();
        let day = whole.split('.').next()?.parse().ok()?;
        (1..=31).contains(&day).then_some(day)
    }

    /// `credit_limit: 50000` or `"50000 CNY"`; one in another currency says nothing.
    pub fn limit(&self, currency: &str) -> Option<Decimal> {
        let (n, c) = match self.meta.get(LIMIT)? {
            MetaValue::Number(n) => (*n, None),
            MetaValue::Amount(a) => (*a.number.as_option()?, a.currency.as_option().cloned()),
            MetaValue::Str(s) => {
                let s = s.replace(',', "");
                let mut words = s.split_whitespace();
                let n = Decimal::from_literal(words.next()?)?;
                (n, words.next().map(str::to_owned))
            }
            _ => return None,
        };
        let fits = c.is_none_or(|c| c == currency);
        (fits && !n.is_zero() && !n.is_sign_negative()).then_some(n)
    }

    pub fn may_be_overdrawn(&self) -> bool {
        match self.meta.get(OVERDRAWN) {
            Some(MetaValue::Bool(b)) => *b,
            Some(MetaValue::Str(s)) => matches!(s.to_lowercase().as_str(), "true" | "yes" | "1"),
            Some(MetaValue::Number(n)) => n.cmp_value(Decimal::new(false, 1, 0)).is_eq(),
            _ => false,
        }
    }

    /// The part of a bill to pay at least, when the bank's figure isn't written: `0.05`, `5` or `"5%"`; a tenth
    /// without one.
    fn rate(&self) -> Decimal {
        let one = Decimal::new(false, 1, 0);
        let read = |v: &MetaValue| match v {
            MetaValue::Str(s) if s.trim().ends_with('%') => {
                let n = Decimal::from_literal(s.trim().trim_end_matches('%').trim())?;
                Some(n.scaleb(-2))
            }
            v => number(v),
        };
        let r = self.meta.get(MINIMUM_RATE).and_then(read);
        let r = r.filter(|r| !r.is_zero() && !r.is_sign_negative());
        let r = r.unwrap_or(Decimal::new(false, 1, -1));
        let r = if r > one { r.scaleb(-2) } else { r };
        r.min(one)
    }
}

fn number(v: &MetaValue) -> Option<Decimal> {
    match v {
        MetaValue::Number(n) => Some(*n),
        MetaValue::Str(s) => Decimal::from_literal(s.trim()),
        _ => None,
    }
}

/// `day` in the month `months` after that of `d`, or that month's last.
fn day_in(d: Date, months: i64, day: i64) -> Date {
    let m = i64::from(d.year) * 12 + i64::from(d.month) - 1 + months;
    let (year, month) = (m.div_euclid(12), m.rem_euclid(12) + 1);
    (1..=day.clamp(1, 31))
        .rev()
        .find_map(|day| Date::new(year, month, day))
        .unwrap_or(d)
}

/// The latest closing day on or before `d`.
fn closed_by(d: Date, day: i64) -> Date {
    let this = day_in(d, 0, day);
    if d >= this { this } else { day_in(d, -1, day) }
}

/// The first closing day on or after `d`.
fn closes_from(d: Date, day: i64) -> Date {
    let this = day_in(d, 0, day);
    if d <= this { this } else { day_in(d, 1, day) }
}

fn zero() -> Decimal {
    Decimal::new(false, 0, 0)
}

fn cents(n: Decimal) -> Decimal {
    n.quantize(Decimal::new(false, 0, -2)).unwrap_or(n)
}

/// Less than half a cent.
fn nothing(n: Decimal) -> bool {
    n < Decimal::new(false, 5, -3)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    Settled,
    /// The least is paid, which isn't late; the rest carries interest.
    LeastPaid,
    Due,
    Late,
}

/// A card's latest bill, and what came after it.
#[derive(Clone, Debug)]
pub struct Card {
    pub account: String,
    pub currency: String,
    /// The closing days: of this bill, of the one before and of the next.
    pub closed: Date,
    pub before: Date,
    pub next: Date,
    pub due: Date,
    /// There is no `due_day`: 20 days are taken.
    pub due_guessed: bool,
    pub billed: Decimal,
    pub least: Decimal,
    pub least_guessed: bool,
    /// What came in since: payments, and refunds.
    pub paid: Decimal,
    /// What was spent since.
    pub unbilled: Decimal,
    /// What is owed today.
    pub owed: Decimal,
    pub limit: Option<Decimal>,
    /// Which entry has the bank's figures.
    pub bill: Option<usize>,
}

impl Card {
    pub fn left(&self) -> Decimal {
        (self.billed - self.paid).max(zero())
    }

    pub fn least_left(&self) -> Decimal {
        (self.least - self.paid).max(zero())
    }

    pub fn standing(&self, today: Date) -> Standing {
        if nothing(self.left()) {
            Standing::Settled
        } else if nothing(self.least_left()) {
            Standing::LeastPaid
        } else if today > self.due {
            Standing::Late
        } else {
            Standing::Due
        }
    }
}

struct Bill<'a> {
    entry: usize,
    account: &'a str,
    owed: Decimal,
    least: Option<Decimal>,
    currency: &'a str,
}

fn bill(entry: usize, d: &Directive) -> Option<Bill<'_>> {
    let Kind::Custom { kind, values } = &d.kind else {
        return None;
    };
    if kind != BILL {
        return None;
    }
    let account = values.iter().flatten().find_map(|(v, _)| match v {
        MetaValue::Account(a) | MetaValue::Str(a) => Some(a.as_str()),
        _ => None,
    })?;
    let mut amounts = values.iter().flatten().filter_map(|(v, _)| match v {
        MetaValue::Amount(a) => Some((a.number.as_option()?.abs(), a.currency.as_option()?)),
        _ => None,
    });
    let (owed, currency) = amounts.next()?;
    let least = amounts.find(|(_, c)| *c == currency).map(|(n, _)| n);
    Some(Bill {
        entry,
        account,
        owed,
        least,
        currency,
    })
}

/// The cards: every open account of liabilities with a closing day. `base` is for one that names no currency and holds
/// none.
pub fn cards(
    entries: &[Arc<Directive>],
    liabilities: &str,
    base: Option<&str>,
    today: Date,
) -> Vec<Card> {
    let bills: Vec<Bill> = (entries.iter().enumerate())
        .filter_map(|(i, d)| bill(i, d))
        .collect();
    let mut out = Vec::new();
    for a in accounts(entries) {
        let Some(day) = a.day(STATEMENT_DAY) else {
            continue;
        };
        if a.closed.is_some() || !under(a.name, liabilities) {
            continue;
        }
        let largest = || {
            let held = held(entries, a.name, None);
            let most = held.into_iter().max_by_key(|(_, n)| n.abs());
            most.map(|(c, _)| c)
        };
        let currency = a.currencies.first().cloned().or_else(largest);
        let Some(currency) = currency.or(base.map(str::to_owned)) else {
            continue;
        };
        let closed = closed_by(today, day);
        let before = day_in(closed, -1, day);
        let (mut then, mut paid, mut unbilled) = (zero(), zero(), zero());
        for (date, n) in postings(entries, a.name, &currency) {
            if date <= closed {
                then = then + n;
            } else if date <= today {
                if n.is_sign_negative() {
                    unbilled = unbilled - n;
                } else {
                    paid = paid + n;
                }
            }
        }
        let due = a.day(DUE_DAY).map(|due| {
            let same = day_in(closed, 0, due);
            if same > closed {
                same
            } else {
                day_in(closed, 1, due)
            }
        });
        // the bank's figures for this one: after the one before it, up to its day
        let said = bills.iter().rfind(|b| {
            let on = entries[b.entry].date;
            b.account == a.name && b.currency == currency && on > before && on <= closed
        });
        let billed = said.map_or((-then).max(zero()), |b| b.owed);
        let least = said.and_then(|b| b.least);
        out.push(Card {
            account: a.name.to_owned(),
            closed,
            before,
            next: closes_from(today.next_day().unwrap_or(today), day),
            due: due.unwrap_or_else(|| closed.add_days(20).unwrap_or(closed)),
            due_guessed: due.is_none(),
            billed,
            least: least
                .unwrap_or_else(|| cents(billed * a.rate()))
                .min(billed),
            least_guessed: least.is_none(),
            paid,
            unbilled,
            owed: unbilled - paid - then,
            limit: a.limit(&currency),
            bill: said.map(|b| b.entry),
            currency,
        });
    }
    out
}

/// What was posted to an account and those under it, in one currency.
fn postings<'a>(
    entries: &'a [Arc<Directive>],
    account: &'a str,
    currency: &'a str,
) -> impl Iterator<Item = (Date, Decimal)> + 'a {
    let of = move |d: &'a Arc<Directive>| {
        let all = match &d.kind {
            Kind::Transaction { postings, .. } => postings.as_slice(),
            _ => &[],
        };
        let own = all.iter().filter(move |p| under(&p.account, account));
        let own = own.filter_map(units).filter(move |(_, c)| *c == currency);
        own.map(|(n, _)| (d.date, n))
    };
    entries.iter().flat_map(of)
}

/// What an account and those under it hold, up to a day.
pub fn held(entries: &[Arc<Directive>], account: &str, until: Option<Date>) -> Sums {
    let mut sums = Sums::new();
    for d in entries {
        let Kind::Transaction { postings, .. } = &d.kind else {
            continue;
        };
        if until.is_some_and(|u| d.date > u) {
            continue;
        }
        for (n, c) in (postings.iter())
            .filter(|p| under(&p.account, account))
            .filter_map(units)
        {
            add(&mut sums, c, n);
        }
    }
    sums
}

/// The account most often paid from into this one.
pub fn pays(entries: &[Arc<Directive>], account: &str, assets: &str) -> Option<String> {
    let mut count: Vec<(&str, usize)> = Vec::new();
    for d in entries {
        let Kind::Transaction { postings, .. } = &d.kind else {
            continue;
        };
        let sign = |p: &adzuki_core::data::Posting| units(p).map(|(n, _)| n.is_sign_negative());
        if !(postings.iter()).any(|p| p.account == account && sign(p) == Some(false)) {
            continue;
        }
        for p in postings {
            if under(&p.account, assets) && sign(p) == Some(true) {
                match count.iter_mut().find(|(a, _)| *a == p.account) {
                    Some((_, n)) => *n += 1,
                    None => count.push((&p.account, 1)),
                }
            }
        }
    }
    let most = (count.into_iter()).max_by_key(|(a, n)| (*n, std::cmp::Reverse(*a)));
    most.map(|(a, _)| a.to_owned())
}

/// An account to check against the bank: its closing day is over and no `balance` was written since. The bank shows
/// what is there now, so that is compared; what is written then is what the ledger had at the end of the closing day.
#[derive(Clone, Debug)]
pub struct Check {
    pub account: String,
    pub currency: String,
    pub closed: Date,
    /// At the end of the closing day, those under the account too, as `balance` counts.
    pub then: Decimal,
    pub now: Decimal,
    /// Its entries since, up to today.
    pub since: usize,
    pub last: Option<Date>,
}

impl Check {
    /// A `balance` is of a day's beginning.
    pub fn date(&self) -> Date {
        self.closed.next_day().unwrap_or(self.closed)
    }
}

/// `roots` are those of assets and liabilities.
pub fn checks(
    entries: &[Arc<Directive>],
    roots: [&str; 2],
    base: Option<&str>,
    today: Date,
) -> Vec<Check> {
    let mut out = Vec::new();
    let yesterday = today.add_days(-1).unwrap_or(today);
    for a in accounts(entries) {
        let Some(day) = a.day(STATEMENT_DAY) else {
            continue;
        };
        if !a.open_on(today) || !roots.iter().any(|r| under(a.name, r)) {
            continue;
        }
        let closed = closed_by(yesterday, day);
        if a.opened >= closed {
            continue;
        }
        let mut currencies = a.currencies.to_vec();
        if currencies.is_empty() {
            currencies = (held(entries, a.name, Some(today)).into_iter())
                .map(|(c, _)| c)
                .collect();
            currencies.sort();
        }
        if currencies.is_empty() {
            currencies.extend(base.map(str::to_owned));
        }
        let several = currencies.len() > 1;
        for currency in currencies {
            let of = |d: &Arc<Directive>| match &d.kind {
                Kind::Balance {
                    account, amount, ..
                } => (account == a.name && amount.currency.as_option() == Some(&currency))
                    .then_some(d.date),
                _ => None,
            };
            let last = entries.iter().filter_map(of).max();
            if last.is_some_and(|d| d > closed) {
                continue;
            }
            let (mut then, mut now) = (zero(), zero());
            for (date, n) in postings(entries, a.name, &currency) {
                if date <= closed {
                    then = then + n;
                }
                if date <= today {
                    now = now + n;
                }
            }
            if several && last.is_none() && nothing(then.abs()) && nothing(now.abs()) {
                continue;
            }
            let since = entries.iter().filter(|d| {
                let Kind::Transaction { postings, .. } = &d.kind else {
                    return false;
                };
                d.date > closed
                    && d.date <= today
                    && (postings.iter().filter(|p| under(&p.account, a.name)))
                        .any(|p| units(p).is_some_and(|(_, c)| c == currency))
            });
            out.push(Check {
                account: a.name.to_owned(),
                closed,
                then,
                now,
                since: since.count(),
                last,
                currency,
            });
        }
    }
    out
}
