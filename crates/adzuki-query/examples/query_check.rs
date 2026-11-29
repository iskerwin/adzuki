//! Runs a fixed set of query plans, each paired with the BQL it means, and prints JSON lines for
//! `oracle/query_check.py` to compare with beanquery: `cargo run --example query_check -- LEDGER`.

use adzuki_engine::{FsSource, Stage, load};
use adzuki_query::{Agg, BinOp, Expr, Query, Source, Target, Value, run};

fn col(c: &str) -> Expr {
    Expr::Column(c.into())
}
fn s(v: &str) -> Expr {
    Expr::Literal(Value::Str(v.into()))
}
fn int(i: i64) -> Expr {
    Expr::Literal(Value::Int(i))
}
fn f(name: &str, args: Vec<Expr>) -> Expr {
    Expr::Call(name.into(), args)
}
fn agg(a: Agg, e: Expr) -> Expr {
    Expr::Agg(a, Some(Box::new(e)))
}
fn bin(op: BinOp, a: Expr, b: Expr) -> Expr {
    Expr::Binary(op, Box::new(a), Box::new(b))
}
fn t(e: Expr) -> Target {
    Target {
        expr: e,
        name: None,
    }
}

fn plans() -> Vec<(&'static str, Query)> {
    let p = Source::Postings;
    let by_account = |what: Expr| Query {
        group_by: vec![0],
        order_by: vec![(col("account"), false)],
        ..Query::new(p, vec![t(col("account")), t(agg(Agg::Sum, what))])
    };
    vec![
        (
            "SELECT account, sum(position) GROUP BY account ORDER BY account",
            by_account(col("position")),
        ),
        (
            "SELECT account, sum(units(position)) GROUP BY account ORDER BY account",
            by_account(f("units", vec![col("position")])),
        ),
        (
            "SELECT account, sum(cost(position)) GROUP BY account ORDER BY account",
            by_account(f("cost", vec![col("position")])),
        ),
        (
            "SELECT account, sum(weight) GROUP BY account ORDER BY account",
            by_account(col("weight")),
        ),
        (
            "SELECT date, flag, payee, narration, description, account, number, currency, cost_number, cost_currency, cost_date, cost_label, price, weight, tags, links, posting_flag, lineno, other_accounts WHERE account ~ 'ETrade' ORDER BY date, lineno",
            Query {
                filter: Some(bin(BinOp::Match, col("account"), s("ETrade"))),
                order_by: vec![(col("date"), false), (col("lineno"), false)],
                ..Query::new(
                    p,
                    [
                        "date",
                        "flag",
                        "payee",
                        "narration",
                        "description",
                        "account",
                        "number",
                        "currency",
                        "cost_number",
                        "cost_currency",
                        "cost_date",
                        "cost_label",
                        "price",
                        "weight",
                        "tags",
                        "links",
                        "posting_flag",
                        "lineno",
                        "other_accounts",
                    ]
                    .into_iter()
                    .map(|c| t(col(c)))
                    .collect(),
                )
            },
        ),
        (
            "SELECT date, account, position, balance WHERE account = 'Assets:US:ETrade:ITOT' ORDER BY date, lineno",
            Query {
                filter: Some(bin(BinOp::Eq, col("account"), s("Assets:US:ETrade:ITOT"))),
                order_by: vec![(col("date"), false), (col("lineno"), false)],
                ..Query::new(
                    p,
                    vec![
                        t(col("date")),
                        t(col("account")),
                        t(col("position")),
                        t(col("balance")),
                    ],
                )
            },
        ),
        (
            "SELECT sum(number), count(*), first(date), last(date), min(number), max(number) WHERE account ~ 'Expenses:Food'",
            Query {
                filter: Some(bin(BinOp::Match, col("account"), s("Expenses:Food"))),
                ..Query::new(
                    p,
                    vec![
                        t(agg(Agg::Sum, col("number"))),
                        t(Expr::Agg(Agg::Count, None)),
                        t(agg(Agg::First, col("date"))),
                        t(agg(Agg::Last, col("date"))),
                        t(agg(Agg::Min, col("number"))),
                        t(agg(Agg::Max, col("number"))),
                    ],
                )
            },
        ),
        (
            "SELECT year(date) AS y, sum(cost(position)) WHERE account ~ '^Income' GROUP BY y ORDER BY y",
            Query {
                filter: Some(bin(BinOp::Match, col("account"), s("^Income"))),
                group_by: vec![0],
                order_by: vec![(f("year", vec![col("date")]), false)],
                ..Query::new(
                    p,
                    vec![
                        Target {
                            expr: f("year", vec![col("date")]),
                            name: Some("y".into()),
                        },
                        t(agg(Agg::Sum, f("cost", vec![col("position")]))),
                    ],
                )
            },
        ),
        (
            "SELECT root(account, 2) AS r, count(*) AS n, sum(number) WHERE currency = 'USD' AND number > 100 GROUP BY r ORDER BY n DESC, r",
            Query {
                filter: Some(bin(
                    BinOp::And,
                    bin(BinOp::Eq, col("currency"), s("USD")),
                    bin(BinOp::Gt, col("number"), int(100)),
                )),
                group_by: vec![0],
                order_by: vec![
                    (Expr::Agg(Agg::Count, None), true),
                    (f("root", vec![col("account"), int(2)]), false),
                ],
                ..Query::new(
                    p,
                    vec![
                        Target {
                            expr: f("root", vec![col("account"), int(2)]),
                            name: Some("r".into()),
                        },
                        Target {
                            expr: Expr::Agg(Agg::Count, None),
                            name: Some("n".into()),
                        },
                        t(agg(Agg::Sum, col("number"))),
                    ],
                )
            },
        ),
        (
            "SELECT parent(account) AS a, leaf(account) AS l, month(date) AS m, day(date) AS d WHERE 'trip-new-york-2014' IN tags ORDER BY a, l, m, d",
            Query {
                filter: Some(bin(BinOp::In, s("trip-new-york-2014"), col("tags"))),
                order_by: ["a", "l", "m", "d"]
                    .iter()
                    .enumerate()
                    .map(|(i, _)| {
                        (
                            match i {
                                0 => f("parent", vec![col("account")]),
                                1 => f("leaf", vec![col("account")]),
                                2 => f("month", vec![col("date")]),
                                _ => f("day", vec![col("date")]),
                            },
                            false,
                        )
                    })
                    .collect(),
                ..Query::new(
                    p,
                    vec![
                        Target {
                            expr: f("parent", vec![col("account")]),
                            name: Some("a".into()),
                        },
                        Target {
                            expr: f("leaf", vec![col("account")]),
                            name: Some("l".into()),
                        },
                        Target {
                            expr: f("month", vec![col("date")]),
                            name: Some("m".into()),
                        },
                        Target {
                            expr: f("day", vec![col("date")]),
                            name: Some("d".into()),
                        },
                    ],
                )
            },
        ),
        (
            "SELECT date, number * 2 AS twice, number - 1 AS less, -number AS neg WHERE account = 'Expenses:Food:Coffee' ORDER BY date DESC, lineno LIMIT 10",
            Query {
                filter: Some(bin(BinOp::Eq, col("account"), s("Expenses:Food:Coffee"))),
                order_by: vec![(col("date"), true), (col("lineno"), false)],
                limit: Some(10),
                ..Query::new(
                    p,
                    vec![
                        t(col("date")),
                        Target {
                            expr: bin(BinOp::Mul, col("number"), int(2)),
                            name: Some("twice".into()),
                        },
                        Target {
                            expr: bin(BinOp::Sub, col("number"), int(1)),
                            name: Some("less".into()),
                        },
                        Target {
                            expr: Expr::Unary(adzuki_query::UnOp::Neg, Box::new(col("number"))),
                            name: Some("neg".into()),
                        },
                    ],
                )
            },
        ),
        (
            "SELECT type, count(*) AS n FROM entries GROUP BY type ORDER BY type",
            Query {
                group_by: vec![0],
                order_by: vec![(col("type"), false)],
                ..Query::new(
                    Source::Entries,
                    vec![
                        t(col("type")),
                        Target {
                            expr: Expr::Agg(Agg::Count, None),
                            name: Some("n".into()),
                        },
                    ],
                )
            },
        ),
        (
            "SELECT date, type, payee, narration, tags, links, accounts, lineno FROM entries WHERE year = 2014 AND month = 3 ORDER BY date, lineno",
            Query {
                filter: Some(bin(
                    BinOp::And,
                    bin(BinOp::Eq, col("year"), int(2014)),
                    bin(BinOp::Eq, col("month"), int(3)),
                )),
                order_by: vec![(col("date"), false), (col("lineno"), false)],
                ..Query::new(
                    Source::Entries,
                    [
                        "date",
                        "type",
                        "payee",
                        "narration",
                        "tags",
                        "links",
                        "accounts",
                        "lineno",
                    ]
                    .into_iter()
                    .map(|c| t(col(c)))
                    .collect(),
                )
            },
        ),
    ]
}

fn canon(v: &Value) -> String {
    match v {
        Value::Inventory(i) => {
            let mut ps: Vec<String> = i
                .iter()
                .map(|p| Value::Position(p.clone()).to_string())
                .collect();
            ps.sort();
            ps.join("; ")
        }
        Value::Set(s) => s.join(","),
        other => other.to_string(),
    }
}

fn main() {
    let ledger = std::path::absolute(std::env::args().nth(1).expect("usage: query_check LEDGER"))
        .expect("a path")
        .to_string_lossy()
        .into_owned();
    let l = load(&ledger, &FsSource, Stage::Full);
    for (bql, q) in plans() {
        let line = match run(&l, &q) {
            Ok(t) => serde_json::json!({
                "bql": bql,
                "columns": t.columns.iter().map(|c| (c.name.clone(), format!("{:?}", c.ty))).collect::<Vec<_>>(),
                "rows": t.rows.iter().map(|r| r.iter().map(canon).collect::<Vec<_>>()).collect::<Vec<_>>(),
            }),
            Err(e) => serde_json::json!({"bql": bql, "error": e.to_string()}),
        };
        println!("{line}");
    }
}
