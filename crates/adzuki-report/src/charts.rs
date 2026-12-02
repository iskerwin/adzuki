//! Reports over time, as Fava's charts compute them (`fava.core.charts`): the net worth at the end of each interval,
//! and each interval's totals of some accounts.

use adzuki_core::Date;
use adzuki_core::data::{Kind, Maybe, Posting, PostingCost};

use crate::Filtered;
use crate::inventory::{Balance, Conversion};
use crate::period::{DateRange, END_OF_YEAR, FiscalYearEnd, Interval};
use crate::tree::totals_json;

/// `get_interval`: an interval's name, any case; the fiscal ones only with a fiscal year other than the calendar's,
/// and fiscal quarters only for a fiscal year that starts on the first of a month.
pub fn interval(name: &str, fye: FiscalYearEnd) -> Option<Interval> {
    Some(match name.to_lowercase().as_str() {
        "year" | "yearly" => Interval::Year,
        "quarter" | "quarterly" => Interval::Quarter,
        "month" | "monthly" => Interval::Month,
        "week" | "weekly" => Interval::Week,
        "day" | "daily" => Interval::Day,
        _ if fye == END_OF_YEAR => return None,
        "fiscal_year" => Interval::FiscalYear(fye),
        "fiscal_quarter" => Interval::fiscal_quarter(fye).ok()?,
        _ => return None,
    })
}

/// `FilteredLedger.interval_ranges`: the period's own range cut at each interval's start; without a period, the
/// intervals from the first transaction's to the one after the last transaction or price, whole. `None` where Fava
/// raises: the last of those is on 9999-12-31, and the day after it overflows (deviation 20).
pub(crate) fn ranges(f: &Filtered, interval: Interval) -> Option<Vec<DateRange>> {
    let (first, last, complete) = match f.range {
        Some(r) => (r.begin, r.end, false),
        None => {
            let txn = |k: &Kind| matches!(k, Kind::Transaction { .. });
            let Some(first) = f.entries.iter().find(|d| txn(&d.kind)) else {
                return Some(Vec::new());
            };
            let Some(last) = f
                .entries
                .iter()
                .rev()
                .find(|d| txn(&d.kind) || matches!(d.kind, Kind::Price { .. }))
            else {
                return Some(Vec::new());
            };
            (first.date, last.date.add_days(1)?, true)
        }
    };
    // interval_ends, paired
    let mut ends = Vec::new();
    let mut current = if complete {
        interval.prev(first)
    } else {
        first
    };
    while current < last {
        ends.push(current);
        current = interval.next(current);
    }
    ends.push(if complete { current } else { last });
    Some(
        ends.windows(2)
            .map(|w| DateRange {
                begin: w[0],
                end: w[1],
            })
            .collect(),
    )
}

