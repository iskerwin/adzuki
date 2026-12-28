//! What amounts in several currencies are worth in one of them. One without a price is never taken for another
//! currency's number: it stays in its own.

use adzuki_core::{Date, Decimal};

use crate::inventory::Totals;
use crate::prices::Prices;

/// What an amount is worth in `target` on `date` (at the latest price without one); none without a price by then.
pub fn worth(
    n: Decimal,
    currency: &str,
    target: &str,
    prices: &Prices,
    date: Option<Date>,
) -> Option<Decimal> {
    prices.get(currency, target, date).map(|p| n * p)
}

/// What currencies are worth in the first of them on one day.
pub struct Valuation {
    first: String,
    /// The others, each with its price if it has one.
    others: Vec<(String, Option<Decimal>)>,
}

impl Valuation {
    pub fn new(first: &str, others: &[String], prices: &Prices, date: Option<Date>) -> Self {
        let mut seen = std::collections::HashSet::from([first]);
        let rate = |c: &String| (c.clone(), prices.get(c, first, date));
        Self {
            first: first.to_owned(),
            others: others
                .iter()
                .filter(|c| seen.insert(c.as_str()))
                .map(rate)
                .collect(),
        }
    }

    pub fn first(&self) -> &String {
        &self.first
    }

    /// The others that are valued in the first.
    pub fn priced(&self) -> impl Iterator<Item = &String> {
        let all = self.others.iter();
        all.filter(|(_, rate)| rate.is_some()).map(|(c, _)| c)
    }

    /// The others there is no price for.
    pub fn unpriced(&self) -> impl Iterator<Item = &String> {
        let all = self.others.iter();
        all.filter(|(_, rate)| rate.is_none()).map(|(c, _)| c)
    }

    /// The currencies that stand by themselves: the first, for all there is a price for, and each other without one.
    pub fn apart(&self) -> impl Iterator<Item = &String> {
        std::iter::once(&self.first).chain(self.unpriced())
    }

    /// How much there is in a currency that stands by itself.
    pub fn of(&self, t: &Totals, c: &str) -> Decimal {
        let own = t.get(c).unwrap_or(Decimal::ZERO);
        if c != self.first {
            return own;
        }
        (self.others.iter()).fold(own, |sum, (c, rate)| match (t.get(c), rate) {
            (Some(n), Some(rate)) => sum + n * *rate,
            _ => sum,
        })
    }

    /// The totals with each amount in the currency it stands in.
    pub fn valued(&self, t: &Totals) -> Totals {
        let mut out = Totals::default();
        for c in self.apart() {
            out.add(c, self.of(t, c));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Filtered;
    use crate::inventory::{Balance, Conversion};
    use crate::testing::ledger;
    use adzuki_core::data::Cost;

    const PRICES: &str = "2020-01-10 price USD 7 CNY\n2020-01-10 price CNY 20 JPY\n";

    fn n(x: u128) -> Decimal {
        Decimal::new(false, x, 0)
    }

    fn day(d: i64) -> Option<Date> {
        Date::new(2020, 1, d)
    }

    fn shown(t: &Totals) -> Vec<String> {
        t.iter().map(|(c, x)| format!("{x} {c}")).collect()
    }

    #[test]
    fn an_amount_without_a_price_has_no_worth() {
        let ledger = ledger(PRICES);
        let prices = Filtered::new(&ledger, None).prices;
        let of = |x, c, to, d| worth(n(x), c, to, &prices, day(d));
        assert_eq!(of(50, "USD", "CNY", 10), Some(n(350)));
        // the other way round
        assert_eq!(of(100, "JPY", "CNY", 10), Some(n(5)));
        assert_eq!(of(50, "CNY", "CNY", 1), Some(n(50)));
        // not yet, and never
        assert_eq!(of(50, "USD", "CNY", 9), None);
        assert_eq!(of(50, "EUR", "CNY", 10), None);
        assert_eq!(of(0, "USD", "CNY", 10), Some(n(0)));
    }

    #[test]
    fn each_amount_is_counted_once() {
        let ledger = ledger(PRICES);
        let prices = Filtered::new(&ledger, None).prices;
        let mut t = Totals::default();
        for (c, x) in [("CNY", 10), ("USD", 50), ("EUR", 5)] {
            t.add(&c.to_owned(), n(x));
        }
        let others = ["USD", "EUR", "CNY", "USD"].map(str::to_owned);
        let v = Valuation::new("CNY", &others, &prices, day(10));
        assert_eq!(shown(&v.valued(&t)), ["360 CNY", "5 EUR"]);
        assert!(v.priced().eq(["USD"]) && v.unpriced().eq(["EUR"]));
        let v = Valuation::new("CNY", &others, &prices, day(9));
        assert_eq!(shown(&v.valued(&t)), ["10 CNY", "50 USD", "5 EUR"]);
    }

    /// A lot is taken at its cost first, and only then at the price of the currency it cost.
    #[test]
    fn a_conversion_is_followed_by_the_valuation() {
        let ledger = ledger(PRICES);
        let prices = Filtered::new(&ledger, None).prices;
        let cost = Cost {
            number: n(3),
            currency: "USD".into(),
            date: None,
            label: None,
        };
        let mut b = Balance::default();
        b.add(&("CNY".into(), None), n(10));
        b.add(&("ACME".into(), Some(cost)), n(2));
        b.add(&("EUR".into(), None), n(5));
        let c = Conversion::Together(Box::new(Conversion::AtCost), "CNY".into());
        assert_eq!(shown(&c.apply(&b, &prices, day(10))), ["52 CNY", "5 EUR"]);
        assert_eq!(
            shown(&c.apply(&b, &prices, day(9))),
            ["10 CNY", "6 USD", "5 EUR"]
        );
    }
}
