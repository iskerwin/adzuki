//! `adzuki report`: reports over a ledger (docs/reports.md), as JSON.

use std::process::ExitCode;

use adzuki_core::Date;
use adzuki_engine::{FsSource, Stage, load};
use adzuki_query::render::json_string;
use adzuki_report::inventory::Conversion;
use adzuki_report::options::FavaOptions;
use adzuki_report::period;
use adzuki_report::{
    Filtered, account_journal, balance_sheet, balances, income_statement, trial_balance,
};

pub fn run(
    name: &str,
    ledger: &str,
    period: Option<&str>,
    conversion: &str,
    today: Option<&str>,
    account: Option<&str>,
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
        Some(p) => match period::parse(
            p,
            FavaOptions::new(parsed.directives.iter().map(|d| &**d)).fiscal_year_end,
            today,
        ) {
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
        let Some(json) = report(n, &filtered, &conversion, account) else {
            eprintln!("adzuki report: no report {n}, or no --account for it");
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
fn report(
    name: &str,
    f: &Filtered,
    conversion: &Conversion,
    account: Option<&str>,
) -> Option<String> {
    Some(match name {
        "trial-balance" => trial_balance(f, conversion),
        "balances" => balances(f, conversion),
        "balance-sheet" => balance_sheet(f, conversion),
        "income-statement" => income_statement(f, conversion),
        "journal" => account_journal(f, account?, conversion),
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
