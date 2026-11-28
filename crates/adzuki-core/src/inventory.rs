//! `beancount.core.inventory`: positions keyed by currency and cost.
//!
//! Python's `Inventory` is a dict keyed by `(currency, cost)`, and its
//! iteration order is observable (booking matches lots in that order). So
//! this is an ordered list with the same rules: updating a key keeps its
//! place and takes the incoming cost, reaching zero removes it, and a new
//! key goes at the end.
//!
//! A lot's cost is a [`Cost`] by default. Booking also keeps positions
//! whose cost is still unfinished, as Python's booking does, so the cost
//! type is a parameter.

use std::collections::{BTreeSet, HashMap};
use std::hash::{BuildHasher, Hash, Hasher, RandomState};

use crate::Decimal;
use crate::data::Cost;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Position<C = Cost> {
    pub number: Decimal,
    pub currency: String,
    pub cost: Option<C>,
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

#[derive(Clone, Debug)]
pub struct Inventory<C = Cost> {
    positions: Vec<Position<C>>,
    /// Positions by the hash of their key, once there are enough of them
    /// for a scan to cost more than hashing (Python's dict lookup).
    index: Option<(RandomState, HashMap<u64, Vec<usize>>)>,
}

/// Inventories with more positions than this are indexed.
const INDEX_AT: usize = 16;

impl<C> Default for Inventory<C> {
    fn default() -> Self {
        Self {
            positions: Vec::new(),
            index: None,
        }
    }
}

impl<C: PartialEq> PartialEq for Inventory<C> {
    fn eq(&self, other: &Self) -> bool {
        self.positions == other.positions
    }
}

impl<C: Eq> Eq for Inventory<C> {}

impl<C: Clone + Eq + Hash> Inventory<C> {
    pub fn is_empty(&self) -> bool {
        self.positions.is_empty()
    }

    pub fn len(&self) -> usize {
        self.positions.len()
    }

    pub fn iter(&self) -> std::slice::Iter<'_, Position<C>> {
        self.positions.iter()
    }

    fn key_hash(state: &RandomState, currency: &str, cost: Option<&C>) -> u64 {
        let mut h = state.build_hasher();
        currency.hash(&mut h);
        cost.hash(&mut h);
        h.finish()
    }

    fn find(&self, currency: &str, cost: Option<&C>) -> Option<usize> {
        let is = |p: &Position<C>| p.currency == currency && p.cost.as_ref() == cost;
        match &self.index {
            None => self.positions.iter().position(is),
            Some((state, index)) => index
                .get(&Self::key_hash(state, currency, cost))?
                .iter()
                .copied()
                .find(|&i| is(&self.positions[i])),
        }
    }

    /// Index the position just pushed, building the index when it is due.
    fn reindex_last(&mut self, currency: &str, cost: Option<&C>) {
        if let Some((state, index)) = &mut self.index {
            let h = Self::key_hash(state, currency, cost);
            index.entry(h).or_default().push(self.positions.len() - 1);
        } else if self.positions.len() > INDEX_AT {
            let state = RandomState::new();
            let mut index: HashMap<u64, Vec<usize>> = HashMap::new();
            for (i, p) in self.positions.iter().enumerate() {
                index
                    .entry(Self::key_hash(&state, &p.currency, p.cost.as_ref()))
                    .or_default()
                    .push(i);
            }
            self.index = Some((state, index));
        }
    }

    /// Drop the removed position `i` from the index and shift those after it.
    fn unindex(&mut self, i: usize, currency: &str, cost: Option<&C>) {
        let Some((state, index)) = &mut self.index else {
            return;
        };
        let h = Self::key_hash(state, currency, cost);
        if let Some(slots) = index.get_mut(&h) {
            slots.retain(|&j| j != i);
            if slots.is_empty() {
                index.remove(&h);
            }
        }
        for slots in index.values_mut() {
            for j in slots.iter_mut().filter(|j| **j > i) {
                *j -= 1;
            }
        }
    }

    /// `add_amount`: returns the position that was there before, if any.
    pub fn add(
        &mut self,
        number: Decimal,
        currency: &str,
        cost: Option<&C>,
    ) -> (Option<Position<C>>, MatchResult) {
        match self.find(currency, cost) {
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
                    self.unindex(i, currency, cost);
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
                self.reindex_last(currency, cost);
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
}

impl Inventory {
    pub fn new() -> Self {
        Self::default()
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

    #[test]
    fn an_indexed_inventory_keeps_dict_order() {
        let mut inv = Inventory::new();
        let n = INDEX_AT as u32 + 4;
        for k in 0..n {
            inv.add(d("1"), "H", Some(&cost(&k.to_string())));
        }
        // Remove a lot in the middle, then match one after it by an equal key.
        inv.add(d("-1"), "H", Some(&cost("3")));
        assert_eq!(
            inv.add(d("1"), "H", Some(&cost("10.00"))).1,
            MatchResult::Augmented
        );
        // A removed key comes back at the end.
        assert_eq!(
            inv.add(d("1"), "H", Some(&cost("3"))).1,
            MatchResult::Created
        );
        let order: Vec<String> = inv
            .iter()
            .map(|p| p.cost.as_ref().unwrap().number.to_string())
            .collect();
        let mut expected: Vec<String> = (0..n).filter(|k| *k != 3).map(|k| k.to_string()).collect();
        expected[9] = "10.00".into();
        expected.push("3".into());
        assert_eq!(order, expected);
        assert_eq!(inv.len(), n as usize);
    }
}
