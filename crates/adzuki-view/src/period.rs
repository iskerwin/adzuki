//! Periods as a page names them, and the steps of its charts.

use adzuki_core::data::Kind;
use adzuki_report::Filtered;
use adzuki_report::period::{DateRange, Interval};

/// The interval asked for, or one that gives the period a readable number of points.
pub fn chosen_interval(asked: &str, f: &Filtered) -> Interval {
    let days = || {
        let (begin, end) = match f.range {
            Some(r) => (r.begin, r.end),
            None => {
                // an account may have been opened long before it was used
                let mut txns = f
                    .entries
                    .iter()
                    .filter(|d| matches!(d.kind, Kind::Transaction { .. }));
                let first = txns.next()?.date;
                (first, txns.next_back().map_or(first, |d| d.date))
            }
        };
        Some(
            i64::from(end.year) * 372 + i64::from(end.month) * 31 + i64::from(end.day)
                - i64::from(begin.year) * 372
                - i64::from(begin.month) * 31
                - i64::from(begin.day),
        )
    };
    match asked {
        "year" => Interval::Year,
        "quarter" => Interval::Quarter,
        "month" => Interval::Month,
        "week" => Interval::Week,
        "day" => Interval::Day,
        _ => match days().unwrap_or(0) {
            ..=62 => Interval::Day,
            63..=1116 => Interval::Month,
            1117..=4464 => Interval::Quarter,
            _ => Interval::Year,
        },
    }
}

pub fn interval_name(i: Interval) -> &'static str {
    match i {
        Interval::Year | Interval::FiscalYear(_) => "year",
        Interval::Quarter | Interval::FiscalQuarter(_) => "quarter",
        Interval::Month => "month",
        Interval::Week => "week",
        Interval::Day => "day",
    }
}

/// The interval as the time filter writes it; a part of one, or a week, by its days.
pub fn time_of(r: DateRange, i: Interval) -> String {
    let d = r.begin;
    let whole = i.prev(d) == d && i.next(d) == r.end;
    match i {
        Interval::Year if whole => format!("{:04}", d.year),
        Interval::Quarter if whole => format!("{:04}-Q{}", d.year, (d.month - 1) / 3 + 1),
        Interval::Month if whole => format!("{:04}-{:02}", d.year, d.month),
        Interval::Day => d.to_string(),
        _ => format!("{d} - {}", r.end_inclusive()),
    }
}

/// The year, quarter or month `step` after the one `time` names.
pub fn neighbor(time: &str, step: i32) -> Option<String> {
    let number = |s: &str, digits: usize| {
        (s.len() == digits && s.bytes().all(|b| b.is_ascii_digit()))
            .then(|| s.parse::<i32>().ok())?
    };
    let time = time.trim();
    let Some((year, part)) = time.split_once('-') else {
        let y = number(time, 4)? + step;
        return (1..=9999).contains(&y).then(|| format!("{y:04}"));
    };
    let year = number(year, 4)?;
    let (n, count, mark) = match part.strip_prefix(['Q', 'q']) {
        Some(q) => (number(q, 1)?, 4, "Q"),
        None => (number(part, 2)?, 12, ""),
    };
    if !(1..=count).contains(&n) {
        return None;
    }
    let at = year * count + n - 1 + step;
    let (y, n) = (at / count, at % count + 1);
    let n = if mark.is_empty() {
        format!("{n:02}")
    } else {
        format!("Q{n}")
    };
    (1..=9999).contains(&y).then(|| format!("{y:04}-{n}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_period_before_and_after() {
        for (time, before, after) in [
            ("2014", "2013", "2015"),
            ("2014-01", "2013-12", "2014-02"),
            ("2014-Q4", "2014-Q3", "2015-Q1"),
        ] {
            assert_eq!(neighbor(time, -1).as_deref(), Some(before));
            assert_eq!(neighbor(time, 1).as_deref(), Some(after));
        }
        for time in [
            "",
            "month",
            "2014-13",
            "2014-Q5",
            "2014-01-02",
            "9999",
            "2014 - 2015",
        ] {
            assert_eq!(neighbor(time, 1), None, "{time}");
        }
    }
}
