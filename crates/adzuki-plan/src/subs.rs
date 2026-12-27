//! `custom "subscription"`, as Ledger X writes them: a subscription's lines, the latest in force, and the transactions
//! that are its charges. Each becomes a rule, so that it is due, forecast and listed as a recurring one is.

use adzuki_core::data::{Directive, Kind, MetaValue, Posting};
use adzuki_core::{Date, Decimal};

use crate::rules::{Every, Leg, Problem, Rule, Step, Wrong, amount, string};

/// The metadata of a transaction that is a charge without the link.
pub const META: &str = "subscription";

/// The metadata of one paid on top of the charge before it.
pub const TOPUP: &str = "topup";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Active,
    Paused,
    Cancelled,
}

impl Status {
    fn of(word: &str) -> Self {
        match word {
            "paused" | "pause" => Self::Paused,
            "cancelled" | "canceled" | "cancel" => Self::Cancelled,
            _ => Self::Active,
        }
    }
}

/// What tells a subscription's rule from a `recurring` one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sub {
    pub status: Status,
    /// The plan in force: what is paid, on which account and from which.
    pub number: Decimal,
    pub currency: String,
    pub account: String,
    pub funding: String,
    /// The next charge its last plan sets.
    pub next: Option<Date>,
    pub trial: Option<Date>,
    /// When the plan in force began, or began again, and when it came to its present state.
    pub since: Date,
    pub state_since: Date,
    /// Its lines, by their place among the entries, and which of them skip a day.
    pub lines: Vec<(usize, bool)>,
    /// The charges paid on top of the one before, and those given back.
    pub topups: Vec<usize>,
    pub refunds: Vec<usize>,
    /// What its charges carry.
    pub link: String,
    /// Paused or cancelled: nothing is due or coming.
    pub off: bool,
    /// Renewed by hand.
    pub manual: bool,
    /// Its charges, by their place among the entries.
    pub charges: Vec<usize>,
}

/// `monthly`, `half-yearly` or `N days|weeks|months|years`.
pub fn period(word: &str) -> Option<Every> {
    let word = word.trim().to_ascii_lowercase();
    let e = |n, step| Some(Every { n, step });
    match &*word {
        "daily" => return e(1, Step::Day),
        "weekly" => return e(1, Step::Week),
        "biweekly" => return e(2, Step::Week),
        "monthly" => return e(1, Step::Month),
        "quarterly" => return e(1, Step::Quarter),
        "half-yearly" | "halfyearly" | "semiannual" | "semiannually" => return e(6, Step::Month),
        "yearly" | "annual" | "annually" => return e(1, Step::Year),
        _ => {}
    }
    let (n, unit) = word.split_once(' ')?;
    let n = n.parse().ok().filter(|n| (1..=1000).contains(n))?;
    let step = match unit.trim().trim_end_matches('s') {
        "day" => Step::Day,
        "week" => Step::Week,
        "month" => Step::Month,
        "year" => Step::Year,
        _ => return None,
    };
    e(n, step)
}

/// An interval as a subscription's line has it.
pub fn word(e: Every) -> String {
    match (e.n, e.step) {
        (1, Step::Week) => "weekly".to_owned(),
        (1, Step::Month) => "monthly".to_owned(),
        (1, Step::Quarter) | (3, Step::Month) => "quarterly".to_owned(),
        (2, Step::Quarter) | (6, Step::Month) => "half-yearly".to_owned(),
        (1, Step::Year) => "yearly".to_owned(),
        (n, Step::Quarter) => format!("{} months", n * 3),
        (n, step) => {
            let unit = match step {
                Step::Day => "day",
                Step::Week => "week",
                Step::Month | Step::Quarter => "month",
                Step::Year => "year",
            };
            format!("{n} {unit}{}", if n > 1 { "s" } else { "" })
        }
    }
}

