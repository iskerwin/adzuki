//! What one has and owes, at cost and at the market: Fava's holdings queries, worked out without the query engine,
//! which an app then need not carry.

use std::cmp::Reverse;
use std::sync::Arc;

use adzuki_core::data::{Directive, Kind, PostingCost};
use adzuki_core::inventory::{Inventory, Position};
use adzuki_core::{Date, Decimal};
use adzuki_query::prices::PriceMap;
use adzuki_report::Filtered;
use adzuki_report::inventory::Totals;

use crate::figures::{Figures, Stat, StatKind, find};

/// What the holdings are grouped by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum By {
    #[default]
    Account,
    Currency,
    CostCurrency,
    Lot,
}

pub struct Holding {
    /// None where the holdings aren't grouped by it.
    pub account: Option<String>,
    pub units: Totals,
    /// What one was bought for, of a lot.
    pub cost: Option<Decimal>,
    /// The same of all there is of a commodity.
    pub average: Option<Decimal>,
    pub price: Option<Decimal>,
    pub paid: Totals,
    pub worth: Totals,
    /// The worth less what was paid.
    pub gain: Totals,
    /// That in a hundred of what was paid; none when it is nothing.
    pub percent: Option<Decimal>,
    /// When a lot was bought.
    pub bought: Option<Date>,
}

impl Holding {
    /// The account, or what is held.
    pub fn name(&self) -> String {
        match &self.account {
            Some(a) => a.clone(),
            None => {
                let all: Vec<&str> = self.units.iter().map(|(c, _)| c.as_str()).collect();
                all.join(" ")
            }
        }
    }

    /// Whether a sum only says again how much there is.
    pub fn says_again(&self, sum: &Totals) -> bool {
        less(sum, &self.units).iter().all(|(_, n)| n.is_zero())
    }
}

#[derive(Default)]
pub struct Holdings {
    /// The currencies the whole is in, the first leading.
    pub main: Vec<String>,
    pub worth: Totals,
    pub paid: Totals,
    pub gain: Totals,
    /// By account or commodity the largest first, otherwise in order.
    pub rows: Vec<Holding>,
}

impl Holdings {
    /// The worth, what was paid and the gain, with those in other currencies beside them.
    pub fn stats(&self, of: &Figures) -> [Stat; 3] {
        let of = Figures {
            main: &self.main,
            ..*of
        };
        [
            of.of_totals(StatKind::Worth, &self.worth, false),
            of.of_totals(StatKind::Total, &self.paid, false),
            of.of_totals(StatKind::Gain, &self.gain, false),
        ]
    }
}

fn less(a: &Totals, b: &Totals) -> Totals {
    let mut t = a.clone();
    b.iter().for_each(|(c, n)| t.add(c, -*n));
    t
}

fn totals<'a>(
    all: impl Iterator<Item = &'a Position>,
    of: impl Fn(&Position) -> (Decimal, String),
) -> Totals {
    // as an inventory keeps them, where a sum of nothing leaves its place
    let mut sums: Inventory = Inventory::default();
    for p in all {
        let (n, c) = of(p);
        sums.add(n, &c, None);
    }
    let mut out = Totals::default();
    sums.iter().for_each(|p| out.add(&p.currency, p.number));
    out
}

fn at_cost(p: &Position) -> (Decimal, String) {
    match &p.cost {
        Some(c) => (p.number * c.number, c.currency.clone()),
        None => (p.number, p.currency.clone()),
    }
}

/// What the postings of one row come to.
struct Group {
    account: String,
    root: usize,
    currency: String,
    cost_currency: Option<String>,
    cost: Option<Decimal>,
    date: Option<Date>,
    held: Inventory,
    /// The sums of each posting's own worth and cost, whatever their currencies, as the query divides them.
    worth: Decimal,
    paid: Decimal,
}

impl Group {
    fn is(&self, other: &Self, by: By) -> bool {
        let same_cost = match (self.cost, other.cost) {
            (Some(a), Some(b)) => a.cmp_value(b).is_eq(),
            (a, b) => a.is_none() && b.is_none(),
        };
        self.cost_currency == other.cost_currency
            && match by {
                By::CostCurrency => true,
                By::Currency => self.currency == other.currency,
                By::Account => self.currency == other.currency && self.account == other.account,
                By::Lot => {
                    self.currency == other.currency
                        && self.account == other.account
                        && self.date == other.date
                        && same_cost
                }
            }
    }

