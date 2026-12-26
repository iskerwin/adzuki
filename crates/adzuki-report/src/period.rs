//! Periods as Fava's time filter writes them (`fava.util.date_parser`), and its intervals (`fava.util.date`).
//!
//! ```text
//! expression := period ['-' period]
//! period     := atom {'-' refinement}
//! atom       := YEAR | FY | variable | '(' variable ')'
//! variable   := VARIABLE [('+' | '-') NUMBER]
//! refinement := NUMBER | QUARTER | WEEK
//! ```
//!
//! A '-' separates a range only when another period's atom follows it. The variables (`year`, `month-1`, ...) are the
//! periods around `today`, which the caller gives. Only ASCII digits and spaces are read (deviation 19).

use adzuki_core::Date;

/// From `begin` to `end`, exclusive; never empty.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DateRange {
    pub begin: Date,
    pub end: Date,
}

impl DateRange {
    fn new(begin: Date, end: Date) -> Result<Self, PeriodError> {
        if begin >= end {
            return Err(PeriodError::InvalidRange);
        }
        Ok(Self { begin, end })
    }

    /// The last day in the range.
    pub fn end_inclusive(&self) -> Date {
        self.end.add_days(-1).unwrap_or(self.end)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PeriodError {
    /// A character or token where none of its kind can be.
    Unexpected(String),
    /// The text ended early.
    UnexpectedEnd,
    /// Valid syntax for a period that doesn't exist: a 30th of February, week 99, a year past 9999.
    NoSuchPeriod,
    /// A range ending before it begins.
    InvalidRange,
}

/// The last day of a fiscal year (Fava's `fiscal-year-end` option): a month up to 24 for a fiscal year that ends in
/// the next calendar year.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FiscalYearEnd {
    month: i64,
    day: i64,
    month_of_year: i64,
    year_offset: i64,
    start_month: i64,
    start_day: i64,
}

/// The calendar year: December 31.
pub const END_OF_YEAR: FiscalYearEnd = FiscalYearEnd {
    month: 12,
    day: 31,
    month_of_year: 12,
    year_offset: 0,
    start_month: 1,
    start_day: 1,
};

impl FiscalYearEnd {
    /// `None` when Fava rejects it.
    pub fn new(month: i64, day: i64) -> Option<Self> {
        if !(1..=24).contains(&month) {
            return None;
        }
        let month_of_year = (month - 1) % 12 + 1;
        let start = Date::new(2001, month_of_year, day)?.add_days(1)?;
        Some(Self {
            month,
            day,
            month_of_year,
            year_offset: (month - 1) / 12,
            start_month: i64::from(start.month),
            start_day: i64::from(start.day),
        })
    }

    fn wraps(&self) -> bool {
        self.start_month < self.month_of_year
    }

    fn begin_date_for_year(&self, year: i64) -> Option<Date> {
        Date::new(
            year - 1 + i64::from(self.wraps()) + self.year_offset,
            self.start_month,
            self.start_day,
        )
    }
}

/// Fava's intervals.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Interval {
    Year,
    Quarter,
    Month,
    Week,
    Day,
    FiscalYear(FiscalYearEnd),
    /// Only for a fiscal year that starts on the first of a month.
    FiscalQuarter(FiscalYearEnd),
}

const MAX: Date = Date {
    year: 9999,
    month: 12,
    day: 31,
};

fn ymd(y: i64, m: i64, d: i64) -> Option<Date> {
    Date::new(y, m, d)
}

/// `month_offset`: the date `months` later, the same day of the month; `None` when that day doesn't exist.
fn month_offset(d: Date, months: i64) -> Option<Date> {
    let total = i64::from(d.month) - 1 + months;
    ymd(
        i64::from(d.year) + total.div_euclid(12),
        total.rem_euclid(12) + 1,
        i64::from(d.day),
    )
}