/// Its link when no line gives one: `sub-` and the name's letters and digits, or a short hash of another script's.
pub fn link(name: &str) -> String {
    let lower = name.to_lowercase();
    let words = lower.split(|c: char| !c.is_ascii_alphanumeric());
    let mut slug = words
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if slug.len() < 2 {
        let mut h = name.bytes().fold(2_166_136_261_u32, |h, b| {
            (h ^ u32::from(b)).wrapping_mul(16_777_619)
        });
        let mut digits = Vec::new();
        while h > 0 {
            digits.push(char::from_digit(h % 36, 36).unwrap_or('0'));
            h /= 36;
        }
        if !slug.is_empty() {
            slug.push('-');
        }
        slug.extend(digits.iter().rev());
    }
    slug.truncate(40);
    format!("sub-{slug}")
}

fn told(v: &MetaValue) -> String {
    match v {
        MetaValue::Str(s) | MetaValue::Account(s) => s.clone(),
        MetaValue::Bool(b) => if *b { "true" } else { "false" }.to_owned(),
        MetaValue::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

fn day(v: &MetaValue) -> Option<Date> {
    match v {
        MetaValue::Date(d) => Some(*d),
        MetaValue::Str(s) => {
            let (y, m, d) = adzuki_syntax::parse_date(s)?;
            Date::new(y.into(), m.into(), d.into())
        }
        _ => None,
    }
}

/// A subscription's lines read up to one of them.
struct Read<'a> {
    name: &'a str,
    plan: Option<(Every, Decimal, String)>,
    /// When the plan in force began, or began again.
    since: Date,
    state_since: Date,
    on: bool,
    status: Status,
    lines: Vec<(usize, bool)>,
    /// The next charge a line sets.
    next: Option<Date>,
    trial: Option<Date>,
    skips: Vec<Date>,
    account: String,
    funding: String,
    payee: String,
    link: Option<String>,
    manual: bool,
    varies: bool,
    at: &'a Directive,
}

impl<'a> Read<'a> {
    fn new(name: &'a str, d: &'a Directive) -> Self {
        Self {
            name,
            plan: None,
            since: d.date,
            state_since: d.date,
            on: true,
            status: Status::Active,
            lines: Vec::new(),
            next: None,
            trial: None,
            skips: Vec::new(),
            account: String::new(),
            funding: String::new(),
            payee: String::new(),
            link: None,
            manual: false,
            varies: false,
            at: d,
        }
    }

    fn line(&mut self, at: usize, d: &'a Directive, values: &[MetaValue]) {
        let mut word = None;
        let (mut every, mut paid) = (None, None);
        for v in values {
            match (string(v), amount(v)) {
                (Some(s), _) => match period(s) {
                    Some(p) => every = Some(p),
                    None => word = Some(s.to_lowercase()),
                },
                (_, Some((n, c))) => paid = Some((n, c.to_owned())),
                _ => {}
            }
        }
        let mut skip = false;
        let state = self.status;
        if let (Some(e), Some((n, c))) = (every, paid) {
            let said = d.meta.get("status").map(|s| told(s).to_lowercase());
            self.status = said.map_or(Status::Active, |s| Status::of(&s));
            let now = self.status == Status::Active;
            // a later line changes the plan; only one that starts it again begins a new run
            if self.plan.is_none() || (!self.on && now) {
                self.since = d.date;
            }
            self.plan = Some((e, n, c));
            self.on = now;
            self.next = d.meta.get("next").and_then(day);
        } else if self.plan.is_none() {
            // nothing began yet
            return;
        } else if word.as_deref() == Some("skip") {
            self.skips.push(d.date);
            skip = true;
        } else if let Some(w) = word {
            self.status = Status::of(&w);
            let now = self.status == Status::Active;
            if now && !self.on {
                self.since = d.date;
            }
            self.on = now;
            if !now {
                self.next = None;
            }
        }
        if self.status != state {
            self.state_since = d.date;
        }
        self.at = d;
        self.lines.push((at, skip));
        for (k, v) in &d.meta.entries {
            match k.as_str() {
                _ if skip => {}
                "account" => self.account = told(v),
                "funding" => self.funding = told(v),
                "payee" => self.payee = told(v),
                "link" => self.link = Some(told(v)).filter(|l| !l.is_empty()),
                "trial_end" => self.trial = day(v),
                "renew" => self.manual = told(v).eq_ignore_ascii_case("manual"),
                "variable" => {
                    self.varies = matches!(&*told(v).to_lowercase(), "true" | "yes" | "1");
                }
                _ => {}
            }
        }
    }
}

/// The posting that pays for the subscription: to its account, or else the first expense.
fn paying<'a>(postings: &'a [Posting], account: &str, expenses: &str) -> Option<&'a Posting> {
    let there = |p: &&Posting| (p.units.as_ref()).is_some_and(|u| u.number.as_option().is_some());
    let expense = |p: &&Posting| {
        let under = p.account.strip_prefix(expenses);
        under.is_some_and(|r| r.starts_with(':'))
    };
    let to = postings.iter().filter(there).find(|p| p.account == account);
    to.or_else(|| postings.iter().filter(there).find(expense))
}

