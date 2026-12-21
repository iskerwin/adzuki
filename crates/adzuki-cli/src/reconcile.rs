//! `adzuki reconcile`: a statement's balance against the ledger's on the statement's last day, the balance assertion
//! that records it, and the entries one side has and the other lacks (docs/import.md, M6c).
//!
//! Either a balance given by hand:
//!
//! ```text
//! adzuki reconcile -e LEDGER ACCOUNT --date LAST-DAY --balance "2310.50 EUR"
//! ```
//!
//! or statements read as `adzuki import` reads them, each closing balance they carry (an assertion dated the day
//! after the statement's last day) set against the ledger, and their entries matched with the ledger's:
//!
//! ```text
//! adzuki reconcile -e LEDGER -c CONFIG --statement STATEMENT…
//! ```
//!
//! Exit 0 when every balance agrees and nothing is unmatched, 1 otherwise. Nothing is written.

use std::process::ExitCode;
use std::sync::Arc;

use adzuki_core::Date;
use adzuki_core::data::{Amount, Directive, Kind};
use adzuki_engine::{FsSource, Stage, load};
use adzuki_import::Config;
use adzuki_import::reconcile::{Reconciled, reconcile, unmatched};

#[derive(clap::Args)]
pub struct Args {
    /// The ledger.
    #[arg(short, long)]
    existing: String,
    /// The account, for a balance given by hand.
    account: Option<String>,
    /// The statement's last day, that day included (YYYY-MM-DD).
    #[arg(long, requires = "account")]
    date: Option<String>,
    /// The statement's balance at the end of that day: `NUMBER CURRENCY`, the number negative for a debt.
    #[arg(long, requires = "account", allow_hyphen_values = true)]
    balance: Option<String>,
    /// The import configuration, to read statements.
    #[arg(short, long, conflicts_with_all = ["account", "date", "balance"])]
    config: Option<String>,
    /// Statements, with `--config`.
    #[arg(long = "statement", num_args = 1.., requires = "config")]
    statements: Vec<String>,
}

pub fn run(a: Args) -> ExitCode {
    match go(a) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("reconcile: {e}");
            ExitCode::from(2)
        }
    }
}

fn day(s: &str) -> Result<Date, String> {
    adzuki_core::pytime::strptime(s, "%Y-%m-%d")
        .ok_or_else(|| format!("not a date (YYYY-MM-DD): {s}"))
}

fn amount(s: &str) -> Result<Amount, String> {
    let (n, c) = s
        .trim()
        .split_once(char::is_whitespace)
        .ok_or_else(|| format!("not NUMBER CURRENCY: {s:?}"))?;
    let n =
        adzuki_core::Decimal::from_python_str(n).ok_or_else(|| format!("not a number: {n:?}"))?;
    Ok(Amount::new(n, c.trim()))
}

fn show(r: &Reconciled) -> String {
    let currency = r
        .statement
        .currency
        .as_option()
        .cloned()
        .unwrap_or_default();
    let number = r
        .statement
        .number
        .as_option()
        .copied()
        .unwrap_or(adzuki_core::Decimal::new(false, 0, 0));
    let mut out = format!(
        "{} at the end of {}\n  statement   {} {currency}\n  ledger      {} {currency}\n",
        r.account, r.day, number, r.ledger
    );
    if r.agrees() {
        out.push_str("  agrees\n");
    } else {
        out.push_str(&format!(
            "  difference  {} {currency}\n",
            number + -r.ledger
        ));
    }
    out.push_str(&format!("  assertion   {}", r.assertion));
    out
}

fn go(a: Args) -> Result<bool, String> {
    let root = adzuki_core::path::normalize(&crate::absolute(&a.existing));
    if std::fs::metadata(&root).is_err() {
        return Err(format!("{}: no such file", a.existing));
    }
    let loaded = load(&root, &FsSource, Stage::Full);
    if !loaded.unread.is_empty() {
        return Err(format!(
            "files of {root} weren't read: {}",
            loaded.unread.join(", ")
        ));
    }
    let ledger = &loaded.directives;
    if let Some(account) = &a.account {
        let (Some(d), Some(b)) = (&a.date, &a.balance) else {
            return Err("a balance by hand needs ACCOUNT, --date and --balance".into());
        };
        let r = reconcile(ledger, account, day(d)?, amount(b)?)?;
        print!("{}", show(&r));
        return Ok(r.agrees());
    }
    let config_path = a
        .config
        .as_ref()
        .ok_or("give ACCOUNT --date --balance, or --config and --statement")?;
    if a.statements.is_empty() {
        return Err("--config needs --statement".into());
    }
    let text = std::fs::read_to_string(config_path).map_err(|e| format!("{config_path}: {e}"))?;
    let config = Config::parse(&text).map_err(|e| format!("{config_path}: {e}"))?;
    let mut clean = true;
    for path in &a.statements {
        let i = config
            .identify(path)?
            .ok_or_else(|| format!("{path}: no importer reads it"))?;
        let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
        let entries =
            adzuki_import::extract(i, path, &bytes).map_err(|e| format!("{path}: {e}"))?;
        println!("**** {path}\n");
        let balances: Vec<&Directive> = entries
            .iter()
            .filter(|d| matches!(d.kind, Kind::Balance { .. }))
            .collect();
        if balances.is_empty() {
            println!("No closing balance on the statement.\n");
        }
        for b in &balances {
            let Kind::Balance {
                account, amount, ..
            } = &b.kind
            else {
                continue;
            };
            // the statement's assertion is dated the day after its last day
            let last = b
                .date
                .add_days(-1)
                .ok_or("no day before a balance's date")?;
            let r = reconcile(ledger, account, last, amount.clone())?;
            clean &= r.agrees();
            println!("{}", show(&r));
        }
        // per account the statement posts to: its days, then what either side lacks
        let mut accounts: Vec<&str> = entries
            .iter()
            .filter_map(|d| match &d.kind {
                Kind::Transaction { postings, .. } => postings.first().map(|p| p.account.as_str()),
                _ => None,
            })
            .collect();
        accounts.sort_unstable();
        accounts.dedup();
        for account in accounts {
            let mine: Vec<Directive> = entries
                .iter()
                .filter(|d| match &d.kind {
                    Kind::Transaction { postings, .. } => {
                        postings.first().is_some_and(|p| p.account == account)
                    }
                    _ => false,
                })
                .cloned()
                .collect();
            let (Some(first), Some(last)) = (
                mine.iter().map(|d| d.date).min(),
                mine.iter().map(|d| d.date).max(),
            ) else {
                continue;
            };
            let (missing, extra) = unmatched(&mine, ledger, account, first, last);
            clean &= missing.is_empty() && extra.is_empty();
            print_list(
                &format!("On the statement, not in the ledger ({account}, {first} to {last})"),
                missing.iter(),
            );
            print_list(
                &format!("In the ledger, not on the statement ({account}, {first} to {last})"),
                extra.iter().map(Arc::as_ref),
            );
        }
    }
    Ok(clean)
}

fn print_list<'a>(title: &str, entries: impl Iterator<Item = &'a Directive>) {
    let texts: Vec<String> = entries
        .map(|d| {
            let place = if d.meta.line > 0 && !d.meta.file.is_empty() {
                format!("; {}:{}\n", d.meta.file, d.meta.line)
            } else {
                String::new()
            };
            format!("{place}{}", adzuki_edit::print::entry(d, false))
        })
        .collect();
    if texts.is_empty() {
        return;
    }
    println!("{title}: {}\n", texts.len());
    for t in texts {
        println!("{t}");
    }
}
