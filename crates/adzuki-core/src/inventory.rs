//! `beancount.core.inventory`: positions keyed by currency and cost.
//!
//! Python's `Inventory` is a dict keyed by `(currency, cost)`, and its
//! iteration order is observable (booking matches lots in that order). So
//! this is an ordered list with the same rules: updating a key keeps its
//! place and takes the incoming cost, reaching zero removes it, and a new
//! key goes at the end.

use std::collections::BTreeSet;

use crate::Decimal;
use crate::data::Cost;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Position {
    pub number: Decimal,
    pub currency: String,
    pub cost: Option<Cost>,
}

/// What adding to an inventory did (`MatchResult`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatchResult {
    Created,
    Reduced,
    Augmented,
    Ignored,
}

/// `number.same_sign`: zero counts as positive.
pub fn same_sign(a: Decimal, b: Decimal) -> bool {
    (a >= Decimal::ZERO) == (b >= Decimal::ZERO)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Inventory {
    positions: Vec<Position>,
}

impl Inventory {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.positions.is_empty()
    }

    pub fn len(&self) -> usize {
        self.positions.len()
    }

    pub fn iter(&self) -> std::slice::Iter<'_, Position> {
        self.positions.iter()
    }

    /// `add_amount`: returns the position that was there before, if any.
    pub fn add(
        &mut self,
        number: Decimal,
        currency: &str,
        cost: Option<&Cost>,
    ) -> (Option<Position>, MatchResult) {
        let found = self
            .positions
            .iter()
            .position(|p| p.currency == currency && p.cost.as_ref() == cost);
        match found {
            Some(i) => {
                let prev = self.positions[i].clone();
                let result = if same_sign(prev.number, number) {
                    MatchResult::Augmented
                } else {
                    MatchResult::Reduced
                };
                let total = prev.number + number;
                if total == Decimal::ZERO {
                    self.positions.remove(i);
                } else {
                    self.positions[i] = Position {
                        number: total,
                        currency: currency.to_owned(),
                        cost: cost.cloned(),
                    };
                }
                (Some(prev), result)
            }
            None if number == Decimal::ZERO => (None, MatchResult::Ignored),
            None => {
                self.positions.push(Position {
                    number,
                    currency: currency.to_owned(),
                    cost: cost.cloned(),
                });
                (None, MatchResult::Created)
            }
        }
    }

    /// `get_currency_units`: the units of `currency` over every lot, summed
    /// in order from `0`.
    pub fn currency_units(&self, currency: &str) -> Decimal {
        self.positions
            .iter()
            .filter(|p| p.currency == currency)
            .fold(Decimal::ZERO, |sum, p| sum + p.number)
    }

    /// `is_reduced_by`: some lot in `currency` has the opposite sign.
    pub fn is_reduced_by(&self, number: Decimal, currency: &str) -> bool {
        number != Decimal::ZERO
            && self
                .positions
                .iter()
                .any(|p| p.currency == currency && !same_sign(number, p.number))
    }

    /// `is_mixed`: positive and negative lots of one currency.
    pub fn is_mixed(&self) -> bool {
        let mut signs: Vec<(&str, bool)> = Vec::new();
        for p in &self.positions {
            let sign = p.number >= Decimal::ZERO;
            match signs.iter().find(|(c, _)| *c == p.currency) {
                Some((_, s)) if *s != sign => return true,
                Some(_) => {}
                None => signs.push((&p.currency, sign)),
            }
        }
        false
    }

    pub fn currencies(&self) -> BTreeSet<&str> {
        self.positions.iter().map(|p| p.currency.as_str()).collect()
    }

    pub fn cost_currencies(&self) -> BTreeSet<&str> {
        self.positions
            .iter()
            .filter_map(|p| p.cost.as_ref().map(|c| c.currency.as_str()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> Decimal {
        Decimal::from_python_str(s).unwrap()
    }

    fn cost(n: &str) -> Cost {
        Cost {
            number: d(n),
            currency: "USD".into(),
            date: None,
            label: None,
        }
    }

    #[test]
    fn dict_order_and_numeric_keys() {
        let mut inv = Inventory::new();
        inv.add(d("1"), "A", None);
        inv.add(d("2"), "B", Some(&cost("1.0")));
        // 1.00 is the same key as 1.0, and the incoming cost replaces it in place.
        assert_eq!(
            inv.add(d("3"), "B", Some(&cost("1.00"))).1,
            MatchResult::Augmented
        );
        let order: Vec<&str> = inv.iter().map(|p| p.currency.as_str()).collect();
        assert_eq!(order, ["A", "B"]);
        assert_eq!(
            inv.iter()
                .nth(1)
                .unwrap()
                .cost
                .as_ref()
                .unwrap()
                .number
                .to_string(),
            "1.00"
        );
        // Reaching zero removes; adding again appends.
        assert_eq!(inv.add(d("-1"), "A", None).1, MatchResult::Reduced);
        inv.add(d("1"), "A", None);
        let order: Vec<&str> = inv.iter().map(|p| p.currency.as_str()).collect();
        assert_eq!(order, ["B", "A"]);
        assert_eq!(inv.add(d("0"), "C", None).1, MatchResult::Ignored);
        assert!(inv.is_reduced_by(d("-1"), "B"));
        assert!(!inv.is_reduced_by(d("0"), "B"));
    }
}