/// What a transaction paid for the subscription, and from where.
fn charge<'a>(
    postings: &'a [Posting],
    account: &str,
    expenses: &str,
) -> Option<(Decimal, &'a str)> {
    let number = |p: &Posting| p.units.as_ref()?.number.as_option().copied();
    let p = paying(postings, account, expenses)?;
    let from = postings
        .iter()
        .find(|q| number(q).is_some_and(|n| n.is_sign_negative()));
    Some((number(p)?, from.map_or("", |q| &q.account)))
}

/// What a charge paid for its subscription, in the currency it was paid in; less than nothing when it was given back.
pub fn paid<'a>(d: &'a Directive, s: &Sub, expenses: &str) -> Option<(Decimal, &'a str)> {
    let Kind::Transaction { postings, .. } = &d.kind else {
        return None;
    };
    let p = paying(postings, &s.account, expenses)?;
    let u = p.units.as_ref()?;
    Some((*u.number.as_option()?, u.currency.as_option()?))
}

/// The subscription a new transaction pays for: the one of its account and payee whose amount is near; none when
/// several are as near.
pub fn matching<'a>(
    rules: &'a [Rule],
    payee: &str,
    account: &str,
    n: Decimal,
    currency: &str,
) -> Option<&'a Rule> {
    let whole = |n| Decimal::new(false, n, 0);
    let mut near: Vec<(Decimal, &Rule)> = Vec::new();
    for r in rules {
        let Some(s) = &r.sub else { continue };
        let named = r.payee.as_deref().filter(|p| !p.is_empty());
        let fits = r.name == payee || named.is_some_and(|p| payee.contains(p));
        if s.status == Status::Cancelled
            || account.is_empty()
            || s.account != account
            || s.currency != currency
            || !fits
        {
            continue;
        }
        let off = (n - s.number).abs();
        // three tenths of it, or six when it varies
        let far = s.number.abs() * whole(if r.varies { 6 } else { 3 });
        if off <= Decimal::new(false, 1, -2) || off * whole(10) <= far {
            near.push((off, r));
        }
    }
    let least = near.iter().map(|(off, _)| *off).min()?;
    let mut best = near.into_iter().filter(|(off, _)| *off == least);
    let one = best.next()?.1;
    best.next().is_none().then_some(one)
}

/// Whether the ledger says the transaction is a charge: of `name`, or of any without one.
pub(crate) fn is_charge(d: &Directive, sub: Option<(&str, &str)>) -> bool {
    let Kind::Transaction { links, .. } = &d.kind else {
        return false;
    };
    let named = d.meta.get(META).map(told).filter(|n| !n.is_empty());
    match sub {
        Some((name, link)) => {
            links.iter().any(|l| **l == *link) || named.is_some_and(|n| n == name)
        }
        None => named.is_some() || links.iter().any(|l| l.starts_with("sub-")),
    }
}

