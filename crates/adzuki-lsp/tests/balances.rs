//! Hover and inlay balances equal the reports, on the oracle ledgers and the code fixtures: an account's balance on
//! a day equals `report balances` for the period that ends that day, and each posting's running balance the
//! register's (`report register --account A --conversion units`) at that posting's row.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use adzuki_core::data::Kind;
use adzuki_engine::{FsSource, Parsed, Stage, load};
use adzuki_lsp::balance;
use adzuki_query::Value;
use adzuki_query::exec::run;
use adzuki_report::inventory::{Conversion, Totals};
use adzuki_report::period::DateRange;
use adzuki_report::{Filtered, register};

fn ledgers() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut out = Vec::new();
    for dir in [root.join("../../oracle/ledgers"), root.join("tests/codes")] {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.extension().is_some_and(|x| x == "beancount") {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

/// Currency to number text, without zeros.
fn text(t: &Totals) -> BTreeMap<String, String> {
    t.iter()
        .filter(|(_, n)| !n.is_zero())
        .map(|(c, n)| (c.clone(), n.to_string()))
        .collect()
}

fn accounts(l: &Parsed) -> Vec<String> {
    let mut out: Vec<String> = l
        .directives
        .iter()
        .flat_map(|d| match &d.kind {
            Kind::Transaction { postings, .. } => {
                postings.iter().map(|p| p.account.clone()).collect()
            }
            _ => Vec::new(),
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

#[test]
fn inlay_balances_equal_the_register() {
    let mut compared = 0;
    for path in ledgers() {
        let l = load(path.to_str().unwrap(), &FsSource, Stage::Full);
        if !l.unread.is_empty() {
            continue;
        }
        let running = balance::running(&l);
        let f = Filtered::new(&l, None);
        for a in accounts(&l) {
            let plan =
                adzuki_query::compile::compile(&register::query(&f, Some(&a), &Conversion::Units))
                    .unwrap();
            let table = run(&l, &plan);
            let theirs: Vec<BTreeMap<String, String>> = table
                .rows
                .iter()
                .map(|r| match r.last() {
                    Some(Value::Inventory(inv)) => {
                        let mut t = Totals::default();
                        for p in inv.iter() {
                            t.add(&p.currency, p.number);
                        }
                        text(&t)
                    }
                    other => panic!("{other:?}"),
                })
                .collect();
            // the account's and its subaccounts' postings, in the journal's order: the register's rows
            let under = |n: &str| {
                n == a
                    || n.strip_prefix(a.as_str())
                        .is_some_and(|r| r.starts_with(':'))
            };
            let rows: Vec<_> = l
                .directives
                .iter()
                .flat_map(|d| match &d.kind {
                    Kind::Transaction { postings, .. } => postings.iter().collect(),
                    _ => Vec::new(),
                })
                .filter(|p| under(&p.account) && p.units.is_some())
                .collect();
            assert_eq!(rows.len(), theirs.len(), "{}: {a}", path.display());
            for (p, want) in rows.iter().zip(&theirs) {
                // a posting's hint is its own account's balance: the register's when that is `a`
                if p.account != a {
                    continue;
                }
                let Some(m) = &p.meta else { continue };
                // padding's postings have no hint
                let Some(mine) = running.get(&(m.file.to_string(), p.span.range().start)) else {
                    continue;
                };
                assert_eq!(&text(mine), want, "{}: {a} at {}", path.display(), m.line);
                compared += 1;
            }
        }
    }
    assert!(compared > 200, "{compared}");
}

/// `{"CNY":-73.50,"USD":2}` as currency to number text, without zeros.
fn object(json: &str) -> BTreeMap<String, String> {
    let inner = json.trim().trim_start_matches('{').trim_end_matches('}');
    inner
        .split(',')
        .filter(|kv| !kv.is_empty())
        .map(|kv| {
            let (k, v) = kv.split_once(':').unwrap();
            (k.trim_matches('"').to_owned(), v.to_owned())
        })
        .filter(|(_, v)| {
            v.trim_start_matches('-')
                .chars()
                .any(|c| c.is_ascii_digit() && c != '0')
        })
        .collect()
}

#[test]
fn hover_balances_equal_the_balances_report() {
    let mut compared = 0;
    for path in ledgers() {
        let l = load(path.to_str().unwrap(), &FsSource, Stage::Full);
        if !l.unread.is_empty() || l.directives.is_empty() {
            continue;
        }
        let mut days: Vec<_> = l.directives.iter().map(|d| d.date).collect();
        days.dedup();
        let first = days[0];
        for day in days.iter().step_by(days.len().div_ceil(12)) {
            let f = Filtered::new(
                &l,
                Some(DateRange {
                    begin: first,
                    end: day.add_days(1).unwrap(),
                }),
            );
            let report = adzuki_report::balances(&f, &Conversion::Units);
            for a in accounts(&l) {
                // the account's object in `{"A":{...},"B":{...}}`
                let key = format!("\"{}\":{{", a);
                let Some(at) = report.find(&key) else {
                    continue;
                };
                let rest = &report[at + key.len() - 1..];
                let theirs = object(&rest[..=rest.find('}').unwrap()]);
                assert_eq!(
                    text(&balance::on(&l, &a, *day)),
                    theirs,
                    "{}: {a} on {day}",
                    path.display()
                );
                compared += 1;
            }
        }
    }
    assert!(compared > 200, "{compared}");
}
