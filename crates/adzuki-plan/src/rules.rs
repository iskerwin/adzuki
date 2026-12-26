//! The plan directives, read.

use adzuki_core::data::{Directive, Kind, Maybe, MetaValue};
use adzuki_core::{Date, Decimal};

use adzuki_report::tree::is_under;

use crate::add;
use crate::subs::{self, Sub};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Day,
    Week,
    Month,
    Quarter,
    Year,
}

impl Step {
    /// The word a budget has for it.
    pub fn word(self) -> &'static str {
        match self {
            Self::Day => "daily",
            Self::Week => "weekly",
            Self::Month => "monthly",
            Self::Quarter => "quarterly",
            Self::Year => "yearly",
        }
    }

    pub fn parse(word: &str) -> Option<Self> {
        [
            Self::Day,
            Self::Week,
            Self::Month,
            Self::Quarter,
            Self::Year,
        ]
        .into_iter()
        .find(|s| s.word().eq_ignore_ascii_case(word))
    }

    /// How many fit in a year.
    pub fn per_year(self) -> u32 {
        match self {
            Self::Day => 365,
            Self::Week => 52,
            Self::Month => 12,
            Self::Quarter => 4,
            Self::Year => 1,
        }
    }
}

/// Every `n` steps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Every {
    pub n: u32,
    pub step: Step,
}

impl Every {
    /// The occurrence `i` places after `first`, counted from `first`; a day its month doesn't have is the month's last.
    pub fn nth(self, first: Date, i: u32) -> Option<Date> {
        let k = i64::from(i) * i64::from(self.n);
        let months = match self.step {
            Step::Day => return first.add_days(k),
            Step::Week => return first.add_days(k * 7),
            Step::Month => k,
            Step::Quarter => k * 3,
            Step::Year => k * 12,
        };
        let m = i64::from(first.month) - 1 + months;
        let (y, m) = (
            i64::from(first.year) + m.div_euclid(12),
            m.rem_euclid(12) + 1,
        );
        (0..4).find_map(|back| Date::new(y, m, i64::from(first.day) - back))
    }
}

/// One posting of a rule. The elided one has its amounts worked out, and `elided` set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Leg {
    pub account: String,
    pub number: Decimal,
    pub currency: String,
    pub elided: bool,
}

/// One `recurring` directive, or a subscription ([`subs`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    pub name: String,
    pub payee: Option<String>,
    pub first: Date,
    pub every: Every,
    /// The last day an occurrence can fall on.
    pub until: Option<Date>,
    /// An occurrence only falls after this day.
    pub after: Option<Date>,
    /// The day a later directive of the same name takes over.
    pub replaced: Option<Date>,
    pub varies: bool,
    pub legs: Vec<Leg>,
    pub skips: Vec<Date>,
    pub file: String,
    pub line: u32,
    pub sub: Option<Sub>,
}