fn add_posting(b: &mut Balance, p: &Posting) {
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

fn under(accounts: &[&str], a: &str) -> bool {
    accounts.iter().any(|x| {
        a == *x || (a.len() > x.len() && a.starts_with(x) && a.as_bytes()[x.len()] == b':')
    })
}

fn date_json(d: Date) -> String {
    format!("\"{d}\"")
}

/// `net_worth`: Assets and Liabilities (transactions not flagged unrealized) at the end of each interval, as a JSON
/// array of `{date, balance}`; `null` where Fava raises.
pub fn net_worth(f: &Filtered, interval: Interval, conversion: &Conversion) -> String {
    let Some(ranges) = ranges(f, interval) else {
        return "null".to_owned();
    };
    let [assets, liabilities, ..] = f.ledger.options.root_names();
    let roots = [assets, liabilities];
    let mut txns = f.entries.iter().filter_map(|d| match &d.kind {
        Kind::Transaction { flag, postings, .. } if *flag != 'U' => Some((d.date, postings)),
        _ => None,
    });
    let mut next = txns.next();
    let mut inventory = Balance::default();
    let mut rows = Vec::new();
    for r in ranges {
        while let Some((date, postings)) = next
            && date < r.end
        {
            for p in postings.iter().filter(|p| under(&roots, &p.account)) {
                add_posting(&mut inventory, p);
            }
            next = txns.next();
        }
        let day = r.end_inclusive();
        rows.push(format!(
            "{{\"date\":{},\"balance\":{}}}",
            date_json(day),
            totals_json(&conversion.apply(&inventory, &f.prices, Some(day)))
        ));
    }
    format!("[{}]", rows.join(","))
}

/// `interval_totals`: for each of the last 100 intervals, the change of `accounts` (with their subaccounts) in it,
/// in total and by account, with the budgets of a single account's subtree, as a JSON array of
/// `{date, balance, account_balances, budgets}`; `null` where Fava raises.
pub fn interval_totals(
    f: &Filtered,
    interval: Interval,
    names: &[&str],
    conversion: &Conversion,
) -> String {
    let Some(ranges) = ranges(f, interval) else {
        return "null".to_owned();
    };
    let skip = ranges.len().saturating_sub(100);
    let mut rows = Vec::new();
    for r in &ranges[skip..] {
        let lo = f.entries.partition_point(|d| d.date < r.begin);
        let hi = f.entries.partition_point(|d| d.date < r.end);
        let mut total = Balance::default();
        let mut by_account: Vec<(String, Balance)> = Vec::new();
        for d in &f.entries[lo..hi] {
            let Kind::Transaction { postings, .. } = &d.kind else {
                continue;
            };
            for p in postings.iter().filter(|p| under(names, &p.account)) {
                let i = match by_account.iter().position(|(a, _)| *a == p.account) {
                    Some(i) => i,
                    None => {
                        by_account.push((p.account.clone(), Balance::default()));
                        by_account.len() - 1
                    }
                };
                add_posting(&mut by_account[i].1, p);
                add_posting(&mut total, p);
            }
        }
        let day = r.end_inclusive();
        let at = |b: &Balance| totals_json(&conversion.apply(b, &f.prices, Some(day)));
        let mut accounts: Vec<String> = by_account
            .iter()
            .map(|(a, b)| format!("{}:{}", adzuki_query::render::json_string(a), at(b)))
            .collect();
        accounts.sort();
        // Fava's budgets: the children budgets of a single account, none for several
        let budgets = match names {
            [one] => f.budgets.children_json(one, r.begin, r.end),
            _ => "{}".to_owned(),
        };
        rows.push(format!(
            "{{\"date\":{},\"balance\":{},\"account_balances\":{{{}}},\"budgets\":{budgets}}}",
            date_json(day),
            at(&total),
            accounts.join(",")
        ));
    }
    format!("[{}]", rows.join(","))
}

/// Budgets for each interval: each budgeted account's own budget and its subtree's, as a JSON array of
/// `{begin, end, accounts: {account: {budget, budget_children}}}`; `null` where Fava raises.
pub fn budgets(f: &Filtered, interval: Interval) -> String {
    let Some(ranges) = ranges(f, interval) else {
        return "null".to_owned();
    };
    let accounts = f.budgets.accounts();
    let rows: Vec<String> = ranges
        .iter()
        .map(|r| {
            let items: Vec<String> = accounts
                .iter()
                .map(|a| {
                    format!(
                        "{}:{}",
                        adzuki_query::render::json_string(a),
                        f.budgets.json(a, r.begin, r.end)
                    )
                })
                .collect();
            format!(
                "{{\"begin\":{},\"end\":{},\"accounts\":{{{}}}}}",
                date_json(r.begin),
                date_json(r.end),
                items.join(",")
            )
        })
        .collect();
    format!("[{}]", rows.join(","))
}

#[cfg(test)]
mod tests {
    use super::*;
    use adzuki_engine::{FileSource, SourceError, Stage, load};

    struct One(&'static str);

    impl FileSource for One {
        fn read(&self, _: &str) -> Result<String, SourceError> {
            Ok(self.0.to_owned())
        }
        fn glob(&self, pattern: &str) -> Result<Vec<String>, SourceError> {
            Ok(vec![pattern.to_owned()])
        }
        fn exists(&self, _: &str) -> bool {
            false
        }
        fn walk(&self, _: &str) -> Result<Vec<adzuki_engine::WalkDir>, SourceError> {
            Ok(Vec::new())
        }
    }

    fn net_worth_of(text: &'static str) -> String {
        let ledger = load("/l.bean", &One(text), Stage::Full);
        let f = Filtered::new(&ledger, None);
        net_worth(&f, Interval::Year, &Conversion::Units)
    }

    #[test]
    fn net_worth_by_year() {
        let text = "2020-01-01 open Assets:A\n2020-01-01 open Equity:B\n\
                    2020-03-01 * \"x\"\n  Assets:A  5 EUR\n  Equity:B\n\
                    2021-02-01 U \"unrealized\"\n  Assets:A  1 EUR\n  Equity:B\n";
        assert_eq!(
            net_worth_of(text),
            r#"[{"date":"2020-12-31","balance":{"EUR":5}},{"date":"2021-12-31","balance":{"EUR":5}}]"#
        );
    }

    /// Deviation 20: Fava raises `OverflowError` for the day after 9999-12-31.
    #[test]
    fn an_entry_on_the_last_day_gives_no_intervals() {
        let text = "2020-01-01 open Assets:A\n2020-01-01 open Equity:B\n\
                    2020-03-01 * \"x\"\n  Assets:A  5 EUR\n  Equity:B\n\
                    9999-12-31 price EUR 1.1 USD\n";
        assert_eq!(net_worth_of(text), "null");
    }
}
