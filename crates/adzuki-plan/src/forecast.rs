//! Where the balances are heading: today's, what is planned, and what the budgets still allow.

use std::sync::Arc;

use adzuki_core::data::{Directive, Kind};
use adzuki_core::{Date, Decimal};
use adzuki_engine::Parsed;
use adzuki_report::budgets::Budgets;
use adzuki_report::tree::is_under;

use crate::occur::Occurrence;
use crate::rules::{Goal, Plans};
use crate::{add, zero};

pub type Sums = Vec<(String, Decimal)>;

/// The balances at the end of a day.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Point {
    pub date: Date,
    /// By account and currency, sorted.
    pub accounts: Vec<((String, String), Decimal)>,
    /// Assets and liabilities together, by currency, sorted.
    pub total: Sums,
    /// What the budgets still allow until then, by currency, sorted.
    pub budgeted: Sums,
}

impl Point {
    /// What `account` and its subaccounts hold of `currency`.
    pub fn balance(&self, account: &str, currency: &str) -> Decimal {
        (self.accounts.iter())
            .filter(|((a, c), _)| c == currency && is_under(a, account))
            .fold(zero(), |sum, (_, n)| sum + *n)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Forecast {
    /// Today first, then the end of each month, then the last day.
    pub points: Vec<Point>,
}

/// One change of an account's units, on the day the forecast has it.
struct Move<'a> {
    date: Date,
    account: &'a str,
    currency: &'a str,
    number: Decimal,
}

/// The ledger's own changes, in order, then those of the occurrences it lacks: a due one happens today.
fn moves<'a>(entries: &'a [Arc<Directive>], open: &'a [Occurrence], today: Date) -> Vec<Move<'a>> {
    let mut out = Vec::new();
    for d in entries {
        let Kind::Transaction { postings, .. } = &d.kind else {
            continue;
        };
        for p in postings {
            let Some(u) = &p.units else { continue };
            if let (Some(n), Some(c)) = (u.number.as_option(), u.currency.as_option()) {
                out.push(Move {
                    date: d.date,
                    account: &p.account,
                    currency: c,
                    number: *n,
                });
            }
        }
    }
    for o in open.iter().filter(|o| o.open()) {
        out.extend(o.rule.legs.iter().map(|l| Move {
            // after today's balance, so that a due one shows from the next point on
            date: o.date.max(today.add_days(1).unwrap_or(today)),
            account: &l.account,
            currency: &l.currency,
            number: l.number,
        }));
    }
    out.sort_by_key(|m| m.date);
    out
}

fn month_start(d: Date) -> Date {
    Date { day: 1, ..d }
}

fn next_month(d: Date) -> Option<Date> {
    match d.month {
        12 => Date::new(i64::from(d.year) + 1, 1, 1),
        m => Date::new(d.year.into(), i64::from(m) + 1, 1),
    }
}

/// The last days of the months from `today`'s to `until`, then `until`.
fn days(today: Date, until: Date) -> Vec<Date> {
    let mut out = Vec::new();
    let mut m = month_start(today);
    while let Some(next) = next_month(m) {
        let end = next.add_days(-1).unwrap_or(m);
        if end >= until {
            break;
        }
        if end > today {
            out.push(end);
        }
        m = next;
    }
    if until > today {
        out.push(until);
    }
    out
}

/// The balances from `today` to `until`. `found` are the occurrences through `until`.
pub fn forecast(
    ledger: &Parsed,
    budgets: &Budgets,
    found: &[Occurrence],
    today: Date,
    until: Date,
) -> Forecast {
    let [assets, liabilities, _, _, expenses] = ledger.options.root_names();
    let held = |a: &str| is_under(a, assets) || is_under(a, liabilities);
    let moves = moves(&ledger.directives, found, today);

    let budgeted = budgets.accounts();
    let top: Vec<&str> = (budgeted.iter().copied())
        .filter(|a| is_under(a, expenses))
        .filter(|a| !budgeted.iter().any(|b| b != a && is_under(a, b)))
        .collect();

    let mut balances: Vec<((&str, &str), Decimal)> = Vec::new();
    let mut allowed: Sums = Vec::new();
    let mut points = Vec::new();
    let mut at = 0;
    for date in std::iter::once(today).chain(days(today, until)) {
        while let Some(m) = moves.get(at).filter(|m| m.date <= date) {
            if held(m.account) {
                add(&mut balances, &(m.account, m.currency), m.number);
            }
            at += 1;
        }
        if date > today {
            let from = month_start(date);
            let end = date.add_days(1).unwrap_or(date);
            for a in &top {
                for (currency, budget) in budgets.calculate_children(a, from, end) {
                    let spent = (moves.iter())
                        .filter(|m| {
                            (from..end).contains(&m.date)
                                && m.currency == currency
                                && is_under(m.account, a)
                        })
                        .fold(zero(), |sum, m| sum + m.number);
                    let left = budget - spent;
                    if left > zero() {
                        // a budget's days don't divide evenly: to the cent, or as finely as the ledger writes it
                        let cent = Decimal::new(false, 1, spent.exponent().min(-2));
                        add(&mut allowed, &currency, left.quantize(cent).unwrap_or(left));
                    }
                }
            }
        }
        let mut accounts: Vec<((String, String), Decimal)> = (balances.iter())
            .filter(|(_, n)| !n.is_zero())
            .map(|((a, c), n)| (((*a).to_owned(), (*c).to_owned()), *n))
            .collect();
        accounts.sort_by(|a, b| a.0.cmp(&b.0));
        let mut total: Sums = Vec::new();
        for ((_, c), n) in &balances {
            add(&mut total, &(*c).to_owned(), *n);
        }
        // a currency only budgets are in still goes down
        for (c, _) in &allowed {
            add(&mut total, c, zero());
        }
        total.sort_by(|a, b| a.0.cmp(&b.0));
        let mut budgeted = allowed.clone();
        budgeted.sort_by(|a, b| a.0.cmp(&b.0));
        points.push(Point {
            date,
            accounts,
            total,
            budgeted,
        });
    }
    Forecast { points }
}

/// How far a goal is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GoalState<'a> {
    pub goal: &'a Goal,
    /// The balance at the end of the day before the goal's first.
    pub start: Decimal,
    pub now: Decimal,
    /// The balance the plans lead to on the goal's day (today's once it is past).
    pub expected: Decimal,
    /// What is missing a month, over the months left with this one counted; none once reached or past its day.
    pub monthly: Option<Decimal>,
}

