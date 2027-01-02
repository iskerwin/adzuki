//! The income statement of a small invented ledger, from the loaded files alone: every number here was added up by hand.

use std::collections::BTreeMap;

use adzuki_core::{Date, Decimal};
use adzuki_diag::Lang;
use adzuki_engine::{FileSource, Parsed, SourceError, Stage, WalkDir};
use adzuki_view::figures::{Cell, StatKind};
use adzuki_view::statement::{ColumnKind, Row, Tree, by_currency};
use adzuki_view::{Amount, Facts, Problem, Query, Report, Statement, statement};

struct Files(BTreeMap<String, String>);

impl FileSource for Files {
    fn read(&self, path: &str) -> Result<String, SourceError> {
        self.0.get(path).cloned().ok_or(SourceError::NotFound)
    }
    fn read_bytes(&self, path: &str) -> Result<Vec<u8>, SourceError> {
        self.read(path).map(String::into_bytes)
    }
    fn glob(&self, pattern: &str) -> Result<Vec<String>, SourceError> {
        Ok((self.0.keys().filter(|k| *k == pattern).cloned()).collect())
    }
    fn exists(&self, path: &str) -> bool {
        self.0.contains_key(path)
    }
    fn walk(&self, _: &str) -> Result<Vec<WalkDir>, SourceError> {
        Ok(Vec::new())
    }
}

const TEXT: &str = r#"
option "operating_currency" "CNY"
option "operating_currency" "HKD"
option "operating_currency" "USD"
2026-01-01 open Assets:Bank
2026-01-01 open Income:Salary
2026-01-01 open Expenses:Food
2026-01-01 open Expenses:Travel:Hotel
2026-01-01 open Expenses:Home
2026-01-01 open Expenses:Home:Rent
2026-01-01 custom "budget" Expenses:Food "monthly" 310 CNY
2026-11-05 * "pay and a meal"
  Income:Salary   -1000.00 CNY
  Expenses:Food      50.00 CNY
  Assets:Bank
2026-11-10 price HKD 0.8 CNY
2026-12-02 * "exchange, at a better rate than the price"
  Assets:Bank       120.00 HKD @@ 100.00 CNY
  Assets:Bank      -100.00 CNY
2026-12-03 * "a meal in Hong Kong"
  Expenses:Food      30.00 HKD
  Assets:Bank
2026-12-04 * "a feast"
  Expenses:Food     200.00 CNY
  Assets:Bank
2026-12-05 * "refund"
  Expenses:Food     -20.00 CNY
  Assets:Bank
2026-12-06 * "a room"
  Expenses:Travel:Hotel  10.00 CNY
  Assets:Bank
2026-12-07 * "home"
  Expenses:Home       5.00 CNY
  Expenses:Home:Rent 300.00 CNY
  Assets:Bank
2026-12-08 * "no price for these"
  Expenses:Food       7.00 USDT
  Assets:Bank
2026-12-10 * "pay"
  Income:Salary   -1000.00 CNY
  Assets:Bank
"#;

fn load(text: &str) -> Parsed {
    let files = Files(BTreeMap::from([(
        "/main.beancount".to_owned(),
        text.to_owned(),
    )]));
    adzuki_engine::Db::new("/main.beancount", files)
        .load(Stage::Full)
        .ledger
}

fn ask(text: &str, time: &str, conversion: &str, lang: Lang) -> Result<Statement, Problem> {
    let ledger = load(text);
    let query = Query {
        time: time.to_owned(),
        conversion: conversion.to_owned(),
        interval: "month".to_owned(),
        ..Query::default()
    };
    let today = Date::new(2026, 12, 31).unwrap();
    let facts = Facts::new(&ledger);
    statement(
        &ledger,
        &facts,
        Report::IncomeStatement,
        &query,
        (lang, today),
    )
}

fn december() -> Statement {
    ask(TEXT, "2026-12", "CNY", Lang::En).unwrap()
}

fn read(all: &[Amount]) -> Vec<String> {
    let one = |a: &Amount| format!("{} {}", a.text(), a.currency);
    all.iter().map(one).collect()
}

fn row<'a>(s: &'a Statement, name: &str) -> &'a Row {
    let mut rows = s.sections.iter().flat_map(|s| &s.rows);
    rows.find(|r| r.name == name)
        .unwrap_or_else(|| panic!("no {name}"))
}

fn first(r: &Row) -> String {
    r.cells[0].as_ref().unwrap().amount.text()
}