impl Rule {
    /// The occurrences up to `through`, that day included, the skipped ones left out.
    pub fn dates(&self, through: Date) -> impl Iterator<Item = Date> + '_ {
        (0..)
            .map_while(|i| self.every.nth(self.first, i))
            .take_while(move |d| {
                *d <= through
                    && self.until.is_none_or(|u| *d <= u)
                    && self.replaced.is_none_or(|r| *d < r)
            })
            .take_while(|_| !self.sub.as_ref().is_some_and(|s| s.off))
            .filter(|d| self.after.is_none_or(|a| *d > a) && !self.skips.contains(d))
    }

    /// Whether an occurrence can still come after `today`.
    pub fn goes_on(&self, today: Date) -> bool {
        !self.sub.as_ref().is_some_and(|s| s.off)
            && self.until.is_none_or(|u| u > today)
            && self.replaced.is_none_or(|r| r > today)
    }

    /// What it adds to the accounts under `roots` a year, by currency; nothing for a transfer between them.
    pub fn a_year(&self, roots: &[&str]) -> Vec<(String, Decimal)> {
        let whole = |n: u32| Decimal::new(false, n.into(), 0);
        let mut out = Vec::new();
        for l in &self.legs {
            if roots.iter().any(|r| is_under(&l.account, r)) {
                add(
                    &mut out,
                    &l.currency,
                    l.number * whole(self.every.step.per_year()),
                );
            }
        }
        out.retain(|(_, n)| !n.is_zero());
        for (_, n) in &mut out {
            let e = n.exponent().min(0);
            if let Ok(x) = n.checked_div(whole(self.every.n)) {
                *n = x.quantize(Decimal::new(false, 1, e)).unwrap_or(x);
            }
        }
        out
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Goal {
    pub name: String,
    pub account: String,
    pub from: Date,
    pub number: Decimal,
    pub currency: String,
    pub by: Date,
    pub file: String,
    pub line: u32,
}

/// What is wrong with a plan directive, which is left out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub file: String,
    pub line: u32,
    pub kind: Wrong,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wrong {
    /// Not `recurring NAME INTERVAL ACCOUNT [AMOUNT] ACCOUNT [AMOUNT] …`.
    RecurringForm,
    /// Not `recurring-skip NAME`.
    SkipForm,
    /// Not `goal NAME ACCOUNT AMOUNT DATE`.
    GoalForm,
    Interval(String),
    TwoWithoutAmount,
    /// What the amounts sum to.
    Unbalanced(String),
    /// This metadata's value is of another kind than it takes.
    Meta(&'static str),
    /// `recurring-skip` of a name or a day no rule has.
    NothingToSkip(String),
    /// Two of the same name start on one day.
    SameDay(String),
    /// No line of it is `subscription NAME INTERVAL AMOUNT`.
    SubscriptionForm,
    /// It doesn't say what it is spent on or paid from, and no charge does.
    SubscriptionAccounts,
}

impl std::fmt::Display for Wrong {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Self::RecurringForm => f.write_str(
                "not `custom \"recurring\" NAME INTERVAL ACCOUNT [AMOUNT] ACCOUNT [AMOUNT] …`",
            ),
            Self::SkipForm => f.write_str("not `custom \"recurring-skip\" NAME`"),
            Self::GoalForm => f.write_str("not `custom \"goal\" NAME ACCOUNT AMOUNT DATE`"),
            Self::Interval(w) => write!(
                f,
                "{w:?} is not daily, weekly, monthly, quarterly or yearly"
            ),
            Self::TwoWithoutAmount => f.write_str("more than one account without an amount"),
            Self::Unbalanced(by) => write!(f, "the amounts don't sum to zero: {by} left"),
            Self::Meta("every") => f.write_str("`every` takes a whole number from 1 to 1000"),
            Self::Meta("until") => f.write_str("`until` takes a date"),
            Self::Meta("varies") => f.write_str("`varies` takes TRUE or FALSE"),
            Self::Meta(k) => write!(f, "`{k}` takes a string"),
            Self::NothingToSkip(n) => {
                write!(f, "no recurring {n:?} has an occurrence on this day")
            }
            Self::SameDay(n) => write!(f, "another recurring {n:?} starts on the same day"),
            Self::SubscriptionForm => {
                f.write_str("not `custom \"subscription\" NAME INTERVAL AMOUNT`")
            }
            Self::SubscriptionAccounts => f.write_str(
                "the subscription needs `account` (what it is spent on) and `funding` (what it is paid from)",
            ),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plans {
    /// The recurring ones by name, then by first day; then the subscriptions by name.
    pub rules: Vec<Rule>,
    pub goals: Vec<Goal>,
    /// In the ledger's order.
    pub problems: Vec<Problem>,
}

type Values = [(MetaValue, adzuki_core::data::CustomType)];

pub(crate) fn string(v: &MetaValue) -> Option<&str> {
    match v {
        MetaValue::Str(s) => Some(s),
        _ => None,
    }
}

pub(crate) fn amount(v: &MetaValue) -> Option<(Decimal, &str)> {
    match v {
        MetaValue::Amount(a) => match (&a.number, &a.currency) {
            (Maybe::Some(n), Maybe::Some(c)) => Some((*n, c)),
            _ => None,
        },
        _ => None,
    }
}

fn legs(values: &Values) -> Result<Vec<Leg>, Wrong> {
    let mut legs: Vec<(&str, Option<(Decimal, &str)>)> = Vec::new();
    for (v, _) in values {
        if let MetaValue::Account(a) = v {
            legs.push((a, None));
        } else {
            let got = amount(v).ok_or(Wrong::RecurringForm)?;
            match legs.last_mut() {
                Some((_, slot @ None)) => *slot = Some(got),
                _ => return Err(Wrong::RecurringForm),
            }
        }
    }
    if legs.len() < 2 {
        return Err(Wrong::RecurringForm);
    }
    if legs.iter().filter(|l| l.1.is_none()).count() > 1 {
        return Err(Wrong::TwoWithoutAmount);
    }
    let mut rest: Vec<(String, Decimal)> = Vec::new();
    for (n, c) in legs.iter().filter_map(|l| l.1) {
        add(&mut rest, &c.to_owned(), n);
    }
    rest.retain(|(_, n)| !n.is_zero());
    if legs.iter().all(|l| l.1.is_some()) && !rest.is_empty() {
        let by: Vec<String> = rest.iter().map(|(c, n)| format!("{n} {c}")).collect();
        return Err(Wrong::Unbalanced(by.join(", ")));
    }
    let mut out = Vec::new();
    for (account, given) in legs {
        let leg = |number, currency: &str, elided| Leg {
            account: account.to_owned(),
            number,
            currency: currency.to_owned(),
            elided,
        };
        match given {
            Some((n, c)) => out.push(leg(n, c, false)),
            None => out.extend(rest.iter().map(|(c, n)| leg(-*n, c, true))),
        }
    }
    Ok(out)
}

fn rule(d: &Directive, values: &Values) -> Result<Rule, Wrong> {
    let [(name, _), (word, _), rest @ ..] = values else {
        return Err(Wrong::RecurringForm);
    };
    let (Some(name), Some(word)) = (string(name), string(word)) else {
        return Err(Wrong::RecurringForm);
    };
    let step = Step::parse(word).ok_or_else(|| Wrong::Interval(word.to_owned()))?;
    let mut r = Rule {
        name: name.to_owned(),
        payee: None,
        first: d.date,
        every: Every { n: 1, step },
        until: None,
        after: None,
        replaced: None,
        varies: false,
        legs: legs(rest)?,
        skips: Vec::new(),
        file: d.meta.file.to_string(),
        line: d.meta.line,
        sub: None,
    };
    for (key, v) in &d.meta.entries {
        match (key.as_str(), v) {
            ("payee", MetaValue::Str(p)) => r.payee = Some(p.clone()),
            ("payee", _) => return Err(Wrong::Meta("payee")),
            ("until", MetaValue::Date(u)) => r.until = Some(*u),
            ("until", _) => return Err(Wrong::Meta("until")),
            ("varies", MetaValue::Bool(b)) => r.varies = *b,
            ("varies", _) => return Err(Wrong::Meta("varies")),
            ("every", MetaValue::Number(n)) => {
                r.every.n = (n.normalize().to_fixed().parse().ok())
                    .filter(|n| (1..=1000).contains(n))
                    .ok_or(Wrong::Meta("every"))?;
            }
            ("every", _) => return Err(Wrong::Meta("every")),
            _ => {}
        }
    }
    Ok(r)
}

fn goal(d: &Directive, values: &Values) -> Result<Goal, Wrong> {
    let [
        (MetaValue::Str(name), _),
        (MetaValue::Account(account) | MetaValue::Str(account), _),
        (target, _),
        (MetaValue::Date(by), _),
    ] = values
    else {
        return Err(Wrong::GoalForm);
    };
    let (number, currency) = amount(target).ok_or(Wrong::GoalForm)?;
    Ok(Goal {
        name: name.clone(),
        account: account.clone(),
        from: d.date,
        number,
        currency: currency.to_owned(),
        by: *by,
        file: d.meta.file.to_string(),
        line: d.meta.line,
    })
}

impl Plans {
    /// `entries` in the ledger's order; `expenses` is the name of the expense accounts' root.
    pub fn new<'a>(entries: impl IntoIterator<Item = &'a Directive>, expenses: &str) -> Self {
        let mut out = Self::default();
        let mut skips: Vec<(&Directive, &str)> = Vec::new();
        let entries: Vec<&Directive> = entries.into_iter().collect();
        for &d in &entries {
            let Kind::Custom { kind, values } = &d.kind else {
                continue;
            };
            let values = values.as_deref().unwrap_or(&[]);
            let wrong = match kind.as_str() {
                "recurring" => rule(d, values).map(|r| out.rules.push(r)).err(),
                "goal" => goal(d, values).map(|g| out.goals.push(g)).err(),
                "recurring-skip" => match values {
                    [(MetaValue::Str(name), _)] => {
                        skips.push((d, name));
                        None
                    }
                    _ => Some(Wrong::SkipForm),
                },
                _ => None,
            };
            if let Some(kind) = wrong {
                out.problem(d.meta.file.to_string(), d.meta.line, kind);
            }
        }
        out.rules
            .sort_by(|a, b| (&a.name, a.first).cmp(&(&b.name, b.first)));
        for i in 1..out.rules.len() {
            let (before, after) = out.rules.split_at_mut(i);
            let (b, a) = (&mut before[i - 1], &after[0]);
            if a.name == b.name {
                b.replaced = Some(a.first);
                if a.first == b.first {
                    let (file, line, name) = (a.file.clone(), a.line, a.name.clone());
                    out.problem(file, line, Wrong::SameDay(name));
                }
            }
        }
        for (d, name) in skips {
            let hit = (out.rules.iter_mut())
                .find(|r| r.name == name && r.dates(d.date).last() == Some(d.date));
            match hit {
                Some(r) => r.skips.push(d.date),
                None => out.problem(
                    d.meta.file.to_string(),
                    d.meta.line,
                    Wrong::NothingToSkip(name.to_owned()),
                ),
            }
        }
        let (rules, problems) = subs::read(&entries, expenses);
        out.rules.extend(rules);
        out.problems.extend(problems);
        out
    }

    fn problem(&mut self, file: String, line: u32, kind: Wrong) {
        self.problems.push(Problem { file, line, kind });
    }
}
