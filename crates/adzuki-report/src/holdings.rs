//! Holdings: what Assets and Liabilities hold at the end of the period, by account, by commodity and by cost
//! currency, as BQL queries (docs/reports.md); beanquery gives the same tables for the same queries.

use adzuki_query::compile::compile;
use adzuki_query::{exec, render};

use crate::Filtered;

/// The three queries, as docs/reports.md writes them: the period's end closes them (`FROM CLOSE ON`), and market
/// values are taken on its last day; without a period, everything at the latest prices.
pub fn queries(f: &Filtered) -> [(&'static str, String); 3] {
    let [assets, liabilities, ..] = f.ledger.options.root_names();
    let (from, at) = match f.range {
        Some(r) => (
            format!(" FROM CLOSE ON {}", r.end),
            format!(", {}", r.end_inclusive()),
        ),
        None => (String::new(), String::new()),
    };
    let filter = format!("{from} WHERE account ~ '^({assets}|{liabilities})(:|$)'");
    let value = format!("value(sum(position){at}) AS market_value");
    [
        (
            "by_account",
            format!(
                "SELECT account, units(sum(position)) AS units, cost(sum(position)) AS cost, {value}{filter} \
                 GROUP BY account ORDER BY account"
            ),
        ),
        (
            "by_currency",
            format!(
                "SELECT currency, units(sum(position)) AS units, cost(sum(position)) AS cost, {value}{filter} \
                 GROUP BY currency ORDER BY currency"
            ),
        ),
        (
            "by_cost_currency",
            format!(
                "SELECT cost_currency, cost(sum(position)) AS cost, {value}{filter} \
                 GROUP BY cost_currency ORDER BY cost_currency"
            ),
        ),
    ]
}

/// The holdings as a JSON object of the three tables, each as `adzuki query --format json` writes it.
pub fn holdings(f: &Filtered) -> String {
    let tables: Vec<String> = queries(f)
        .iter()
        .map(|(name, q)| format!("\"{name}\":{}", table(f, q)))
        .collect();
    format!("{{{}}}", tables.join(","))
}

/// A query's table as `adzuki query --format json` writes it, or `{"error": message}`.
pub(crate) fn table(f: &Filtered, q: &str) -> String {
    match compile(q) {
        Ok(plan) => render::json(&exec::run(f.ledger, &plan)),
        Err(e) => format!("{{\"error\":{}}}", render::json_string(&e.message)),
    }
}