#[test]
fn what_was_earned_spent_and_left() {
    let s = december();
    assert_eq!(s.main, ["CNY"]);
    assert_eq!(s.since.as_deref(), Some("2026-11"));
    let stat = |kind| s.stats.iter().find(|x| x.kind == kind).unwrap();
    // 200 - 20 + 30 HKD at 0.8, 10, 5 and 300; the dollars without a price said beside them
    let spent = stat(StatKind::Expenses);
    assert_eq!(read(&spent.amounts), ["519.00 CNY"]);
    assert_eq!(read(&spent.besides), ["7.00 USDT"]);
    assert_eq!(spent.change[0].signed(), "+469.00");
    assert_eq!(read(&stat(StatKind::Income).amounts), ["1,000.00 CNY"]);
    assert_eq!(stat(StatKind::Income).change[0].signed(), "0.00");
    let left = stat(StatKind::Net);
    assert_eq!(read(&left.amounts), ["481.00 CNY"]);
    assert_eq!(read(&left.besides), ["\u{2212}7.00 USDT"]);
    assert_eq!(left.change[0].signed(), "\u{2212}469.00");
}

/// A rate written in an entry isn't a price, unless the ledger has `implicit_prices`: 30 HKD are 24 CNY, not 25.
#[test]
fn the_rate_of_an_exchange_is_no_price_without_the_plugin() {
    assert_eq!(first(row(&december(), "Food")), "204.00");
    let with = format!("plugin \"beancount.plugins.implicit_prices\"\n{TEXT}");
    let s = ask(&with, "2026-12", "CNY", Lang::En).unwrap();
    assert_eq!(first(row(&s, "Food")), "205.00");
}

#[test]
fn accounts_as_a_tree() {
    let s = december();
    let spent = &s.sections[0];
    assert_eq!(
        (&*spent.account, &s.leading),
        ("Expenses", &vec!["Expenses".to_owned()])
    );
    let rows: Vec<_> = (spent.rows.iter())
        .map(|r| (&*r.name, r.depth, r.own, r.parent, first(r)))
        .collect();
    assert_eq!(
        rows,
        [
            ("Home", 0, false, true, "305.00".to_owned()),
            // the account's own postings have no name: each page has a word for them
            ("", 1, true, false, "5.00".to_owned()),
            ("Rent", 1, false, false, "300.00".to_owned()),
            ("Food", 0, false, false, "204.00".to_owned()),
            // one that only holds another is joined to it
            ("Travel:Hotel", 0, false, false, "10.00".to_owned()),
        ]
    );
    // against the longest on the page, the salary
    assert!((row(&s, "Home").share - 30.5).abs() < 1e-9);
    assert!(s.sections.iter().flat_map(|s| &s.rows).all(|r| r.known));
    // a common word in the language asked for
    let zh = ask(TEXT, "2026-12", "CNY", Lang::Zh).unwrap();
    assert_eq!(first(row(&zh, "餐饮")), "204.00");
}

#[test]
fn a_budget_counts_what_has_a_price() {
    let s = december();
    let [b] = s.budgets.as_slice() else {
        panic!("{:?}", s.budgets)
    };
    assert_eq!(read(std::slice::from_ref(&b.spent)), ["204.00 CNY"]);
    assert_eq!(read(std::slice::from_ref(&b.left)), ["106.00 CNY"]);
    assert_eq!(read(&b.uncounted), ["7.00 USDT"]);
    assert!(!b.over && (b.share - 204.0 / 3.1).abs() < 1e-9);
}

#[test]
fn a_chart_adds_up_to_the_figures() {
    let s = ask(TEXT, "2026", "CNY", Lang::En).unwrap();
    let [p] = s.points.as_slice() else {
        panic!("one currency")
    };
    assert_eq!(
        read(&p.flow),
        ["2,000.00 CNY", "569.00 CNY", "1,431.00 CNY"]
    );
    let at = |kind| p.columns.iter().position(|c| c.kind == kind).unwrap();
    for (i, want) in p.flow.iter().enumerate() {
        let sum = (p.rows.iter()).fold(Decimal::ZERO, |n, r| n + r.cells[i].exact);
        assert_eq!(sum, want.exact);
    }
    let november = &p.rows[10];
    assert_eq!(november.cells[at(ColumnKind::Net)].text(), "950.00");
    assert_eq!(november.cells[at(ColumnKind::Budget)].text(), "310.00");
}

