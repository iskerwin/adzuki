//! `adzuki report`: reports over a ledger (docs/reports.md), as JSON.

use std::process::ExitCode;

use adzuki_core::Date;
use adzuki_query::render::json_string;
use adzuki_report::filter::Filters;
use adzuki_report::inventory::Conversion;
use adzuki_report::options::FavaOptions;
use adzuki_report::period::{self, Interval};
use adzuki_report::{
    Filtered, account_journal, balance_sheet, balances, income_statement, trees_json, trial_balance,
};
use adzuki_report::{cashflow, charts, gains, holdings, register, returns, stats};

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

/// The reports computed by queries over the whole ledger, which the entry filters don't reach.
const UNFILTERED: [&str; 5] = [
    "holdings",
    "register",
    "capital-gains",
    "cash-flow",
    "returns",
];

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
    let filters = match Filters::new(args.account_filter.as_deref(), args.filter.as_deref()) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("adzuki report: {e}");
            return ExitCode::FAILURE;
        }
    };
    if !filters.is_empty()
        && let Some(n) = args.name.split(',').find(|n| UNFILTERED.contains(n))
    {
        eprintln!("adzuki report {n}: --filter and --account-filter don't apply to this report");
        return ExitCode::FAILURE;
    }
    let filtered = Filtered::with(&parsed, &filters, range);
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
        match report(n, &filtered, &conversion, interval, today, args) {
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

/// The report `name` as JSON, or why there is none.
fn report(
    name: &str,
    f: &Filtered,
    conversion: &Conversion,
    interval: Interval,
    today: Date,
    args: &Report,
) -> Result<String, String> {
    let account = || args.account.as_deref().ok_or("--account is needed");
    let given: Option<Vec<&str>> = args.accounts.as_deref().map(|a| a.split(',').collect());
    Ok(match name {
        "trial-balance" => trial_balance(f, conversion).json(),
        "balances" => balances(f, conversion),
        "balance-sheet" => trees_json(&balance_sheet(f, conversion)),
        "income-statement" => trees_json(&income_statement(f, conversion)),
        "journal" => account_journal(f, account()?, conversion),
        "net-worth" => charts::net_worth(f, interval, conversion),
        "budgets" => charts::budgets(f, interval),
        "statistics" => stats::statistics(f, today),
        "holdings" => holdings::holdings(f),
        "register" => register::register(f, args.account.as_deref(), conversion),
        "capital-gains" => gains::capital_gains(f),
        "cash-flow" => cashflow::cash_flow(f, given.as_deref())?,
        "returns" => returns::returns(f, conversion, given.as_deref())?,
        "interval-totals" => {
            let accounts = given.as_deref().ok_or("--accounts is needed")?;
            charts::interval_totals(f, interval, accounts, conversion)
        }
        // the period's range, to check against Fava's parse
        "period" => match f.range {
            Some(r) => format!("{{\"begin\":\"{}\",\"end\":\"{}\"}}", r.begin, r.end),
            None => "null".to_owned(),
        },
        _ => return Err("there is no such report".into()),
    })
}

pub(crate) fn date(s: &str) -> Option<Date> {
    let mut p = s.splitn(3, '-').map(|x| x.parse::<i64>().ok());
    Date::new(p.next()??, p.next()??, p.next()??)
}
