//! `adzuki report`: reports over a ledger (docs/reports.md), as JSON.

use std::process::ExitCode;

use adzuki_core::Date;
use adzuki_core::data::{Kind, MetaValue};
use adzuki_engine::{FsSource, Parsed, Stage, load};
use adzuki_report::inventory::Conversion;
use adzuki_report::period::{self, END_OF_YEAR, FiscalYearEnd};
use adzuki_report::{Filtered, trial_balance};

pub fn run(
    name: &str,
    ledger: &str,
    period: Option<&str>,
    conversion: &str,
    today: Option<&str>,
) -> ExitCode {
    let today = match today {
        None => Date::today_utc(),
        Some(s) => match date(s) {
            Some(d) => d,
            None => {
                eprintln!("adzuki report: --today {s} is not a date");
                return ExitCode::FAILURE;
            }
        },
    };
    let parsed = load(&crate::absolute(ledger), &FsSource, Stage::Full);
    let range = match period {
        None => None,
        Some(p) => match period::parse(p, fiscal_year_end(&parsed), today) {
            Ok(r) => Some(r),
            Err(e) => {
                eprintln!("adzuki report: --period {p}: {e:?}");
                return ExitCode::FAILURE;
            }
        },
    };
    let filtered = Filtered::new(&parsed, range);
    let conversion = Conversion::parse(conversion);
    match name {
        "trial-balance" => println!("{}", trial_balance(&filtered, &conversion)),
        // the period's range, to check against Fava's parse
        "period" => match range {
            Some(r) => println!("{{\"begin\":\"{}\",\"end\":\"{}\"}}", r.begin, r.end),
            None => println!("null"),
        },
        _ => {
            eprintln!("adzuki report: no report {name}");
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}

fn date(s: &str) -> Option<Date> {
    let mut p = s.splitn(3, '-').map(|x| x.parse::<i64>().ok());
    Date::new(p.next()??, p.next()??, p.next()??)
}

/// Fava's `fiscal-year-end` option (`custom "fava-option" "fiscal-year-end" "MM-DD"`), the last one given; December
/// 31 without one, or when it is invalid.
fn fiscal_year_end(ledger: &Parsed) -> FiscalYearEnd {
    let mut fye = END_OF_YEAR;
    for d in &ledger.directives {
        if let Kind::Custom {
            kind,
            values: Some(v),
        } = &d.kind
            && kind == "fava-option"
            && let [(MetaValue::Str(key), _), (MetaValue::Str(value), _), ..] = v.as_slice()
            && key == "fiscal-year-end"
            && let Some((m, day)) = value.split_once('-')
            && m.len() == 2
            && day.len() == 2
            && let (Ok(m), Ok(day)) = (m.parse(), day.parse())
            && let Some(f) = FiscalYearEnd::new(m, day)
        {
            fye = f;
        }
    }
    fye
}
