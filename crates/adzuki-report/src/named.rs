//! The reports by name, each as JSON (docs/reports.md): one table for `adzuki report`, the HTTP API and MCP.

use adzuki_core::Date;
use adzuki_engine::Parsed;

use crate::filter::Filters;
use crate::inventory::Conversion;
use crate::options::FavaOptions;
use crate::period::{self, Interval};
use crate::{
    Filtered, account_journal, balance_sheet, balances, cashflow, charts, gains, holdings,
    income_statement, register, returns, stats, trees_json, trial_balance,
};

/// Every report.
pub const NAMES: [&str; 14] = [
    "trial-balance",
    "balances",
    "balance-sheet",
    "income-statement",
    "journal",
    "net-worth",
    "interval-totals",
    "budgets",
    "statistics",
    "holdings",
    "register",
    "capital-gains",
    "cash-flow",
    "returns",
];

/// The reports computed by queries over the whole ledger, which the entry filters don't reach.
const UNFILTERED: [&str; 5] = [
    "holdings",
    "register",
    "capital-gains",
    "cash-flow",
    "returns",
];

/// What a report is asked with; what is left out is as `adzuki report --help` says.
#[derive(Clone, Copy, Debug, Default)]
pub struct Options<'a> {
    pub period: Option<&'a str>,
    pub conversion: Option<&'a str>,
    pub interval: Option<&'a str>,
    pub account: Option<&'a str>,
    /// Comma-separated.
    pub accounts: Option<&'a str>,
    pub filter: Option<&'a str>,
    pub account_filter: Option<&'a str>,
}

/// A ledger seen with some options, to take reports of.
pub struct Reports<'a> {
    filtered: Filtered<'a>,
    conversion: Conversion,
    interval: Interval,
    options: Options<'a>,
    today: Date,
    unfiltered: bool,
}

impl<'a> Reports<'a> {
    pub fn new(ledger: &'a Parsed, o: Options<'a>, today: Date) -> Result<Self, String> {
        let end = FavaOptions::new(ledger.directives.iter().map(|d| &**d)).fiscal_year_end;
        let range = match o.period {
            None => None,
            Some(p) => {
                let range = period::parse(p, end, today);
                Some(range.map_err(|e| format!("the period {p}: {e:?}"))?)
            }
        };
        let filters = Filters::new(o.account_filter, o.filter).map_err(|e| e.to_string())?;
        let interval = o.interval.unwrap_or("month");
        Ok(Self {
            filtered: Filtered::with(ledger, &filters, range),
            conversion: Conversion::parse(o.conversion.unwrap_or("at_cost")),
            interval: charts::interval(interval, end)
                .ok_or_else(|| format!("{interval} is not an interval"))?,
            options: o,
            today,
            unfiltered: filters.is_empty(),
        })
    }

    /// The report `name` as JSON, or why there is none.
    pub fn json(&self, name: &str) -> Result<String, String> {
        if !self.unfiltered && UNFILTERED.contains(&name) {
            return Err("the filters don't apply to this report".into());
        }
        let (f, conversion, interval) = (&self.filtered, &self.conversion, self.interval);
        let account = || self.options.account.ok_or("an account is needed");
        let given: Option<Vec<&str>> = self.options.accounts.map(|a| a.split(',').collect());
        Ok(match name {
            "trial-balance" => trial_balance(f, conversion).json(),
            "balances" => balances(f, conversion),
            "balance-sheet" => trees_json(&balance_sheet(f, conversion)),
            "income-statement" => trees_json(&income_statement(f, conversion)),
            "journal" => account_journal(f, account()?, conversion),
            "net-worth" => charts::net_worth(f, interval, conversion),
            "budgets" => charts::budgets(f, interval),
            "statistics" => stats::statistics(f, self.today),
            "holdings" => holdings::holdings(f),
            "register" => register::register(f, self.options.account, conversion),
            "capital-gains" => gains::capital_gains(f),
            "cash-flow" => cashflow::cash_flow(f, given.as_deref())?,
            "returns" => returns::returns(f, conversion, given.as_deref())?,
            "interval-totals" => {
                let accounts = given.as_deref().ok_or("accounts are needed")?;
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
}