impl Interval {
    /// A fiscal quarter interval: only for a fiscal year that starts on the first of a month.
    pub fn fiscal_quarter(fye: FiscalYearEnd) -> Result<Self, PeriodError> {
        if fye.start_day != 1 {
            return Err(PeriodError::NoSuchPeriod);
        }
        Ok(Self::FiscalQuarter(fye))
    }

    /// The start of the interval `d` is in.
    pub fn prev(&self, d: Date) -> Date {
        let (y, m) = (i64::from(d.year), i64::from(d.month));
        match self {
            Self::Year => ymd(y, 1, 1),
            Self::Quarter => ymd(y, (m - 1) / 3 * 3 + 1, 1),
            Self::Month => ymd(y, m, 1),
            Self::Week => d.add_days(-d.weekday()),
            Self::Day => Some(d),
            Self::FiscalYear(fye) => ymd(y, fye.start_month, fye.start_day).and_then(|start| {
                if d < start {
                    ymd(y - 1, fye.start_month, fye.start_day)
                } else {
                    Some(start)
                }
            }),
            Self::FiscalQuarter(fye) => {
                let in_quarter = (m - fye.start_month).rem_euclid(3);
                month_offset(ymd(y, m, 1).unwrap_or(d), -in_quarter)
            }
        }
        .unwrap_or(d)
    }

