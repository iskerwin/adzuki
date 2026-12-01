//! Prices as Fava's price map answers them (`fava.beans.prices.FavaPriceMap`): every price recorded for its pair and,
//! unless it is zero, its inverse for the reversed pair, in the ledger's order; the last one of a day kept. Unlike
//! Beancount's map, no direction is dropped.

use std::collections::HashMap;

use adzuki_core::data::{Directive, Kind, Maybe};
use adzuki_core::{Date, Decimal};

#[derive(Default)]
pub struct Prices {
    rates: HashMap<(String, String), Vec<(Date, Decimal)>>,
}

fn one() -> Decimal {
    Decimal::new(false, 1, 0)
}

impl Prices {
    /// From the ledger's Price entries, in its order.
    pub fn new<'a>(entries: impl IntoIterator<Item = &'a Directive>) -> Self {
        let mut raw: HashMap<(String, String), Vec<(Date, Decimal)>> = HashMap::new();
        for d in entries {
            let Kind::Price { currency, amount } = &d.kind else {
                continue;
            };
            let (Maybe::Some(rate), Maybe::Some(quote)) = (&amount.number, &amount.currency) else {
                continue;
            };
            raw.entry((currency.clone(), quote.clone()))
                .or_default()
                .push((d.date, *rate));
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
        Self { rates: raw }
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
