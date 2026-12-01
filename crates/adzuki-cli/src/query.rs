//! `adzuki query`: BQL over a ledger.

use std::process::ExitCode;

use adzuki_engine::{FsSource, Stage, load};
use adzuki_query::Value;
use adzuki_query::compile::{Error, compile};
use adzuki_query::exec::{Table, run as execute};

pub fn run(
    ledger: Option<&str>,
    query: Option<&str>,
    catalog: bool,
    dump: Option<&str>,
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
    let answer = |q: &str| compile(q).map(|plan| execute(&parsed, &plan));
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
        Ok(t) => {
            for (name, _) in &t.columns {
                print!("{name}\t");
            }
            println!();
            for r in &t.rows {
                println!("{}", r.iter().map(canon).collect::<Vec<_>>().join("\t"));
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
fn dump_line(q: &str, a: &Result<Table, Error>) -> String {
    let v = match a {
        Ok(t) => serde_json::json!({
            "q": q,
            "columns": t.columns.iter().map(|(n, ty)| serde_json::json!([n, ty.name()])).collect::<Vec<_>>(),
            "rows": t.rows.iter().map(|r| r.iter().map(canon).collect::<Vec<_>>()).collect::<Vec<_>>(),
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
