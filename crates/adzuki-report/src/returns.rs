//! Returns: the portfolio's Modified Dietz return over the period in one currency (docs/reports.md), from two BQL
//! queries, the values and the flows, as beanquery answers them, and the formula over them.

use adzuki_core::{Date, Decimal};
use adzuki_query::Value;
use adzuki_query::compile::compile;
use adzuki_query::exec::{self, Table};
use adzuki_query::render::json_string;

use crate::Filtered;
use crate::cashflow::accounts;
use crate::inventory::Conversion;

/// The queries' pieces: the portfolio's accounts as a pattern, and the balance-sheet roots as one.
fn patterns(f: &Filtered, portfolio: &[String]) -> (String, String) {
    let [a, l, e, ..] = f.ledger.options.root_names();
    (
        format!("^({})(:|$)", portfolio.join("|")),
        format!("^({a}|{l}|{e})(:|$)"),
    )
}

/// `V(T)`'s query: the portfolio's entries before T, at the prices of T's eve, in `x`.
pub fn value_query(p: &str, x: &str, t: Date) -> Option<String> {
    let eve = t.add_days(-1)?;
    Some(format!(
        "SELECT convert(value(sum(position), {eve}), '{x}', {eve}) FROM CLOSE ON {t} WHERE account ~ '{p}'"
    ))
}

/// The flows' query: money moving between the portfolio and the other balance-sheet accounts, in `x` on its day.
pub fn flows_query(p: &str, sheet: &str, x: &str, begin: Date, end: Date) -> String {
    format!(
        "SELECT date, convert(neg(weight), '{x}', date) WHERE has_account('{p}') AND NOT account ~ '{p}' \
         AND account ~ '{sheet}' AND date >= {begin} AND date < {end}"
    )
}

fn run(f: &Filtered, q: &str) -> Result<Table, String> {
    compile(q)
        .map(|plan| exec::run(f.ledger, &plan))
        .map_err(|e| e.message)
}

fn zero() -> Decimal {
    Decimal::new(false, 0, 0)
}

fn days(n: i64) -> Decimal {
    Decimal::new(n < 0, u128::from(n.unsigned_abs()), 0)
}

/// An inventory's number when it is wholly in `x` (nothing is zero), else `None`.
fn in_x(v: &Value, x: &str) -> Option<Decimal> {
    match v {
        Value::Inventory(inv) => inv.iter().try_fold(zero(), |sum, p| {
            (p.currency == x && p.cost.is_none()).then(|| sum + p.number)
        }),
        Value::Null => Some(zero()),
        _ => None,
    }
}

fn number(n: Option<Decimal>) -> String {
    n.map_or_else(|| "null".to_owned(), |n| n.to_string())
}

/// The return as `{currency, begin, end, start_value, end_value, flows, net_flow, return}`; an error without a
/// period, a single currency or portfolio accounts.
pub fn returns(
    f: &Filtered,
    conversion: &Conversion,
    given: Option<&[&str]>,
) -> Result<String, String> {
    let Some(r) = f.range else {
        return Err("a period is needed (--period)".into());
    };
    let x = match conversion {
        Conversion::Currencies(c) if c.len() == 1 => c[0].clone(),
        _ => return Err("--conversion must name one currency".into()),
    };
    let portfolio = accounts(f, given, "portfolio")?;
    let (p, sheet) = patterns(f, &portfolio);
    let value = |t: Date| -> Result<Option<Decimal>, String> {
        let q = value_query(&p, &x, t).ok_or("the period starts on the first day there is")?;
        let t = run(f, &q)?;
        Ok(t.rows.first().map_or(Some(zero()), |row| in_x(&row[0], &x)))
    };
    let (start, end) = (value(r.begin)?, value(r.end)?);
    let span = days(r.end.ordinal() - r.begin.ordinal());

    let mut flows = Vec::new();
    let (mut net, mut weighted) = (Some(zero()), Some(zero()));
    for row in run(f, &flows_query(&p, &sheet, &x, r.begin, r.end))?.rows {
        let (Value::Date(d), amount) = (&row[0], &row[1]) else {
            continue;
        };
        let n = match amount {
            Value::Amount(n, c) if *c == x => Some(*n),
            Value::Null => continue,
            _ => None,
        };
        flows.push(format!("{{\"date\":\"{d}\",\"amount\":{}}}", number(n)));
        let w = days(r.end.ordinal() - d.ordinal()).checked_div(span).ok();
        net = net.zip(n).map(|(s, n)| s + n);
        weighted = weighted.zip(n).zip(w).map(|((s, n), w)| s + n * w);
    }
    let ret = start
        .zip(end)
        .zip(net)
        .zip(weighted)
        .and_then(|(((v0, v1), net), weighted)| {
            let denominator = v0 + weighted;
            if denominator.is_zero() {
                return None;
            }
            ((v1 - v0) - net).checked_div(denominator).ok()
        });
    Ok(format!(
        "{{\"currency\":{},\"begin\":\"{}\",\"end\":\"{}\",\"start_value\":{},\"end_value\":{},\"flows\":[{}],\
         \"net_flow\":{},\"return\":{}}}",
        json_string(&x),
        r.begin,
        r.end,
        number(start),
        number(end),
        flows.join(","),
        number(net),
        number(ret)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::period::{END_OF_YEAR, parse};
    use crate::testing::ledger;

    const LEDGER: &str = "2019-01-01 custom \"adzuki-report\" \"portfolio\" \"Assets:Invest\"\n\
        2019-01-01 open Assets:Invest\n2019-01-01 open Assets:Bank\n2019-01-01 open Equity:Opening\n\
        2019-01-01 open Income:Dividends\n\
        2019-01-01 * \"opening\"\n  Assets:Bank  1000 EUR\n  Equity:Opening\n\
        2019-12-01 * \"in\"\n  Assets:Invest  100 EUR\n  Assets:Bank\n\
        2020-01-11 * \"more in\"\n  Assets:Invest  50 EUR\n  Assets:Bank\n\
        2020-01-20 * \"dividend: return, not flow\"\n  Assets:Invest  10 EUR\n  Income:Dividends\n";

    #[test]
    fn modified_dietz_weighs_each_flow_by_the_days_left() {
        let ledger = ledger(LEDGER);
        let today = Date::new(2020, 6, 1).unwrap();
        let f = Filtered::new(&ledger, Some(parse("2020-01", END_OF_YEAR, today).unwrap()));
        let eur = Conversion::Currencies(vec!["EUR".into()]);
        // (160 − 100 − 50) / (100 + 50 × 21/31)
        assert_eq!(
            returns(&f, &eur, None).unwrap(),
            r#"{"currency":"EUR","begin":"2020-01-01","end":"2020-02-01","start_value":100,"end_value":160,"flows":[{"date":"2020-01-11","amount":50}],"net_flow":50,"return":0.07469879518072289156626506026}"#
        );
    }

    #[test]
    fn it_needs_a_period_and_one_currency() {
        let ledger = ledger(LEDGER);
        let eur = Conversion::Currencies(vec!["EUR".into()]);
        assert!(returns(&Filtered::new(&ledger, None), &eur, None).is_err());
        let today = Date::new(2020, 6, 1).unwrap();
        let f = Filtered::new(&ledger, Some(parse("2020", END_OF_YEAR, today).unwrap()));
        assert!(returns(&f, &Conversion::AtCost, None).is_err());
        let two = Conversion::Currencies(vec!["EUR".into(), "USD".into()]);
        assert!(returns(&f, &two, None).is_err());
    }
}
