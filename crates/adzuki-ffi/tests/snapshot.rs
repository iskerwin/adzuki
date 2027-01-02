//! A snapshot is one load for good: the numbers an app shows are those of the ledger it loaded with them.

use std::collections::BTreeMap;
use std::sync::Arc;

use adzuki_ffi::{
    FileSource, LedgerDb, LedgerSnapshot, PageLanguage, SourceError, Statement,
    StatementFigureKind, StatementProblem, StatementQuery, StatementReport, WalkDir,
};

struct Files(BTreeMap<String, String>);

impl FileSource for Files {
    fn read(&self, path: String) -> Result<String, SourceError> {
        self.0.get(&path).cloned().ok_or(SourceError::NotFound)
    }
    fn glob(&self, _: String) -> Result<Vec<String>, SourceError> {
        Ok(Vec::new())
    }
    fn exists(&self, path: String) -> bool {
        self.0.contains_key(&path)
    }
    fn walk(&self, _: String) -> Result<Vec<WalkDir>, SourceError> {
        Ok(Vec::new())
    }
}

const MAIN: &str = "/l/main.bean";

fn text(lunch: &str) -> String {
    format!(
        "option \"operating_currency\" \"CNY\"\n2026-01-01 open Assets:Cash\n2026-01-01 open Expenses:Food\n\
         2026-01-01 open Income:Salary\n2026-11-02 * \"pay\"\n  Income:Salary  -100 CNY\n  Assets:Cash\n\
         2026-12-02 * \"lunch\"\n  Expenses:Food  {lunch} CNY\n  Assets:Cash\n"
    )
}

fn db(text: String) -> Arc<LedgerDb> {
    LedgerDb::new(
        MAIN.to_owned(),
        Arc::new(Files(BTreeMap::from([(MAIN.to_owned(), text)]))),
    )
}

fn ask(s: &LedgerSnapshot, time: &str) -> Result<Statement, StatementProblem> {
    let query = StatementQuery {
        time: time.to_owned(),
        ..StatementQuery::default()
    };
    s.statement(
        StatementReport::IncomeStatement,
        query,
        PageLanguage::Chinese,
        "2026-12-31".to_owned(),
    )
}

fn spent(s: &LedgerSnapshot) -> String {
    let s = ask(s, "2026-12").unwrap();
    let of = |k| s.figures.iter().find(|f| f.kind == k).unwrap();
    of(StatementFigureKind::Expenses).amounts[0].text.clone()
}

#[test]
fn a_check_before_a_save_changes_no_page() {
    let db = db(text("1234.50"));
    let shown = db.load_snapshot(0).snapshot;
    // what is checked and then refused, after the page was first asked for and before
    let unasked = db.load_snapshot(0).snapshot;
    assert_eq!(spent(&shown), "1,234.50");
    db.set_file(MAIN.to_owned(), text("99.00"));
    let checked = db.load_snapshot(unasked.generation());
    assert_eq!(spent(&shown), "1,234.50");
    assert_eq!(spent(&unasked), "1,234.50");
    assert_eq!(spent(&checked.snapshot), "99.00");
    assert_eq!(checked.snapshot.generation(), unasked.generation() + 1);
    // and it outlives the ledger it came from
    drop(db);
    assert_eq!(spent(&shown), "1,234.50");
}

#[test]
fn the_bytes_are_those_of_load_delta() {
    let (a, b) = (db(text("5")), db(text("5")));
    assert_eq!(a.load_snapshot(0).delta, b.load_delta(0));
    for db in [&a, &b] {
        db.set_file(MAIN.to_owned(), text("6"));
    }
    assert_eq!(a.load_snapshot(1).delta, b.load_delta(1));
    // one and the other count together
    assert_eq!(a.load_delta(2), b.load_snapshot(2).delta);
}

#[test]
fn a_report_is_sent_as_it_is_read() {
    let snapshot = db(text("30")).load_snapshot(0).snapshot;
    let s = ask(&snapshot, "2026-12").unwrap();
    assert_eq!(s.since.as_deref(), Some("2026-11"));
    let net = &s.figures[0];
    assert_eq!(net.amounts[0].exact, "-30");
    assert_eq!(net.amounts[0].text, "\u{2212}30");
    assert_eq!(net.change[0].signed, "\u{2212}130");
    let food = &s.sections[0].rows[0];
    assert_eq!((&*food.account, &*food.name), ("Expenses:Food", "餐饮"));
    let year = ask(&snapshot, "2026").unwrap();
    let times: Vec<&str> = year.charts[0].points.iter().map(|p| &*p.time).collect();
    assert_eq!(times[10..], ["2026-11", "2026-12"]);
    assert_eq!(year.charts[0].points[10].last, "2026-11-30");
}

#[test]
fn a_problem_is_no_empty_report() {
    let broken = db(format!("include \"gone.bean\"\n{}", text("30")));
    let Err(StatementProblem::Incomplete { files }) =
        ask(&broken.load_snapshot(0).snapshot, "2026")
    else {
        panic!("totals of part of a ledger");
    };
    assert_eq!(files.len(), 1);
    let whole = db(text("30")).load_snapshot(0).snapshot;
    assert_eq!(ask(&whole, "whenever"), Err(StatementProblem::Time));
    let on = |today: &str| {
        whole.statement(
            StatementReport::BalanceSheet,
            StatementQuery::default(),
            PageLanguage::English,
            today.to_owned(),
        )
    };
    assert!(on("2026-12-31").is_ok());
    for bad in ["", "2026-02-30", "2026-1-1", "2026-12-31-1"] {
        assert!(
            matches!(on(bad), Err(StatementProblem::Today { .. })),
            "{bad}"
        );
    }
}