    /// The start of the next interval; the last date there is when there's none.
    pub fn next(&self, d: Date) -> Date {
        let (y, m) = (i64::from(d.year), i64::from(d.month));
        match self {
            Self::Year => ymd(y + 1, 1, 1),
            Self::Quarter => {
                let n = (m - 1) / 3 * 3 + 3;
                ymd(y + n / 12, n % 12 + 1, 1)
            }
            Self::Month => ymd(y + m / 12, m % 12 + 1, 1),
            Self::Week => d.add_days(7 - d.weekday()),
            Self::Day => d.add_days(1),
            Self::FiscalYear(fye) => ymd(y, fye.start_month, fye.start_day).and_then(|start| {
                if d < start {
                    Some(start)
                } else {
                    ymd(y + 1, fye.start_month, fye.start_day)
                }
            }),
            Self::FiscalQuarter(_) => month_offset(self.prev(d), 3),
        }
        .unwrap_or(MAX)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Variable {
    FiscalYear,
    FiscalQuarter,
    Year,
    Quarter,
    Month,
    Week,
    Day,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Token {
    Fy(i64),
    Year(i64),
    Variable(Variable),
    Quarter(i64),
    Week(i64),
    Number(i64),
    Plus,
    Dash,
    Open,
    Close,
}

/// Fava's lexer: its rules tried in order at each place, case ignored, spaces skipped.
fn tokenize(s: &str) -> Result<Vec<(Token, String)>, PeriodError> {
    // longest keyword first, as Fava orders them
    const KEYWORDS: [(&str, Variable); 7] = [
        ("fiscal_quarter", Variable::FiscalQuarter),
        ("fiscal_year", Variable::FiscalYear),
        ("quarter", Variable::Quarter),
        ("month", Variable::Month),
        ("week", Variable::Week),
        ("year", Variable::Year),
        ("day", Variable::Day),
    ];
    let lower = s.to_ascii_lowercase();
    let b = lower.as_bytes();
    let digits =
        |at: usize, n: usize| at + n <= b.len() && b[at..at + n].iter().all(u8::is_ascii_digit);
    let number = |at: usize, n: usize| lower[at..at + n].parse::<i64>().unwrap_or(0);
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let (token, len) = if b[i..].starts_with(b"fy") && digits(i + 2, 4) {
            (Token::Fy(number(i + 2, 4)), 6)
        } else if digits(i, 4) {
            (Token::Year(number(i, 4)), 4)
        } else if let Some((k, v)) = KEYWORDS
            .iter()
            .find(|(k, _)| b[i..].starts_with(k.as_bytes()))
        {
            (Token::Variable(*v), k.len())
        } else if b[i] == b'q' && i + 1 < b.len() && (b'1'..=b'4').contains(&b[i + 1]) {
            (Token::Quarter(i64::from(b[i + 1] - b'0')), 2)
        } else if b[i] == b'w' && digits(i + 1, 2) {
            (Token::Week(number(i + 1, 2)), 3)
        } else if b[i].is_ascii_digit() {
            let n = (1..=3).rev().find(|&n| digits(i, n)).unwrap_or(1);
            (Token::Number(number(i, n)), n)
        } else {
            match b[i] {
                b'+' => (Token::Plus, 1),
                b'-' => (Token::Dash, 1),
                b'(' => (Token::Open, 1),
                b')' => (Token::Close, 1),
                b' ' | b'\t' | b'\n' | b'\r' | b'\x0b' | b'\x0c' => {
                    i += 1;
                    continue;
                }
                _ => {
                    let c = s[i..].chars().next().unwrap_or(' ');
                    return Err(PeriodError::Unexpected(c.to_string()));
                }
            }
        };
        out.push((token, s[i..i + len].to_owned()));
        i += len;
    }
    Ok(out)
}

/// A period that a refinement may narrow: a year to a month, quarter or week; a month to a day; a fiscal year to a
/// fiscal quarter.
#[derive(Clone, Copy, Debug)]
enum Period {
    Plain(Date, Interval),
    Year(i64),
    Month(Date),
    FiscalYear(Date, FiscalYearEnd),
}

impl Period {
    fn range(self) -> Result<DateRange, PeriodError> {
        let (begin, interval) = match self {
            Self::Plain(d, i) => (d, i),
            Self::Year(y) => (
                ymd(y, 1, 1).ok_or(PeriodError::NoSuchPeriod)?,
                Interval::Year,
            ),
            Self::Month(d) => (d, Interval::Month),
            Self::FiscalYear(d, fye) => (d, Interval::FiscalYear(fye)),
        };
        DateRange::new(begin, interval.next(begin))
    }

    fn refine(self, token: &(Token, String)) -> Result<Self, PeriodError> {
        let none = PeriodError::NoSuchPeriod;
        match (self, &token.0) {
            (Self::Year(y), Token::Number(m)) => Ok(Self::Month(ymd(y, *m, 1).ok_or(none)?)),
            (Self::Year(y), Token::Quarter(q)) => Ok(Self::Plain(
                ymd(y, (q - 1) * 3 + 1, 1).ok_or(none)?,
                Interval::Quarter,
            )),
            (Self::Year(y), Token::Week(w)) => {
                Ok(Self::Plain(iso_week(y, *w).ok_or(none)?, Interval::Week))
            }
            (Self::Month(d), Token::Number(day)) => Ok(Self::Plain(
                ymd(i64::from(d.year), i64::from(d.month), *day).ok_or(none)?,
                Interval::Day,
            )),
            (Self::FiscalYear(d, fye), Token::Quarter(q)) => {
                let interval = Interval::fiscal_quarter(fye)?;
                Ok(Self::Plain(
                    month_offset(d, (q - 1) * 3).ok_or(none)?,
                    interval,
                ))
            }
            _ => Err(PeriodError::Unexpected(token.1.clone())),
        }
    }
}

/// `date.fromisocalendar(year, week, 1)`: the Monday of an ISO week.
fn iso_week(year: i64, week: i64) -> Option<Date> {
    let jan4 = ymd(year, 1, 4)?;
    let jan1 = ymd(year, 1, 1)?;
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let weeks = if jan1.weekday() == 3 || (leap && jan1.weekday() == 2) {
        53
    } else {
        52
    };
    if !(1..=weeks).contains(&week) {
        return None;
    }
    jan4.add_days(-jan4.weekday() + 7 * (week - 1))
}

struct Parser {
    tokens: Vec<(Token, String)>,
    at: usize,
    fye: FiscalYearEnd,
    today: Date,
}

impl Parser {
    fn peek(&self, offset: usize) -> Option<&Token> {
        self.tokens.get(self.at + offset).map(|t| &t.0)
    }

    fn advance(&mut self) -> Result<(Token, String), PeriodError> {
        let t = self
            .tokens
            .get(self.at)
            .cloned()
            .ok_or(PeriodError::UnexpectedEnd)?;
        self.at += 1;
        Ok(t)
    }

    fn at_separator(&self) -> bool {
        matches!(self.peek(0), Some(Token::Dash))
            && matches!(
                self.peek(1),
                Some(Token::Fy(_) | Token::Open | Token::Variable(_) | Token::Year(_))
            )
    }

    fn parse(&mut self) -> Result<DateRange, PeriodError> {
        let mut range = self.period()?.range()?;
        if self.at_separator() {
            self.advance()?;
            let end = self.period()?.range()?.end;
            range = DateRange::new(range.begin, end)?;
        }
        if let Some((_, text)) = self.tokens.get(self.at) {
            return Err(PeriodError::Unexpected(text.clone()));
        }
        Ok(range)
    }

    fn period(&mut self) -> Result<Period, PeriodError> {
        let token = self.advance()?;
        let mut period = match token.0 {
            Token::Year(y) => Period::Year(y),
            Token::Fy(y) => Period::FiscalYear(
                self.fye
                    .begin_date_for_year(y)
                    .ok_or(PeriodError::NoSuchPeriod)?,
                self.fye,
            ),
            Token::Variable(v) => self.variable(v)?,
            Token::Open => {
                let t = self.advance()?;
                let Token::Variable(v) = t.0 else {
                    return Err(PeriodError::Unexpected(t.1));
                };
                let p = self.variable(v)?;
                let t = self.advance()?;
                if t.0 != Token::Close {
                    return Err(PeriodError::Unexpected(t.1));
                }
                p
            }
            _ => return Err(PeriodError::Unexpected(token.1)),
        };
        while matches!(self.peek(0), Some(Token::Dash)) && !self.at_separator() {
            self.advance()?;
            let t = self.advance()?;
            period = period.refine(&t)?;
        }
        Ok(period)
    }

    fn variable(&mut self, v: Variable) -> Result<Period, PeriodError> {
        let mut offset = 0;
        if matches!(self.peek(0), Some(Token::Dash | Token::Plus))
            && matches!(self.peek(1), Some(Token::Number(_)))
        {
            let sign = self.advance()?;
            let Token::Number(n) = self.advance()?.0 else {
                unreachable!("checked above")
            };
            offset = if sign.0 == Token::Plus { n } else { -n };
        }
        let none = PeriodError::NoSuchPeriod;
        let today = self.today;
        let fye = self.fye;
        Ok(match v {
            Variable::FiscalYear => {
                let cur = Interval::FiscalYear(fye).prev(today);
                let begin = ymd(
                    i64::from(cur.year) + offset,
                    i64::from(cur.month),
                    i64::from(cur.day),
                )
                .ok_or(none)?;
                Period::FiscalYear(begin, fye)
            }
            Variable::FiscalQuarter => {
                let interval = Interval::fiscal_quarter(fye)?;
                Period::Plain(
                    month_offset(interval.prev(today), offset * 3).ok_or(none)?,
                    interval,
                )
            }
            Variable::Year => Period::Year(i64::from(today.year) + offset),
            Variable::Quarter => Period::Plain(
                month_offset(Interval::Quarter.prev(today), offset * 3).ok_or(none)?,
                Interval::Quarter,
            ),
            Variable::Month => {
                Period::Month(month_offset(Interval::Month.prev(today), offset).ok_or(none)?)
            }
            Variable::Week => Period::Plain(
                Interval::Week
                    .prev(today)
                    .add_days(offset * 7)
                    .ok_or(none)?,
                Interval::Week,
            ),
            Variable::Day => Period::Plain(today.add_days(offset).ok_or(none)?, Interval::Day),
        })
    }
}

/// The date range a time filter's text denotes, with the variables taken around `today`.
pub fn parse(text: &str, fye: FiscalYearEnd, today: Date) -> Result<DateRange, PeriodError> {
    Parser {
        tokens: tokenize(text)?,
        at: 0,
        fye,
        today,
    }
    .parse()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> Date {
        let p: Vec<i64> = s.split('-').map(|x| x.parse().unwrap()).collect();
        Date::new(p[0], p[1], p[2]).unwrap()
    }

    fn range(s: &str) -> (String, String) {
        let r = parse(s, END_OF_YEAR, d("2026-12-02")).unwrap_or_else(|e| panic!("{s}: {e:?}"));
        (r.begin.to_string(), r.end.to_string())
    }

    #[test]
    fn calendar_periods() {
        assert_eq!(range("2014"), ("2014-01-01".into(), "2015-01-01".into()));
        assert_eq!(range("2014-03"), ("2014-03-01".into(), "2014-04-01".into()));
        assert_eq!(
            range("2014-03-04"),
            ("2014-03-04".into(), "2014-03-05".into())
        );
        assert_eq!(range("2014-Q2"), ("2014-04-01".into(), "2014-07-01".into()));
        assert_eq!(
            range("2014-W01"),
            ("2013-12-30".into(), "2014-01-06".into())
        );
        assert_eq!(
            range("2014 - 2015"),
            ("2014-01-01".into(), "2016-01-01".into())
        );
        assert_eq!(
            range("2014-03-04 - 2015-01-01"),
            ("2014-03-04".into(), "2015-01-02".into())
        );
    }

    #[test]
    fn variables_around_today() {
        assert_eq!(range("year"), ("2026-01-01".into(), "2027-01-01".into()));
        assert_eq!(range("month-1"), ("2026-11-01".into(), "2026-12-01".into()));
        assert_eq!(
            range("(month)-10"),
            ("2026-12-10".into(), "2026-12-11".into())
        );
        assert_eq!(range("week"), ("2026-11-30".into(), "2026-12-07".into()));
    }

    #[test]
    fn fiscal_years() {
        let fye = FiscalYearEnd::new(3, 31).unwrap();
        let r = parse("FY2014", fye, d("2026-12-02")).unwrap();
        assert_eq!(
            (r.begin.to_string(), r.end.to_string()),
            ("2013-04-01".into(), "2014-04-01".into())
        );
        let r = parse("FY2014-Q2", fye, d("2026-12-02")).unwrap();
        assert_eq!(
            (r.begin.to_string(), r.end.to_string()),
            ("2013-07-01".into(), "2013-10-01".into())
        );
    }

    #[test]
    fn errors() {
        let p = |s| parse(s, END_OF_YEAR, d("2026-12-02"));
        assert_eq!(p("2014-02-30"), Err(PeriodError::NoSuchPeriod));
        assert_eq!(p("2015 - 2014"), Err(PeriodError::InvalidRange));
        assert_eq!(p("2014 to 2015"), Err(PeriodError::Unexpected("t".into())));
        assert_eq!(p(""), Err(PeriodError::UnexpectedEnd));
    }

    /// Deviation 19: Python's `\d` and `\s` take any Unicode digit and space; only ASCII ones are read here.
    #[test]
    fn non_ascii_digits_and_spaces_are_rejected() {
        let p = |s| parse(s, END_OF_YEAR, d("2026-12-02"));
        assert_eq!(p("２０１４"), Err(PeriodError::Unexpected("２".into())));
        assert_eq!(
            p("2014\u{a0}-\u{a0}2015"),
            Err(PeriodError::Unexpected("\u{a0}".into()))
        );
    }
}