    fn row(self, by: By, prices: &PriceMap, on: Option<Date>) -> Holding {
        let units = totals(self.held.iter(), |p| (p.number, p.currency.clone()));
        let paid = totals(self.held.iter(), at_cost);
        let worth = totals(self.held.iter(), |p| prices.value(p, on));
        let divided = |a: Decimal, b: Decimal| {
            if b.is_zero() {
                Some(Decimal::ZERO)
            } else {
                a.checked_div(b).ok()
            }
        };
        let percent = divided(self.worth.abs() - self.paid.abs(), self.paid);
        let percent = percent.map(|n| n * Decimal::new(false, 100, 0));
        let priced = matches!(by, By::Currency | By::Lot);
        let quote = self.cost_currency.as_deref().filter(|_| priced);
        let of = |t: &Totals, c: &str| find(t, c).unwrap_or(Decimal::ZERO);
        Holding {
            gain: less(&worth, &paid),
            price: quote.and_then(|q| prices.rate(&self.currency, q, on)),
            average: quote
                .filter(|_| by == By::Currency)
                .and_then(|q| divided(of(&paid, q), of(&units, &self.currency))),
            cost: self.cost.filter(|_| by == By::Lot),
            bought: self.date.filter(|_| by == By::Lot),
            percent: percent.filter(|n| !n.is_zero()),
            account: matches!(by, By::Account | By::Lot).then_some(self.account),
            units,
            paid,
            worth,
        }
    }
}

fn groups(
    entries: &[Arc<Directive>],
    roots: [&str; 2],
    by: By,
    prices: &PriceMap,
    on: Option<Date>,
) -> Vec<Group> {
    let mut all: Vec<Group> = Vec::new();
    for d in entries {
        let Kind::Transaction { postings, .. } = &d.kind else {
            continue;
        };
        for p in postings {
            let root = p.account.split(':').next().unwrap_or("");
            let Some(root) = roots.iter().position(|r| *r == root) else {
                continue;
            };
            let Some(u) = &p.units else { continue };
            let (Some(n), Some(c)) = (u.number.as_option(), u.currency.as_option()) else {
                continue;
            };
            let cost = match &p.cost {
                Some(PostingCost::Cost(c)) => Some(c),
                _ => None,
            };
            let one = Position {
                number: *n,
                currency: c.clone(),
                cost: cost.cloned(),
            };
            let (worth, paid) = (prices.value(&one, on).0, at_cost(&one).0);
            let new = Group {
                account: p.account.to_string(),
                root,
                currency: c.clone(),
                cost_currency: cost.map(|c| c.currency.clone()),
                cost: cost.map(|c| c.number),
                date: cost.and_then(|c| c.date),
                held: Inventory::default(),
                worth: Decimal::ZERO,
                paid: Decimal::ZERO,
            };
            let at = all.iter().position(|g| g.is(&new, by));
            let at = at.unwrap_or_else(|| {
                all.push(new);
                all.len() - 1
            });
            let to = &mut all[at];
            to.held.add(*n, c, cost);
            to.worth = to.worth + worth;
            to.paid = to.paid + paid;
        }
    }
    match by {
        By::Account => all.sort_by(|a, b| {
            (a.root, &a.account, &a.currency).cmp(&(b.root, &b.account, &b.currency))
        }),
        By::Lot => all.sort_by(|a, b| {
            (a.root, &a.account, &a.currency, a.date).cmp(&(
                b.root,
                &b.account,
                &b.currency,
                b.date,
            ))
        }),
        By::Currency => all
            .sort_by(|a, b| (&a.currency, &a.cost_currency).cmp(&(&b.currency, &b.cost_currency))),
        By::CostCurrency => all.sort_by(|a, b| a.cost_currency.cmp(&b.cost_currency)),
    }
    all
}

/// What is held at the end of the period, valued on its last day.
pub fn holdings(f: &Filtered, operating: &[String], by: By) -> Holdings {
    let entries = f.with_prices();
    let prices = PriceMap::new(entries.iter().map(|d| &**d));
    let on = f.price_date();
    let [assets, liabilities, ..] = f.ledger.options.root_names();
    let rows = groups(&entries, [assets, liabilities], by, &prices, on).into_iter();
    let rows = rows.map(|g| g.row(by, &prices, on));
    let mut all = Holdings {
        rows: rows.filter(|r| !r.units.is_empty()).collect(),
        ..Holdings::default()
    };
    if all.rows.is_empty() {
        return all;
    }
    for r in &all.rows {
        r.worth.iter().for_each(|(c, n)| all.worth.add(c, *n));
        r.paid.iter().for_each(|(c, n)| all.paid.add(c, *n));
    }
    all.gain = less(&all.worth, &all.paid);
    for c in operating {
        let has = find(&all.worth, c).is_some() || find(&all.paid, c).is_some();
        if has && !all.main.contains(c) {
            all.main.push(c.clone());
        }
    }
    if all.main.is_empty() {
        // the one most is priced in
        let in_it = |c: &str| {
            all.rows
                .iter()
                .filter(|r| find(&r.worth, c).is_some())
                .count()
        };
        let most = all.worth.iter().map(|(c, _)| (in_it(c), c)).max();
        all.main.extend(most.map(|(_, c)| c.clone()));
    }
    if matches!(by, By::Account | By::Currency)
        && let Some(c) = all.main.first()
    {
        // the largest first, as on the reports
        all.rows
            .sort_by_key(|r| Reverse(find(&r.worth, c).map_or(Decimal::ZERO, Decimal::abs)));
    }
    all
}