#[test]
fn a_column_for_each_of_more_than_two_currencies() {
    let text =
        format!("{TEXT}\n2026-12-11 * \"dollars\"\n  Expenses:Food  3.00 USD\n  Assets:Bank\n");
    let s = ask(&text, "2026-12", "units", Lang::En).unwrap();
    assert!(s.is_wide());
    assert_eq!(s.main, ["CNY", "HKD", "USD"]);
    let food = row(&s, "Food").cells.iter().flatten();
    let food: Vec<Amount> = food.map(|c| c.amount.clone()).collect();
    assert_eq!(read(&food), ["180.00 CNY", "30.00 HKD", "3.00 USD"]);
    assert!(s.stats.iter().all(|x| x.change.len() == 1));
    // what has no column is in a table of its own
    let others = s.others.unwrap();
    let roots: Vec<&str> = others.roots.iter().map(|r| &*r.0).collect();
    assert_eq!(roots, ["Income", "Expenses"]);
    assert_eq!(others.rows[0].currency, "USDT");
    assert_eq!(others.rows[1].name, "Food");
}

#[test]
fn no_numbers_of_a_ledger_that_is_not_all_there() {
    let text = format!("include \"gone.beancount\"\n{TEXT}");
    let Err(Problem::Incomplete(files)) = ask(&text, "", "CNY", Lang::En) else {
        panic!("totals of part of a ledger");
    };
    assert_eq!(files.len(), 1);
    assert_eq!(ask(TEXT, "whenever", "CNY", Lang::En), Err(Problem::Time));
    assert!(ask(TEXT, "2030", "CNY", Lang::En).unwrap().is_empty());
}

/// As Rava's pages without a conversion: what was paid, not how many shares there are.
#[test]
fn at_cost_unless_asked_otherwise() {
    let text = "2026-01-01 open Assets:Stock\n2026-01-01 open Assets:Bank\n\
                2026-01-02 * \"buy\"\n  Assets:Stock  2 HOOL {10 CNY}\n  Assets:Bank\n";
    let ledger = load(text);
    let today = Date::new(2026, 12, 31).unwrap();
    let ask = |conversion: &str| {
        let query = Query {
            conversion: conversion.to_owned(),
            ..Query::default()
        };
        let facts = Facts::new(&ledger);
        statement(
            &ledger,
            &facts,
            Report::BalanceSheet,
            &query,
            (Lang::En, today),
        )
        .unwrap()
    };
    assert_eq!(first(row(&ask(""), "Stock")), "20");
    assert_eq!(ask(""), ask("at_cost"));
    assert_ne!(ask(""), ask("units"));
}

/// Only CNY has a column. HKD is even at the bank, whose two accounts are not; USD has accounts on both sides that
/// make nothing together; the card holds MOP of its own and under it.
const NARROW: &str = r#"
option "operating_currency" "CNY"
2026-01-01 open Assets:Bank
2026-01-01 open Assets:Bank:Near
2026-01-01 open Assets:Bank:Far
2026-01-01 open Assets:Cash
2026-01-01 open Assets:Shares
2026-01-01 open Liabilities:Card
2026-01-01 open Liabilities:Card:Extra
2026-01-01 open Income:Salary
2026-01-01 open Expenses:Digital
2026-11-02 * "pay"
  Income:Salary  -900.00 CNY
  Assets:Bank:Near
2026-11-20 * "last month's"
  Expenses:Digital  8.00 USD
  Assets:Bank:Near
2026-12-01 * "between two"
  Assets:Bank:Near  50.00 HKD
  Assets:Bank:Far  -50.00 HKD
2026-12-02 * "online"
  Expenses:Digital  158.02 USD
  Assets:Bank:Near  -158.02 USD
2026-12-03 * "there"
  Expenses:Digital  83.98 MOP
  Liabilities:Card  -60.00 MOP
  Liabilities:Card:Extra
2026-12-04 * "at the bank itself"
  Expenses:Digital  10.00 CNY
  Assets:Bank
2026-12-05 * "shares"
  Assets:Shares  2 STK {100.00 CNY}
  Assets:Bank:Near
2026-12-10 price STK 130.00 CNY
"#;

fn each(report: Report, time: &str, conversion: &str) -> (Statement, Vec<Tree>, Statement) {
    let ledger = load(NARROW);
    let query = Query {
        time: time.to_owned(),
        conversion: conversion.to_owned(),
        ..Query::default()
    };
    let now = (Lang::En, Date::new(2026, 12, 31).unwrap());
    let facts = Facts::new(&ledger);
    let (page, trees) = by_currency(&ledger, &facts, report, &query, now).unwrap();
    let plain = statement(&ledger, &facts, report, &query, now).unwrap();
    (page, trees, plain)
}

