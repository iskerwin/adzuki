//! Capital gains: what the period's sales realized, per selling posting `-units × (price − cost)`, by account,
//! commodity and cost currency, as a BQL query (docs/reports.md); beanquery gives the same table for it.

use crate::Filtered;
use crate::holdings::table;

/// The query, the period's days as `date >= BEGIN AND date < END`.
pub fn query(f: &Filtered) -> String {
    let period = f
        .range
        .map(|r| format!(" AND date >= {} AND date < {}", r.begin, r.end))
        .unwrap_or_default();
    format!(
        "SELECT account, currency, cost_currency, sum(neg(number) * (number(price) - cost_number)) AS gain \
         WHERE number < 0 AND cost_number IS NOT NULL AND price IS NOT NULL AND currency(price) = cost_currency{period} \
         GROUP BY account, currency, cost_currency ORDER BY account, currency, cost_currency"
    )
}

/// The gains as `adzuki query --format json` writes the query's table.
pub fn capital_gains(f: &Filtered) -> String {
    table(f, &query(f))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::period::{END_OF_YEAR, parse};
    use crate::testing::ledger;
    use adzuki_core::data::Date;

    #[test]
    fn the_period_is_its_days() {
        let ledger = ledger("2020-01-01 open Assets:A\n");
        let today = Date::new(2020, 6, 1).unwrap();
        let f = Filtered::new(&ledger, Some(parse("2020-03", END_OF_YEAR, today).unwrap()));
        assert!(query(&f).contains("AND date >= 2020-03-01 AND date < 2020-04-01 GROUP BY"));
        assert!(!query(&Filtered::new(&ledger, None)).contains("date"));
    }
}
