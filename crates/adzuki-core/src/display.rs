//! How many fractional digits each currency is shown with: Beancount's `DisplayContext` as the ledger builds it.
//!
//! Every amount the parser reads (postings, prices, balances, costs, custom and metadata values) counts its number's
//! fractional digits under its currency. A currency is shown with the count seen most often (ties to the larger), or
//! with the one the root file's `option "display_precision"` gives it.

use std::collections::BTreeMap;

use crate::Decimal;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DisplayPrecision {
    /// currency → fractional digits → how many numbers had them
    seen: BTreeMap<String, BTreeMap<i32, u64>>,
    /// currency → fractional digits set by `option "display_precision"`
    fixed: BTreeMap<String, i32>,
}

impl DisplayPrecision {
    /// One number read with its currency.
    pub fn update(&mut self, number: Decimal, currency: &str) {
        // most amounts are in a currency seen before: no new key to allocate
        let counts = match self.seen.get_mut(currency) {
            Some(c) => c,
            None => self.seen.entry(currency.to_owned()).or_default(),
        };
        *counts.entry(-number.exponent()).or_default() += 1;
    }

    /// Add what another file's parse saw (an included file).
    pub fn merge(&mut self, other: &Self) {
        for (currency, counts) in &other.seen {
            let mine = self.seen.entry(currency.clone()).or_default();
            for (digits, n) in counts {
                *mine.entry(*digits).or_default() += n;
            }
        }
    }

    /// Take back what [`DisplayPrecision::merge`] added: the counts of text that is gone.
    pub fn unmerge(&mut self, other: &Self) {
        for (currency, counts) in &other.seen {
            let Some(mine) = self.seen.get_mut(currency) else {
                continue;
            };
            for (digits, n) in counts {
                if let Some(m) = mine.get_mut(digits) {
                    *m = m.saturating_sub(*n);
                    if *m == 0 {
                        mine.remove(digits);
                    }
                }
            }
            if mine.is_empty() {
                self.seen.remove(currency);
            }
        }
    }

    /// `currency` shown with `digits` fractional digits whatever was seen (`option "display_precision"`).
    pub fn fix(&mut self, currency: &str, digits: i32) {
        self.fixed.insert(currency.to_owned(), digits);
    }

    /// The fractional digits `currency` is shown with: the fixed ones, else those seen most often (the larger on a
    /// tie); `None` if it was never seen.
    pub fn most_common(&self, currency: &str) -> Option<i32> {
        if let Some(d) = self.fixed.get(currency) {
            return Some(*d);
        }
        let counts = self.seen.get(currency)?;
        let mut best = None;
        let mut most = 0;
        for (digits, n) in counts {
            if *n >= most {
                most = *n;
                best = Some(*digits);
            }
        }
        best
    }

    /// The most fractional digits seen for `currency` (the fixed ones if it has them).
    pub fn max(&self, currency: &str) -> Option<i32> {
        if let Some(d) = self.fixed.get(currency) {
            return Some(*d);
        }
        self.seen.get(currency)?.keys().next_back().copied()
    }

    /// The currencies seen or fixed, sorted.
    pub fn currencies(&self) -> Vec<&str> {
        let mut v: Vec<&str> = self
            .seen
            .keys()
            .chain(self.fixed.keys())
            .map(String::as_str)
            .collect();
        v.sort_unstable();
        v.dedup();
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> Decimal {
        Decimal::from_literal(s).unwrap()
    }

    #[test]
    fn most_common_takes_the_larger_on_a_tie() {
        let mut p = DisplayPrecision::default();
        for n in ["1.00", "2", "3.5", "4.25"] {
            p.update(d(n), "USD");
        }
        assert_eq!(p.most_common("USD"), Some(2));
        p.update(d("7"), "USD");
        assert_eq!(p.most_common("USD"), Some(2));
        p.update(d("8"), "USD");
        assert_eq!(p.most_common("USD"), Some(0));
        assert_eq!(p.max("USD"), Some(2));
        assert_eq!(p.most_common("EUR"), None);
    }

    #[test]
    fn fixed_digits_win() {
        let mut p = DisplayPrecision::default();
        p.update(d("1.00"), "USD");
        p.fix("USD", 4);
        p.fix("JPY", 0);
        assert_eq!((p.most_common("USD"), p.max("USD")), (Some(4), Some(4)));
        assert_eq!(p.currencies(), ["JPY", "USD"]);
    }

    #[test]
    fn merge_adds_counts() {
        let (mut a, mut b) = (DisplayPrecision::default(), DisplayPrecision::default());
        a.update(d("1.0"), "USD");
        b.update(d("1.00"), "USD");
        b.update(d("2.00"), "USD");
        a.merge(&b);
        assert_eq!(a.most_common("USD"), Some(2));
    }
}
