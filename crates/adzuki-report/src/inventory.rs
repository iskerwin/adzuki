//! Balances as Fava keeps them (`fava.core.inventory`): numbers summed by currency and cost, without booking, a sum of
//! zero dropped; and Fava's conversions of them (`fava.core.conversion`).

use std::borrow::Borrow;
use std::collections::HashMap;
use std::hash::Hash;

use adzuki_core::data::{Cost, Maybe, Posting, PostingCost};
use adzuki_core::{Date, Decimal};

use crate::prices::Prices;
use crate::valuation::worth;

/// Numbers by key, in the order Python's dict keeps them: by when each key was added, a key removed and added again
/// last. Fava sums and converts in that order, and with Python's 28-digit rounding the order shows in the last digit.
#[derive(Clone, Debug)]
pub struct Counter<K> {
    slots: Vec<Option<(K, Decimal)>>,
    index: HashMap<K, usize>,
}

impl<K> Default for Counter<K> {
    fn default() -> Self {
        Self {
            slots: Vec::new(),
            index: HashMap::new(),
        }
    }
}

impl<K: Hash + Eq + Clone> Counter<K> {
    /// `number + self.get(key, 0)`, so a new number is added to zero too; a sum of zero removes the key.
    pub fn add(&mut self, key: &K, number: Decimal) {
        match self.index.get(key) {
            Some(&i) => {
                let slot = &mut self.slots[i];
                let Some((_, held)) = slot else {
                    unreachable!("an indexed slot is filled")
                };
                let sum = number + *held;
                if sum.is_zero() {
                    *slot = None;
                    self.index.remove(key);
                } else {
                    *held = sum;
                }
            }
            None => {
                let sum = number + Decimal::new(false, 0, 0);
                if !sum.is_zero() {
                    self.index.insert(key.clone(), self.slots.len());
                    self.slots.push(Some((key.clone(), sum)));
                }
            }
        }
    }

    /// `counter[key] = number`, as a dict built from pairs: the number as it is, last when the key is new.
    pub fn set(&mut self, key: &K, number: Decimal) {
        match self.index.get(key) {
            Some(&i) => self.slots[i] = Some((key.clone(), number)),
            None => {
                self.index.insert(key.clone(), self.slots.len());
                self.slots.push(Some((key.clone(), number)));
            }
        }
    }

    /// Each of `other`'s numbers added, in its order; into an empty counter, copied as they are (`dict.update`).
    pub fn add_counter(&mut self, other: &Self) {
        if self.is_empty() {
            *self = other.clone();
            return;
        }
        for (k, n) in other.iter() {
            self.add(k, *n);
        }
    }

    /// `-counter`: each number negated, in the same order.
    pub fn neg(&self) -> Self {
        let mut out = self.clone();
        for (_, n) in out.slots.iter_mut().flatten() {
            *n = -*n;
        }
        out
    }

    /// The key's number, if there is one.
    pub fn get<Q: Hash + Eq + ?Sized>(&self, key: &Q) -> Option<Decimal>
    where
        K: Borrow<Q>,
    {
        let slot = self.slots[*self.index.get(key)?].as_ref();
        slot.map(|(_, n)| *n)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&K, &Decimal)> {
        self.slots.iter().flatten().map(|(k, n)| (k, n))
    }

    pub fn is_empty(&self) -> bool {
        self.index.is_empty()
    }
}

/// `CounterInventory`: by currency and cost.
pub type Balance = Counter<(String, Option<Cost>)>;

/// Adds a posting's units under its cost, if it has them.
pub fn add_posting(b: &mut Balance, p: &Posting) {
    if let Some(u) = &p.units
        && let (Maybe::Some(n), Maybe::Some(c)) = (&u.number, &u.currency)
    {
        let cost = match &p.cost {
            Some(PostingCost::Cost(c)) => Some(c.clone()),
            _ => None,
        };
        b.add(&(c.clone(), cost), *n);
    }
}

/// `SimpleCounterInventory`: by currency.
pub type Totals = Counter<String>;

/// How a balance is shown (Fava's `conversion`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Conversion {
    /// A lot by its cost.
    AtCost,
    /// A lot by the price of its cost currency on the day, else at cost.
    AtValue,
    Units,
    /// Each position converted to the first currency, then the result to the next, and so on.
    Currencies(Vec<String>),
    /// Another conversion's result, then what has a price in the currency valued in it: not one of Fava's.
    Together(Box<Conversion>, String),
}

impl Conversion {
    /// `conversion_from_str`.
    pub fn parse(s: &str) -> Self {
        match s {
            "at_cost" => Self::AtCost,
            "at_value" => Self::AtValue,
            "units" => Self::Units,
            _ => Self::Currencies(s.split(',').map(str::to_owned).collect()),
        }
    }

