//! Budgets as Fava reads and spreads them (`fava.core.budgets`): `custom "budget" ACCOUNT "INTERVAL" AMOUNT`, each
//! day of a range taking its share of the budget active on it.

use adzuki_core::data::{Directive, Kind, Maybe, MetaValue};
use adzuki_core::{Date, Decimal};
use adzuki_query::render::json_string;

use crate::charts::interval;
use crate::period::{FiscalYearEnd, Interval};

struct Budget {
    start: Date,
    interval: Interval,
    number: Decimal,
    currency: String,
}

/// Each account's budgets in entry order, the accounts in the order their first budget comes.
pub struct Budgets(Vec<(String, Vec<Budget>)>);

/// Numbers by currency in the order they came, zeros kept (Python's `defaultdict(Decimal)` and `Counter`).
type Sums = Vec<(String, Decimal)>;

fn zero() -> Decimal {
    Decimal::new(false, 0, 0)
}

/// `self[key] = number + self.get(key, 0)`.
fn add(sums: &mut Sums, key: &str, number: Decimal) {
    match sums.iter_mut().find(|(k, _)| k == key) {
        Some((_, n)) => *n = number + *n,
        None => sums.push((key.to_owned(), number + zero())),
    }
}

impl Budgets {
    /// `parse_budgets`: exactly a string (or account), a string naming an interval, and an amount; others skipped.
    pub fn new<'a>(entries: impl IntoIterator<Item = &'a Directive>, fye: FiscalYearEnd) -> Self {
        let mut out: Vec<(String, Vec<Budget>)> = Vec::new();
        for d in entries {
            let Kind::Custom {
                kind,
                values: Some(v),
            } = &d.kind
            else {
                continue;
            };
            if kind != "budget" {
                continue;
            }
            let [
                (account, _),
                (MetaValue::Str(name), _),
                (MetaValue::Amount(amount), _),
            ] = v.as_slice()
            else {
                continue;
            };
            let (MetaValue::Str(account) | MetaValue::Account(account)) = account else {
                continue;
            };
            let Some(interval) = interval(name, fye) else {
                continue;
            };
            let Maybe::Some(currency) = &amount.currency else {
                continue;
            };
            // `number or Decimal()`: no number, or a zero, is Decimal(0)
            let number = match &amount.number {
                Maybe::Some(n) if !n.is_zero() => *n,
                _ => zero(),
            };
            let b = Budget {
                start: d.date,
                interval,
                number,
                currency: currency.clone(),
            };
            match out.iter_mut().find(|(a, _)| a == account) {
                Some((_, list)) => list.push(b),
                None => out.push((account.clone(), vec![b])),
            }
        }
        Self(out)
    }

    /// The accounts with budgets, sorted.
    pub fn accounts(&self) -> Vec<&str> {
        let mut a: Vec<&str> = self.0.iter().map(|(a, _)| a.as_str()).collect();
        a.sort_unstable();
        a
    }

    /// `calculate_budget`: the budget of `account` over `[from, to)`, by currency.
    fn calculate(&self, account: &str, from: Date, to: Date) -> Sums {
        let mut sums = Sums::new();
        let Some((_, list)) = self.0.iter().find(|(a, _)| a == account) else {
            return sums;
        };
        let mut day = from;
        while day < to {
            // _matching_budgets: the last started of each currency, in entry order, until one starts later
            let mut active: Vec<&Budget> = Vec::new();
            for b in list {
                if b.start > day {
                    break;
                }
                match active.iter_mut().find(|a| a.currency == b.currency) {
                    Some(a) => *a = b,
                    None => active.push(b),
                }
            }
            for b in active {
                let start = b.interval.prev(day);
                let days = match b.interval {
                    Interval::Week => 7,
                    Interval::Day => 1,
                    i => i.next(start).ordinal() - start.ordinal(),
                };
                let share = b
                    .number
                    .checked_div(Decimal::new(false, days.unsigned_abs().into(), 0))
                    .unwrap_or_else(|_| zero());
                add(&mut sums, &b.currency, share);
            }
            match day.add_days(1) {
                Some(d) => day = d,
                None => break,
            }
        }
        sums
    }

    /// `calculate_budget_children`: the budgets of `account` and its subaccounts, summed as `Counter.update`.
    fn calculate_children(&self, account: &str, from: Date, to: Date) -> Sums {
        let prefix = format!("{account}:");
        let mut sums = Sums::new();
        for (child, _) in self
            .0
            .iter()
            .filter(|(a, _)| a == account || a.starts_with(&prefix))
        {
            let c = self.calculate(child, from, to);
            if sums.is_empty() {
                sums = c;
            } else {
                for (k, n) in c {
                    add(&mut sums, &k, n);
                }
            }
        }
        sums
    }

    /// `{"budget": …, "budget_children": …}` of `account` over `[from, to)`.
    pub fn json(&self, account: &str, from: Date, to: Date) -> String {
        format!(
            "{{\"budget\":{},\"budget_children\":{}}}",
            sums_json(&self.calculate(account, from, to)),
            sums_json(&self.calculate_children(account, from, to))
        )
    }

    /// The children budgets of `account` over `[from, to)` as JSON.
    pub fn children_json(&self, account: &str, from: Date, to: Date) -> String {
        sums_json(&self.calculate_children(account, from, to))
    }
}

fn sums_json(s: &Sums) -> String {
    let mut items: Vec<String> = s
        .iter()
        .map(|(c, n)| format!("{}:{n}", json_string(c)))
        .collect();
    items.sort();
    format!("{{{}}}", items.join(","))
}
