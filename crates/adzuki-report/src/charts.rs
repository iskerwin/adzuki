//! Reports over time, as Fava's charts compute them (`fava.core.charts`): the net worth at the end of each interval,
//! and each interval's totals of some accounts.

use std::collections::{BTreeMap, HashMap};

use adzuki_core::data::Kind;
use adzuki_core::{Date, Decimal};

use crate::Filtered;
use crate::inventory::{Balance, Conversion, Totals, add_posting};
use crate::period::{DateRange, END_OF_YEAR, FiscalYearEnd, Interval};
use crate::tree::{Tree, TreeNode, View, is_under, totals_json};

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

/// How many intervals Fava's bars show, and [`interval_trees`] at most.
const LAST: usize = 100;

fn under(accounts: &[&str], a: &str) -> bool {
    accounts.iter().any(|x| is_under(a, x))
}

fn date_json(d: Date) -> String {
    format!("\"{d}\"")
}

/// Assets and Liabilities (transactions not flagged unrealized) on the last day of each interval; `None` where Fava
/// raises.
pub fn net_worth_points(
    f: &Filtered,
    interval: Interval,
    conversion: &Conversion,
) -> Option<Vec<(DateRange, Totals)>> {
    let [assets, liabilities, ..] = f.ledger.options.root_names();
    let roots = [assets, liabilities];
    let mut txns = f.entries.iter().filter_map(|d| match &d.kind {
        Kind::Transaction { flag, postings, .. } if *flag != 'U' => Some((d.date, postings)),
        _ => None,
    });
    let mut next = txns.next();
    let mut inventory = Balance::default();
    let mut points = Vec::new();
    for r in ranges(f, interval)? {
        while let Some((date, postings)) = next
            && date < r.end
        {
            for p in postings.iter().filter(|p| under(&roots, &p.account)) {
                add_posting(&mut inventory, p);
            }
            next = txns.next();
        }
        let day = Some(r.end_inclusive());
        points.push((r, conversion.apply(&inventory, &f.prices, day)));
    }
    Some(points)
}

/// `net_worth`: [`net_worth_points`] as a JSON array of `{date, balance}`; `null` where Fava raises.
pub fn net_worth(f: &Filtered, interval: Interval, conversion: &Conversion) -> String {
    let Some(points) = net_worth_points(f, interval, conversion) else {
        return "null".to_owned();
    };
    let rows: Vec<String> = points
        .iter()
        .map(|(r, balance)| {
            format!(
                "{{\"date\":{},\"balance\":{}}}",
                date_json(r.end_inclusive()),
                totals_json(balance)
            )
        })
        .collect();
    format!("[{}]", rows.join(","))
}

/// The change of each of `groups` groups of accounts in each of the last 100 intervals: `interval_totals`' balance for
/// each. `member` adds the groups an account is in to the list it is given. `None` where Fava raises.
pub fn interval_points(
    f: &Filtered,
    interval: Interval,
    groups: usize,
    member: impl Fn(&str, &mut Vec<usize>),
    conversion: &Conversion,
) -> Option<Vec<(DateRange, Vec<Totals>)>> {
    let mut ranges = ranges(f, interval)?;
    ranges.drain(..ranges.len().saturating_sub(LAST));
    let mut of: HashMap<&str, Vec<usize>> = HashMap::new();
    let points = ranges.into_iter().map(|r| {
        let lo = f.entries.partition_point(|d| d.date < r.begin);
        let hi = f.entries.partition_point(|d| d.date < r.end);
        let mut sums = vec![Balance::default(); groups];
        for d in &f.entries[lo..hi] {
            let Kind::Transaction { postings, .. } = &d.kind else {
                continue;
            };
            for p in postings {
                let into = of.entry(&p.account).or_insert_with(|| {
                    let mut v = Vec::new();
                    member(&p.account, &mut v);
                    v
                });
                for i in into {
                    add_posting(&mut sums[*i], p);
                }
            }
        }
        let day = Some(r.end_inclusive());
        let sums = sums.iter().map(|b| conversion.apply(b, &f.prices, day));
        (r, sums.collect())
    });
    Some(points.collect())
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
    let skip = ranges.len().saturating_sub(LAST);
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

/// `linechart`: the balance of `account` with its subaccounts after each day it changed. A currency there is nothing
/// left of is zero on the day it went, and then missing.
pub fn balance_points(f: &Filtered, account: &str, conversion: &Conversion) -> Vec<(Date, Totals)> {
    let mut points: Vec<(Date, Totals)> = Vec::new();
    let mut held: Vec<String> = Vec::new();
    let mut inventory = Balance::default();
    let mut day = None;
    let mut point = |d: Date, b: &Balance| {
        let mut t = conversion.apply(b, &f.prices, Some(d));
        let now: Vec<String> = t.iter().map(|(c, _)| c.clone()).collect();
        for c in held.iter().filter(|c| !now.contains(c)) {
            t.set(c, Decimal::ZERO);
        }
        held = now;
        points.push((d, t));
    };
    for d in &f.entries {
        let Kind::Transaction { postings, .. } = &d.kind else {
            continue;
        };
        for p in postings.iter().filter(|p| is_under(&p.account, account)) {
            if let Some(last) = day
                && d.date > last
            {
                point(last, &inventory);
            }
            add_posting(&mut inventory, p);
            day = Some(d.date);
        }
    }
    if let Some(last) = day {
        point(last, &inventory);
    }
    points
}

/// `interval_balances` of `account`, in each of the last 100 intervals: what its accounts changed by, or with
/// `accumulate` their balances at the end. `None` where Fava raises.
pub fn interval_trees(
    f: &Filtered,
    interval: Interval,
    account: &str,
    accumulate: bool,
    conversion: &Conversion,
) -> Option<Vec<(DateRange, TreeNode)>> {
    let mut ranges = ranges(f, interval)?;
    ranges.drain(..ranges.len().saturating_sub(LAST));
    // each account's postings are summed in the entries' order, across intervals too: the same sums as from the start
    let mut balances: BTreeMap<String, Balance> = BTreeMap::new();
    let mut next = 0;
    let trees = ranges.into_iter().map(|r| {
        if !accumulate {
            balances.clear();
            next = f.entries.partition_point(|d| d.date < r.begin);
        }
        let end = f.entries.partition_point(|d| d.date < r.end);
        for d in &f.entries[next..end.max(next)] {
            if let Kind::Transaction { postings, .. } = &d.kind {
                for p in postings.iter().filter(|p| is_under(&p.account, account)) {
                    match balances.get_mut(&p.account) {
                        Some(b) => add_posting(b, p),
                        None => {
                            let mut b = Balance::default();
                            add_posting(&mut b, p);
                            balances.insert(p.account.clone(), b);
                        }
                    }
                }
            }
        }
        next = end.max(next);
        let view = View {
            conversion,
            prices: &f.prices,
            date: Some(r.end_inclusive()),
            with_cost: false,
        };
        (r, Tree::of(&balances).subtree(account, &view))
    });
    Some(trees.collect())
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
    use crate::testing::ledger;

    fn net_worth_of(text: &'static str) -> String {
        let ledger = ledger(text);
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
