//! `adzuki report`: reports over a ledger (docs/reports.md), as JSON.

use std::process::ExitCode;

use adzuki_core::Date;
use adzuki_query::render::json_string;
use adzuki_report::named::{Options, Reports};

/// `adzuki report`'s arguments.
#[derive(clap::Args)]
pub struct Report {
    /// The report: trial-balance, balances, balance-sheet, income-statement, journal, net-worth, interval-totals,
    /// budgets, statistics, holdings, register, capital-gains, cash-flow or returns;
    /// several, comma-separated, print a JSON object by name.
    name: String,
    /// The ledger.
    ledger: String,
    /// The period, in Fava's time filter syntax (2014, 2014-Q2, 2014-03 - 2014-06, month-1, ...).
    #[arg(long)]
    period: Option<String>,
    /// at_cost, at_value, units, or currencies (USD,EUR).
    #[arg(long, default_value = "at_cost")]
    conversion: String,
    /// The day the relative periods (year, month-1, ...) are taken around; today in UTC by default.
    #[arg(long)]
    today: Option<String>,
    /// The account, for the journal and the register (every account when left out).
    #[arg(long)]
    account: Option<String>,
    /// The accounts, comma-separated, for interval totals.
    #[arg(long)]
    accounts: Option<String>,
    /// For reports over time: year, quarter, month, week or day (fiscal_year and fiscal_quarter with Fava's
    /// fiscal-year-end option).
    #[arg(long, default_value = "month")]
    interval: String,
    /// Only entries that match, in Fava's advanced filter syntax (#tag, ^link, payee:"...", any(account:"...")).
    #[arg(long)]
    filter: Option<String>,
    /// Only entries with a matching account: a regular expression, any case.
    #[arg(long)]
    account_filter: Option<String>,
}

pub fn run(args: &Report) -> ExitCode {
    let today = match args.today.as_deref() {
        None => Date::today_utc(),
        Some(s) => match date(s) {
            Some(d) => d,
            None => {
                eprintln!("adzuki report: --today {s} is not a date");
                return ExitCode::FAILURE;
            }
        },
    };
    let Some(parsed) = crate::load_whole(&args.ledger, "adzuki report") else {
        return ExitCode::FAILURE;
    };
    let options = Options {
        period: args.period.as_deref(),
        conversion: Some(&args.conversion),
        interval: Some(&args.interval),
        account: args.account.as_deref(),
        accounts: args.accounts.as_deref(),
        filter: args.filter.as_deref(),
        account_filter: args.account_filter.as_deref(),
    };
    let reports = match Reports::new(&parsed, options, today) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("adzuki report: {e}");
            return ExitCode::FAILURE;
        }
    };
    let mut out = Vec::new();
    for n in args.name.split(',') {
        match reports.json(n) {
            Ok(json) => out.push((n, json)),
            Err(e) => {
                eprintln!("adzuki report {n}: {e}");
                return ExitCode::FAILURE;
            }
        }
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

pub(crate) fn date(s: &str) -> Option<Date> {
    let mut p = s.splitn(3, '-').map(|x| x.parse::<i64>().ok());
    Date::new(p.next()??, p.next()??, p.next()??)
}
