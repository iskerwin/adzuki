//! `adzuki report`: reports over a ledger (docs/reports.md), as JSON.

use std::process::ExitCode;

use adzuki_core::Date;
use adzuki_query::render::json_string;
use adzuki_report::inventory::Conversion;
use adzuki_report::options::FavaOptions;
use adzuki_report::period::{self, Interval};
use adzuki_report::{
    Filtered, account_journal, balance_sheet, balances, income_statement, trial_balance,
};
use adzuki_report::{charts, holdings, register, stats};

/// `adzuki report`'s arguments.
#[derive(clap::Args)]
pub struct Report {
    /// The report: trial-balance, balances, balance-sheet, income-statement, journal, net-worth, interval-totals,
    /// budgets, statistics, holdings or register;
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
    let fava = FavaOptions::new(parsed.directives.iter().map(|d| &**d));
    let range = match args.period.as_deref() {
        None => None,
        Some(p) => match period::parse(p, fava.fiscal_year_end, today) {
            Ok(r) => Some(r),
            Err(e) => {
                eprintln!("adzuki report: --period {p}: {e:?}");
                return ExitCode::FAILURE;
            }
        },
    };
    let filtered = Filtered::new(&parsed, range);
    let conversion = Conversion::parse(&args.conversion);
    let Some(interval) = charts::interval(&args.interval, fava.fiscal_year_end) else {
        eprintln!(
            "adzuki report: --interval {} is not an interval",
            args.interval
        );
        return ExitCode::FAILURE;
    };
    let mut out = Vec::new();
    for n in args.name.split(',') {
        let Some(json) = report(n, &filtered, &conversion, interval, today, args) else {
            eprintln!("adzuki report: no report {n}, or no --account or --accounts for it");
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
    interval: Interval,
    today: Date,
    args: &Report,
) -> Option<String> {
    Some(match name {
        "trial-balance" => trial_balance(f, conversion),
        "balances" => balances(f, conversion),
        "balance-sheet" => balance_sheet(f, conversion),
        "income-statement" => income_statement(f, conversion),
        "journal" => account_journal(f, args.account.as_deref()?, conversion),
        "net-worth" => charts::net_worth(f, interval, conversion),
        "budgets" => charts::budgets(f, interval),
        "statistics" => stats::statistics(f, today),
        "holdings" => holdings::holdings(f),
        "register" => register::register(f, args.account.as_deref(), conversion),
        "interval-totals" => {
            let accounts: Vec<&str> = args.accounts.as_deref()?.split(',').collect();
            charts::interval_totals(f, interval, &accounts, conversion)
        }
        // the period's range, to check against Fava's parse
        "period" => match f.range {
            Some(r) => format!("{{\"begin\":\"{}\",\"end\":\"{}\"}}", r.begin, r.end),
            None => "null".to_owned(),
        },
        _ => return None,
    })
}

pub(crate) fn date(s: &str) -> Option<Date> {
    let mut p = s.splitn(3, '-').map(|x| x.parse::<i64>().ok());
    Date::new(p.next()??, p.next()??, p.next()??)
}
