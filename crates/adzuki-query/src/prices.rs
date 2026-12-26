//! Prices between currencies, read from a ledger's Price entries, as Beancount's price map answers them: every rate
//! with its inverse, the last one of a day winning; a rate on a date is the latest on or before it.

use std::collections::HashMap;

use adzuki_core::data::{Directive, Kind, Maybe};
use adzuki_core::inventory::Position;
use adzuki_core::{Date, Decimal};

#[derive(Default)]
pub struct PriceMap {
    /// For each (base, quote), its rates in date order, one a day.
    rates: HashMap<(String, String), Vec<(Date, Decimal)>>,
}

fn one() -> Decimal {
    Decimal::new(false, 1, 0)
}

impl PriceMap {
    pub fn new<'a>(entries: impl IntoIterator<Item = &'a Directive>) -> Self {
        let mut raw: HashMap<(String, String), Vec<(Date, Decimal)>> = HashMap::new();
        let mut order: Vec<(String, String)> = Vec::new();
        for d in entries {
            if let Kind::Price { currency, amount } = &d.kind
                && let (Maybe::Some(n), Maybe::Some(q)) = (&amount.number, &amount.currency)
            {
                let k = (currency.clone(), q.clone());
                if !raw.contains_key(&k) {
                    order.push(k.clone());
                }
                raw.entry(k).or_default().push((d.date, *n));
            }
        }
        // a pair given both ways: the direction with fewer rates is inverted into the other
        for k in &order {
            let inv = (k.1.clone(), k.0.clone());
            let (Some(a), Some(b)) = (raw.get(k).map(Vec::len), raw.get(&inv).map(Vec::len)) else {
                continue;
            };
            let (remove, keep) = if a < b {
                (k.clone(), inv)
            } else {
                (inv, k.clone())
            };
            let moved = raw.remove(&remove).unwrap_or_default();
            let target = raw.entry(keep).or_default();
            target.extend(
                moved
                    .into_iter()
                    .filter(|(_, r)| !r.is_zero())
                    .filter_map(|(d, r)| one().checked_div(r).ok().map(|x| (d, x))),
            );
        }
        let mut rates: HashMap<(String, String), Vec<(Date, Decimal)>> = HashMap::new();
        for (k, mut list) in raw {
            // sorted by date, the last of a date kept
            list.sort_by_key(|x| x.0);
            let mut uniq: Vec<(Date, Decimal)> = Vec::new();
            for x in list {
                match uniq.last_mut() {
                    Some(l) if l.0 == x.0 => *l = x,
                    _ => uniq.push(x),
                }
            }
            let inverse: Vec<(Date, Decimal)> = uniq
                .iter()
                .filter(|(_, r)| !r.is_zero())
                .filter_map(|(d, r)| one().checked_div(*r).ok().map(|x| (*d, x)))
                .collect();
            rates.insert((k.1.clone(), k.0.clone()), inverse);
            rates.insert(k, uniq);
        }
        Self { rates }
    }

    /// The rate of `base` in `quote` on `date` (the latest without one).
    pub fn rate(&self, base: &str, quote: &str, date: Option<Date>) -> Option<Decimal> {
        if base == quote {
            return Some(one());
        }
        let list = self.rates.get(&(base.to_owned(), quote.to_owned()))?;
        match date {
            None => list.last().map(|x| x.1),
            Some(d) => {
                let i = list.partition_point(|x| x.0 <= d);
                (i > 0).then(|| list[i - 1].1)
            }
        }
    }

    /// An amount in `target`, directly or through `via`; unchanged when no rate converts it.
    pub fn convert(
        &self,
        number: Decimal,
        currency: &str,
        target: &str,
        date: Option<Date>,
        via: Option<&str>,
    ) -> (Decimal, String) {
        if let Some(r) = self.rate(currency, target, date) {
            return (number * r, target.to_owned());
        }
        if let Some(v) = via
            && v != target
            && let Some(r1) = self.rate(currency, v, date)
            && let Some(r2) = self.rate(v, target, date)
        {
            return (number * r1 * r2, target.to_owned());
        }
        (number, currency.to_owned())
    }

    /// A position's market value in its cost currency; its units when it has no cost or no price.
    pub fn value(&self, p: &Position, date: Option<Date>) -> (Decimal, String) {
        if let Some(c) = &p.cost
            && let Some(r) = self.rate(&p.currency, &c.currency, date)
        {
            return (p.number * r, c.currency.clone());
        }
        (p.number, p.currency.clone())
    }
}