impl GoalState<'_> {
    /// Whether `balance` is at the goal or beyond it, coming from where it started.
    fn there(&self, balance: Decimal) -> bool {
        if self.goal.number >= self.start {
            balance >= self.goal.number
        } else {
            balance <= self.goal.number
        }
    }

    pub fn reached(&self) -> bool {
        self.there(self.now)
    }

    pub fn on_track(&self) -> bool {
        self.there(self.expected)
    }

    /// How much of the way is behind, in percent, from 0 to 100, rounded down.
    pub fn percent(&self) -> u8 {
        if self.reached() {
            return 100;
        }
        let way = self.goal.number - self.start;
        let done = (self.now - self.start) * Decimal::new(false, 100, 0);
        let Ok(p) = done.checked_div(way) else {
            return 0;
        };
        // short of 100 however near: the text before the point is the whole percents
        let p = p.to_fixed();
        let whole = p.split('.').next().unwrap_or("0");
        whole.parse::<u8>().map_or(0, |p| p.min(99))
    }
}

/// Every goal, in the ledger's order. `found` are the occurrences through the last goal's day at least.
pub fn goals<'a>(
    plans: &'a Plans,
    ledger: &Parsed,
    found: &[Occurrence],
    today: Date,
) -> Vec<GoalState<'a>> {
    let moves = moves(&ledger.directives, found, today);
    (plans.goals.iter())
        .map(|goal| {
            let until = |keep: &dyn Fn(Date) -> bool| {
                (moves.iter())
                    .filter(|m| {
                        keep(m.date)
                            && m.currency == goal.currency
                            && is_under(m.account, &goal.account)
                    })
                    .fold(zero(), |sum, m| sum + m.number)
            };
            let mut g = GoalState {
                goal,
                start: until(&|d| d < goal.from),
                now: until(&|d| d <= today),
                expected: until(&|d| d <= goal.by.max(today)),
                monthly: None,
            };
            if !g.reached() && goal.by > today {
                let months = (i64::from(goal.by.year) - i64::from(today.year)) * 12
                    + i64::from(goal.by.month)
                    - i64::from(today.month)
                    + 1;
                let each = (goal.number - g.now).checked_div(Decimal::new(
                    false,
                    months.unsigned_abs().into(),
                    0,
                ));
                g.monthly = each.ok().map(|n| {
                    let e = goal.number.exponent().min(g.now.exponent()).min(0);
                    n.quantize(Decimal::new(false, 1, e)).unwrap_or(n)
                });
            }
            g
        })
        .collect()
}
