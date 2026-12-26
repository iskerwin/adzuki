//! `adzuki lint`: rules beyond Beancount's validation (docs/lint.md).

use std::process::ExitCode;

use adzuki_core::data::Date;
use adzuki_diag::lint::{Finding, lint};

#[derive(clap::Args)]
pub struct Lint {
    ledger: String,
    /// The day prices are judged on; today in UTC by default.
    #[arg(long)]
    today: Option<String>,
    #[arg(long, default_value = "text", value_parser = ["text", "json"])]
    format: String,
}

pub fn run(args: &Lint) -> ExitCode {
    let today = match args.today.as_deref() {
        None => Date::today_utc(),
        Some(s) => match crate::report::date(s) {
            Some(d) => d,
            None => {
                eprintln!("adzuki lint: --today {s} is not a date");
                return ExitCode::FAILURE;
            }
        },
    };
    let Some(parsed) = crate::load_whole(&args.ledger, "adzuki lint") else {
        return ExitCode::FAILURE;
    };
    let found = lint(&parsed, today);
    if args.format == "json" {
        let v: Vec<serde_json::Value> = found.iter().map(json).collect();
        println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
    } else {
        for f in &found {
            println!(
                "{}:{}: {} {}: {}",
                f.file, f.line, f.code, f.rule, f.message
            );
        }
    }
    if found.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn json(f: &Finding) -> serde_json::Value {
    serde_json::json!({"file": f.file, "line": f.line, "code": f.code, "rule": f.rule, "message": f.message})
}
