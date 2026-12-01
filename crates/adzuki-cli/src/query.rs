//! `adzuki query`: BQL over a ledger.

use std::process::ExitCode;

use adzuki_engine::{FsSource, Stage, load};
use adzuki_query::Value;
use adzuki_query::compile::{Error, compile};
use adzuki_query::exec::{Table, run as execute};
use adzuki_query::render;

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
    // the result, and its text unless it is a PRINT's entries
    let answer = |q: &str| {
        compile(q).map(|plan| {
            let t = execute(&parsed, &plan);
            let text = (!plan.prints_entries()).then(|| render::text(&t, &parsed.display));
            (t, text)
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
        Ok((_, Some(text))) => {
            print!("{text}");
            ExitCode::SUCCESS
        }
        Ok((t, None)) => {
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
fn dump_line(q: &str, a: &Result<(Table, Option<String>), Error>) -> String {
    let v = match a {
        Ok((t, text)) => serde_json::json!({
            "q": q,
            "columns": t.columns.iter().map(|(n, ty)| serde_json::json!([n, ty.name()])).collect::<Vec<_>>(),
            "rows": t.rows.iter().map(|r| r.iter().map(canon).collect::<Vec<_>>()).collect::<Vec<_>>(),
            "text": text,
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
