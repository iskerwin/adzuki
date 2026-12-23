//! Prices as Fava's price map answers them (`fava.beans.prices.FavaPriceMap`): every price recorded for its pair and,
//! unless it is zero, its inverse for the reversed pair, in the ledger's order; the last one of a day kept. Unlike
//! Beancount's map, no direction is dropped.

use std::collections::HashMap;

use adzuki_core::data::{Directive, Kind, Maybe};
use adzuki_core::{Date, Decimal};

#[derive(Default)]
pub struct Prices {
    /// The pairs priced, each in the direction most of its prices are in (the first, when as many are in both).
    pairs: Vec<(String, String)>,
    rates: HashMap<(String, String), Vec<(Date, Decimal)>>,
}

fn one() -> Decimal {
    Decimal::new(false, 1, 0)
}

impl Prices {
    /// From the ledger's Price entries, in its order.
    pub fn new<'a>(entries: impl IntoIterator<Item = &'a Directive>) -> Self {
        let mut raw: HashMap<(String, String), Vec<(Date, Decimal)>> = HashMap::new();
        let mut counts: HashMap<(String, String), usize> = HashMap::new();
        let mut order: Vec<(String, String)> = Vec::new();
        for d in entries {
            let Kind::Price { currency, amount } = &d.kind else {
                continue;
            };
            let (Maybe::Some(rate), Maybe::Some(quote)) = (&amount.number, &amount.currency) else {
                continue;
            };
            let pair = (currency.clone(), quote.clone());
            *counts.entry(pair.clone()).or_insert_with(|| {
                order.push(pair.clone());
                0
            }) += 1;
            raw.entry(pair).or_default().push((d.date, *rate));
            if !rate.is_zero()
                && let Ok(inverse) = one().checked_div(*rate)
            {
                raw.entry((quote.clone(), currency.clone()))
                    .or_default()
                    .push((d.date, inverse));
            }
        }
        for rates in raw.values_mut() {
            // the last of each day
            let mut kept: Vec<(Date, Decimal)> = Vec::with_capacity(rates.len());
            for r in rates.drain(..) {
                match kept.last_mut() {
                    Some(last) if last.0 == r.0 => *last = r,
                    _ => kept.push(r),
                }
            }
            *rates = kept;
        }
        let mut pairs: Vec<(String, String)> = Vec::new();
        for pair in order {
            let back = (pair.1.clone(), pair.0.clone());
            let other = counts.get(&back).copied().unwrap_or(0);
            let n = counts[&pair];
            if other < n || pair == back || (other == n && !pairs.contains(&back)) {
                pairs.push(pair);
            }
        }
        Self { pairs, rates: raw }
    }

    /// The pairs there are prices of, sorted; one of two `operating` currencies both ways.
    pub fn pairs(&self, operating: &[String]) -> Vec<(&str, &str)> {
        let mut all: Vec<(&str, &str)> = Vec::new();
        for (base, quote) in &self.pairs {
            all.push((base, quote));
            if operating.contains(base) && operating.contains(quote) {
                all.push((quote, base));
            }
        }
        all.sort_unstable();
        all.dedup();
        all
    }

    /// The pair's prices, the last of each day, the oldest first.
    pub fn all(&self, base: &str, quote: &str) -> &[(Date, Decimal)] {
        let key = (base.to_owned(), quote.to_owned());
        self.rates.get(&key).map_or(&[], Vec::as_slice)
    }

    /// The rate of `base` in `quote` on `date` (the latest on or before it), or the latest of all without a date; 1
    /// between a currency and itself.
    pub fn get(&self, base: &str, quote: &str, date: Option<Date>) -> Option<Decimal> {
        if base == quote {
            return Some(one());
        }
        let rates = self.rates.get(&(base.to_owned(), quote.to_owned()))?;
        match date {
            None => rates.last().map(|r| r.1),
            Some(d) => {
                let i = rates.partition_point(|r| r.0 <= d);
                (i > 0).then(|| rates[i - 1].1)
            }
        }
    }
}