/// The rows as they are read, two spaces for each level.
fn lines(trees: &[Tree], currency: &str) -> Vec<String> {
    let t = trees.iter().find(|t| t.currency == currency).unwrap();
    let text = |c: &[Option<Cell>]| {
        assert_eq!(c.len(), 1);
        let a = c[0].as_ref().unwrap();
        assert_eq!(a.amount.currency, currency);
        let gain = a.gain.as_ref().map(|g| format!(" ({})", g.amount.signed()));
        a.amount.text() + &gain.unwrap_or_default()
    };
    let mut out = Vec::new();
    for s in &t.sections {
        out.push(format!("{} {}", s.account, text(&s.total)));
        for r in &s.rows {
            let name = if r.own { "(own)" } else { &r.name };
            let fold = if r.parent { "+" } else { "" };
            let in_by = "  ".repeat(r.depth + 1);
            out.push(format!("{in_by}{fold}{name} {}", text(&r.cells)));
        }
    }
    out
}

#[test]
fn one_currency_at_a_time_leaves_none_out() {
    let (page, trees, plain) = each(Report::TrialBalance, "", "units");
    // the operating currency, then those of the most accounts
    let order: Vec<&str> = trees.iter().map(|t| &*t.currency).collect();
    assert_eq!(order, ["CNY", "MOP", "HKD", "USD", "STK"]);
    assert_eq!(page.main, order);
    assert!(page.others.is_none() && plain.others.is_some());
    // both sides of what comes to nothing
    assert_eq!(
        lines(&trees, "USD"),
        [
            "Assets \u{2212}166.02",
            "  +Bank \u{2212}166.02",
            "    Near \u{2212}166.02",
            "Expenses 166.02",
            "  Digital 166.02",
        ]
    );
    // a parent of two that are even is there, at nothing
    assert_eq!(
        lines(&trees, "HKD"),
        [
            "Assets 0.00",
            "  +Bank 0.00",
            "    Far \u{2212}50.00",
            "    Near 50.00"
        ]
    );
    // the account's own postings beside those under it
    let mop = lines(&trees, "MOP");
    assert_eq!(
        mop.iter().filter(|l| l.contains("60.00")).count(),
        1,
        "{mop:?}"
    );
    assert!(mop.iter().any(|l| l.contains("(own)")), "{mop:?}");
    assert!(mop.iter().any(|l| l.contains("+Card 83.98")), "{mop:?}");
    assert_eq!(trees[3].zero.text(), "0.00");
}

#[test]
fn one_currency_says_the_same_as_the_whole() {
    for report in [
        Report::IncomeStatement,
        Report::BalanceSheet,
        Report::TrialBalance,
    ] {
        for conversion in ["at_cost", "at_value", "units", "CNY"] {
            let (page, trees, plain) = each(report, "", conversion);
            for (k, t) in trees.iter().enumerate() {
                for s in &t.sections {
                    let whole = page.sections.iter().find(|x| x.account == s.account);
                    let whole = whole.unwrap();
                    let of = |r: &Row| {
                        whole
                            .rows
                            .iter()
                            .find(|x| (&x.account, x.own) == (&r.account, r.own))
                    };
                    for r in &s.rows {
                        let there = of(r).unwrap();
                        assert_eq!((r.depth, &r.name), (there.depth, &there.name));
                        match &there.cells[k] {
                            Some(c) => assert_eq!(r.cells[0].as_ref(), Some(c)),
                            None => assert!(
                                r.parent && r.cells[0].as_ref().unwrap().amount.exact.is_zero()
                            ),
                        }
                    }
                    // and no row with an amount of it is missing, but one said twice
                    for there in whole.rows.iter().filter(|r| r.cells[k].is_some()) {
                        assert!(
                            s.rows.iter().any(|r| r.account == there.account),
                            "{} in {}",
                            there.account,
                            t.currency
                        );
                    }
                }
            }
            // what Rava shows beside the sections is among them
            for o in plain.others.iter().flat_map(|o| &o.rows) {
                assert!(
                    trees.iter().any(|t| t.currency == o.currency),
                    "{}",
                    o.currency
                );
            }
        }
    }
    let (_, trees, _) = each(Report::BalanceSheet, "", "at_value");
    let cny = lines(&trees, "CNY");
    assert!(
        cny.iter().any(|l| l.contains("Shares 260.00 (+60.00)")),
        "{cny:?}"
    );
}

/// A page of several columns says how the first changed and no more; one read by currency says each.
#[test]
fn every_currency_has_its_change() {
    let (page, ..) = each(Report::IncomeStatement, "2026-12", "at_cost");
    let spent = page
        .stats
        .iter()
        .find(|s| s.kind == StatKind::Expenses)
        .unwrap();
    let of = |c: &str| {
        spent
            .change
            .iter()
            .find(|a| a.currency == c)
            .unwrap()
            .signed()
    };
    assert_eq!(
        (of("USD"), of("MOP"), of("CNY")),
        ("+150.02".into(), "+83.98".into(), "+10.00".into())
    );
    assert!(page.is_wide());
}