/// The subscriptions of `entries`, each as a rule whose first day is where its days are counted from.
pub(crate) fn read(entries: &[&Directive], expenses: &str) -> (Vec<Rule>, Vec<Problem>) {
    let mut all: Vec<Read> = Vec::new();
    for (at, d) in entries.iter().enumerate() {
        let Kind::Custom { kind, values } = &d.kind else {
            continue;
        };
        let values: Vec<MetaValue> = (values.as_deref().unwrap_or(&[]).iter())
            .map(|(v, _)| v.clone())
            .collect();
        let Some(MetaValue::Str(name)) = values.first().filter(|_| kind == META) else {
            continue;
        };
        // borrowed from the entry, not from the copy
        let Kind::Custom {
            values: Some(own), ..
        } = &d.kind
        else {
            continue;
        };
        let Some((MetaValue::Str(own), _)) = own.first() else {
            continue;
        };
        let i = all.iter().position(|r| r.name == name).unwrap_or_else(|| {
            all.push(Read::new(own, d));
            all.len() - 1
        });
        all[i].line(at, d, &values[1..]);
    }
    let mut rules = Vec::new();
    let mut problems = Vec::new();
    for r in all {
        let link = r.link.clone().unwrap_or_else(|| link(r.name));
        let mut wrong = |kind| {
            problems.push(Problem {
                file: r.at.meta.file.to_string(),
                line: r.at.meta.line,
                kind,
            });
        };
        let Some((every, number, currency)) = r.plan else {
            wrong(Wrong::SubscriptionForm);
            continue;
        };
        let (mut charges, mut topups, mut refunds) = (Vec::new(), Vec::new(), Vec::new());
        let mut last: Option<(Date, &str)> = None;
        for (i, d) in entries.iter().enumerate() {
            if !is_charge(d, Some((r.name, &link))) {
                continue;
            }
            charges.push(i);
            let Kind::Transaction { postings, .. } = &d.kind else {
                continue;
            };
            let more = matches!(d.meta.get(TOPUP), Some(v) if told(v).eq_ignore_ascii_case("true"));
            // a refund, or something paid on top, isn't a period's
            match charge(postings, &r.account, expenses) {
                Some((n, _)) if n.is_sign_negative() => refunds.push(i),
                Some(_) if more && last.is_some() => topups.push(i),
                Some((_, from)) => last = Some((d.date, from)),
                None => {}
            }
        }
        let from = last.map_or("", |(_, f)| f);
        let from = if from.is_empty() { &r.funding } else { from };
        if r.on && (from.is_empty() || r.account.is_empty()) {
            wrong(Wrong::SubscriptionAccounts);
        }
        let paid = last.map(|(d, _)| d).filter(|d| *d >= r.since);
        let mut first = paid.unwrap_or(r.since);
        let set = r.next.filter(|n| *n > first);
        let mut skips = r.skips;
        match set {
            Some(n) => first = n,
            None => skips.extend(paid),
        }
        let leg = |account: &str, number, elided| Leg {
            account: account.to_owned(),
            number,
            currency: currency.clone(),
            elided,
        };
        let whole = !from.is_empty() && !r.account.is_empty();
        rules.push(Rule {
            name: r.name.to_owned(),
            payee: Some(r.payee).filter(|p| !p.is_empty()),
            first,
            every,
            until: None,
            // nothing before the trial is over
            after: r.trial,
            replaced: None,
            varies: r.varies,
            legs: if whole {
                vec![leg(&r.account, number, false), leg(from, -number, true)]
            } else {
                Vec::new()
            },
            skips,
            file: r.at.meta.file.to_string(),
            line: r.at.meta.line,
            sub: Some(Sub {
                link,
                off: !r.on || !whole,
                manual: r.manual,
                charges,
                topups,
                refunds,
                status: r.status,
                since: r.since,
                state_since: r.state_since,
                number,
                currency: currency.clone(),
                account: r.account,
                funding: r.funding,
                next: r.next,
                trial: r.trial,
                lines: r.lines,
            }),
        });
    }
    rules.sort_by(|a, b| a.name.cmp(&b.name));
    (rules, problems)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn periods_and_links() {
        let e = |n, step| Some(Every { n, step });
        assert_eq!(period("Half-Yearly"), e(6, Step::Month));
        assert_eq!(period("2 weeks"), e(2, Step::Week));
        assert_eq!(period("1 year"), e(1, Step::Year));
        assert_eq!(period("paused"), None);
        assert_eq!(period("0 days"), None);
        assert_eq!(link("iCloud+ 200 GB"), "sub-icloud-200-gb");
        assert!(link("视频").starts_with("sub-") && link("视频").len() > 6);
        assert_ne!(link("视频"), link("音乐"));
    }
}