    pub fn apply(&self, b: &Balance, prices: &Prices, date: Option<Date>) -> Totals {
        let mut out = Totals::default();
        match self {
            Self::AtCost => {
                for ((currency, cost), n) in b.iter() {
                    match cost {
                        Some(c) => out.add(&c.currency, c.number * *n),
                        None => out.add(currency, *n),
                    }
                }
            }
            Self::AtValue => {
                for ((currency, cost), n) in b.iter() {
                    match cost {
                        Some(c) => match prices.get(currency, &c.currency, date) {
                            Some(p) => out.add(&c.currency, *n * p),
                            None => out.add(&c.currency, *n * c.number),
                        },
                        None => out.add(currency, *n),
                    }
                }
            }
            Self::Units => {
                for ((currency, _), n) in b.iter() {
                    out.add(currency, *n);
                }
            }
            Self::Currencies(targets) => {
                let Some((first, rest)) = targets.split_first() else {
                    return out;
                };
                for ((currency, cost), n) in b.iter() {
                    let (c, x) = convert(currency, cost.as_ref(), *n, first, prices, date);
                    out.add(&c, x);
                }
                for target in rest {
                    let mut next = Totals::default();
                    for (currency, n) in out.iter() {
                        let (c, x) = convert(currency, None, *n, target, prices, date);
                        next.add(&c, x);
                    }
                    out = next;
                }
            }
            Self::Together(own, target) => {
                for (currency, n) in own.apply(b, prices, date).iter() {
                    let (c, x) = convert(currency, None, *n, target, prices, date);
                    out.add(&c, x);
                }
            }
        }
        out
    }
}

/// `convert_position`: directly by a price to `target`, else through the cost currency, else unchanged.
fn convert(
    currency: &str,
    cost: Option<&Cost>,
    n: Decimal,
    target: &str,
    prices: &Prices,
    date: Option<Date>,
) -> (String, Decimal) {
    if let Some(x) = worth(n, currency, target, prices, date) {
        return (target.to_owned(), x);
    }
    if let Some(c) = cost
        && c.currency != target
        && let Some(r1) = prices.get(currency, &c.currency, date)
        && let Some(r2) = prices.get(&c.currency, target, date)
    {
        return (target.to_owned(), n * r1 * r2);
    }
    (currency.to_owned(), n)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(neg: bool, coef: u128, exp: i32) -> Decimal {
        Decimal::new(neg, coef, exp)
    }

    fn lot(currency: &str) -> (String, Option<Cost>) {
        let cost = Cost {
            number: n(false, 1, 0),
            currency: "USD".into(),
            date: None,
            label: None,
        };
        (currency.into(), Some(cost))
    }

    /// Python adds a new number to `Decimal(0)`, which sets a positive exponent to 0: `1E+2` is kept as `100`.
    #[test]
    fn a_new_number_is_added_to_zero() {
        let mut t = Totals::default();
        t.add(&"USD".to_owned(), n(false, 1, 2));
        let got: Vec<String> = t.iter().map(|(_, x)| x.to_string()).collect();
        assert_eq!(got, ["100"]);
    }

    /// `add_inventory` into an empty inventory copies the numbers as they are (`dict.update`).
    #[test]
    fn a_counter_added_to_an_empty_one_is_copied() {
        // as a conversion's totals can hold it: `1E+2` reduced from a lot, not added to zero
        let mut a = Totals::default();
        a.index.insert("USD".to_owned(), 0);
        a.slots.push(Some(("USD".to_owned(), n(false, 1, 2))));
        let mut b = Totals::default();
        b.add_counter(&a);
        let got: Vec<String> = b.iter().map(|(_, x)| x.to_string()).collect();
        assert_eq!(got, ["1E+2"]);
        // into a non-empty one, each number is added
        b.add_counter(&a);
        let got: Vec<String> = b.iter().map(|(_, x)| x.to_string()).collect();
        assert_eq!(got, ["2E+2"]);
    }

    #[test]
    fn a_key_added_again_goes_last() {
        let mut t = Totals::default();
        for (k, x) in [("A", 1), ("B", 2), ("C", 3)] {
            t.add(&k.to_owned(), n(false, x, 0));
        }
        t.add(&"A".to_owned(), n(true, 1, 0));
        t.add(&"A".to_owned(), n(false, 5, 0));
        t.add(&"B".to_owned(), n(false, 1, 0));
        let keys: Vec<&str> = t.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, ["B", "C", "A"]);
    }

    /// 1 + 1E-28 rounds to 1 in 28 digits, so the order of a reduction decides whether 1E-28 survives.
    #[test]
    fn conversions_sum_in_insertion_order() {
        let tiny = n(false, 1, -28);
        let one = n(false, 1, 0);
        let mut b = Balance::default();
        b.add(&("USD".into(), None), one);
        b.add(&lot("A"), tiny);
        b.add(&lot("B"), -one);
        assert!(
            Conversion::AtCost
                .apply(&b, &Prices::default(), None)
                .is_empty()
        );

        let mut b = Balance::default();
        b.add(&("USD".into(), None), one);
        b.add(&lot("B"), -one);
        b.add(&lot("A"), tiny);
        let t = Conversion::AtCost.apply(&b, &Prices::default(), None);
        let got: Vec<String> = t.iter().map(|(k, x)| format!("{k} {x}")).collect();
        assert_eq!(got, ["USD 1E-28"]);
    }
}
