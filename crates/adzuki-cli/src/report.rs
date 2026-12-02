//! `adzuki report`: reports over a ledger (docs/reports.md), as JSON.

use std::process::ExitCode;

use adzuki_core::Date;
use adzuki_core::data::{Kind, MetaValue};
use adzuki_engine::{FsSource, Parsed, Stage, load};
use adzuki_query::render::json_string;
use adzuki_report::inventory::Conversion;
use adzuki_report::period::{self, END_OF_YEAR, FiscalYearEnd};
use adzuki_report::{Filtered, balance_sheet, balances, income_statement, trial_balance};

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
    let mut out = Vec::new();
    for n in name.split(',') {
        let Some(json) = report(n, &filtered, &conversion) else {
            eprintln!("adzuki report: no report {n}");
            return ExitCode::FAILURE;
        };
        out.push((n, json));
    }
    if let [(_, json)] = out.as_slice() {
        println!("{json}");
    } else {
        let items: Vec<String> = out
            .iter()
            .map(|(n, json)| format!("{}:{json}", json_string(n)))
            .collect();
        println!("{{{}}}", items.join(","));
    }
    ExitCode::SUCCESS
}

/// The report `name` as JSON.
fn report(name: &str, f: &Filtered, conversion: &Conversion) -> Option<String> {
    Some(match name {
        "trial-balance" => trial_balance(f, conversion),
        "balances" => balances(f, conversion),
        "balance-sheet" => balance_sheet(f, conversion),
        "income-statement" => income_statement(f, conversion),
        // the period's range, to check against Fava's parse
        "period" => match f.range {
            Some(r) => format!("{{\"begin\":\"{}\",\"end\":\"{}\"}}", r.begin, r.end),
            None => "null".to_owned(),
        },
        _ => return None,
    })
}

fn date(s: &str) -> Option<Date> {
    let mut p = s.splitn(3, '-').map(|x| x.parse::<i64>().ok());
    Date::new(p.next()??, p.next()??, p.next()??)
}

/// Fava's `fiscal-year-end` option (`custom "fava-option" "fiscal-year-end" "MM-DD"`, the key also with `_`), the last
/// valid one; December 31 without one.
fn fiscal_year_end(ledger: &Parsed) -> FiscalYearEnd {
    let mut fye = END_OF_YEAR;
    for d in &ledger.directives {
        if let Kind::Custom {
            kind,
            values: Some(v),
        } = &d.kind
            && kind == "fava-option"
            && let [(MetaValue::Str(key), _), (MetaValue::Str(value), _), ..] = v.as_slice()
            && key.replace('-', "_") == "fiscal_year_end"
            && let Some(f) = parse_fye(value)
        {
            fye = f;
        }
    }
    fye
}

/// `parse_fye_string`: `^\d{2}-\d{2}$`, where `$` also matches before a final newline.
fn parse_fye(value: &str) -> Option<FiscalYearEnd> {
    let value = value.strip_suffix('\n').unwrap_or(value);
    let (m, day) = value.split_once('-')?;
    let two_digits = |s: &str| s.len() == 2 && s.bytes().all(|b| b.is_ascii_digit());
    if !two_digits(m) || !two_digits(day) {
        return None;
    }
    FiscalYearEnd::new(m.parse().ok()?, day.parse().ok()?)
}

#[cfg(test)]
mod tests {
    use super::parse_fye;
    use adzuki_report::period::FiscalYearEnd;

    #[test]
    fn fiscal_year_end_values_as_fava_reads_them() {
        assert_eq!(parse_fye("03-31"), FiscalYearEnd::new(3, 31));
        // `$` matches before a final newline
        assert_eq!(parse_fye("03-31\n"), FiscalYearEnd::new(3, 31));
        assert_eq!(parse_fye("15-31"), FiscalYearEnd::new(15, 31));
        for bad in [
            "3-31",
            "03-31\n\n",
            "13-45",
            "25-01",
            "02-30",
            "03/31",
            "",
            "０３-３１",
        ] {
            assert_eq!(parse_fye(bad), None, "{bad:?}");
        }
    }
}
