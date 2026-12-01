//! `adzuki query`: BQL over a ledger.

use std::process::ExitCode;

use adzuki_engine::{FsSource, Stage, load};
use adzuki_query::Value;
use adzuki_query::compile::{Error, compile};
use adzuki_query::exec::{Table, run as execute};
use adzuki_query::render;

/// `--format`: beanquery's shell formats.
#[derive(Clone, Copy, clap::ValueEnum)]
pub enum Format {
    /// The table beanquery prints.
    Text,
    /// beanquery's CSV.
    Csv,
}

/// A result's text and CSV; a PRINT's entries as ledger text and no CSV.
struct Shown {
    text: String,
    csv: Option<String>,
}

pub fn run(
    ledger: Option<&str>,
    query: Option<&str>,
    catalog: bool,
    dump: Option<&str>,
    format: Format,
) -> ExitCode {
    if catalog {
        print!("{}", adzuki_query::catalog::to_json());
        return ExitCode::SUCCESS;
    }
    let Some(ledger) = ledger else {
        eprintln!("adzuki query: a ledger is needed");
        return ExitCode::FAILURE;
    };
    let parsed = load(&crate::absolute(ledger), &FsSource, Stage::Full);
    let commas = parsed.options.truthy("render_commas");
    let answer = |q: &str| {
        compile(q).map(|plan| {
            let t = execute(&parsed, &plan);
            let shown = if plan.prints_entries() {
                let entries = t.rows.iter().flatten().filter_map(|v| match v {
                    Value::Entry(d) => Some(&**d),
                    _ => None,
                });
                Shown {
                    text: adzuki_edit::print::entries(entries, commas),
                    csv: None,
                }
            } else {
                Shown {
                    text: render::text(&t, &parsed.display),
                    csv: Some(render::csv(&t, &parsed.display)),
                }
            };
            (t, shown)
        })
    };
    if let Some(file) = dump {
        let Ok(text) = std::fs::read_to_string(file) else {
            eprintln!("adzuki query: can't read {file}");
            return ExitCode::FAILURE;
        };
        for q in text.lines().filter(|l| !l.trim().is_empty()) {
            println!("{}", dump_line(q, &answer(q)));
        }
        return ExitCode::SUCCESS;
    }
    let Some(q) = query else {
        eprintln!("adzuki query: a query is needed");
        return ExitCode::FAILURE;
    };
    match answer(q) {
        Ok((_, shown)) => {
            match (format, shown.csv) {
                (Format::Csv, Some(csv)) => print!("{csv}"),
                _ => print!("{}", shown.text),
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{}: {}", e.kind.name(), e.message);
            ExitCode::FAILURE
        }
    }
}

/// One line of `oracle/query_dump.py`'s output.
fn dump_line(q: &str, a: &Result<(Table, Shown), Error>) -> String {
    let v = match a {
        Ok((t, shown)) => serde_json::json!({
            "q": q,
            "columns": t.columns.iter().map(|(n, ty)| serde_json::json!([n, ty.name()])).collect::<Vec<_>>(),
            "rows": t.rows.iter().map(|r| r.iter().map(canon).collect::<Vec<_>>()).collect::<Vec<_>>(),
            "text": shown.text,
            "csv": shown.csv,
        }),
        Err(e) => serde_json::json!({
            "q": q,
            "error": {
                "kind": e.kind.name(),
                "start": e.span.map(|s| s.start),
                "end": e.span.map(|s| s.end),
                "message": e.message,
            }
        }),
    };
    v.to_string()
}

/// A value as `oracle/query_dump.py`'s `canon` writes it.
fn canon(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Inventory(i) => {
            let mut ps: Vec<String> = i
                .iter()
                .map(|p| Value::Position(p.clone()).to_string())
                .collect();
            ps.sort();
            ps.join("; ")
        }
        Value::Set(s) => {
            let mut s = s.clone();
            s.sort();
            s.join(",")
        }
        Value::List(s) => {
            let mut s: Vec<String> = s.iter().map(canon).collect();
            s.sort();
            s.join(",")
        }
        Value::Entry(d) => format!(
            "{} {}:{}",
            d.type_name(),
            d.meta.file,
            if d.meta.line == u32::MAX {
                -1
            } else {
                i64::from(d.meta.line)
            }
        ),
        // as a position writes its cost
        Value::Cost(c) => {
            let mut parts = vec![format!("{} {}", c.number, c.currency)];
            parts.extend(c.date.map(|d| d.to_string()));
            parts.extend(c.label.as_ref().map(|l| format!("\"{l}\"")));
            parts.join(", ")
        }
        Value::Dict(d) => {
            let mut items: Vec<String> = d
                .iter()
                .map(|(k, v)| format!("{k}: {}", canon(v)))
                .collect();
            items.sort();
            format!("{{{}}}", items.join(", "))
        }
        other => other.to_string(),
    }
}
