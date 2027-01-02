//! The overview and what waits today, as an app gets them.

use std::collections::BTreeMap;
use std::sync::Arc;

use adzuki_ffi::{
    BillStanding, FileSource, LedgerDb, LedgerSnapshot, NoticeKind, Overview, OverviewFactKind,
    OverviewQuery, PageLanguage, SourceError, StatementProblem, WaitingTodo, WalkDir,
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
const TODAY: &str = "2026-12-31";

const TEXT: &str = r#"option "operating_currency" "CNY"
option "operating_currency" "HKD"
2026-01-01 open Assets:Bank
2026-01-01 open Assets:Old
2026-01-01 open Liabilities:Card:Blue CNY
  name: "Blue"
  statement_day: 5
  due_day: 23
2026-01-01 open Income:Salary
2026-01-01 open Expenses:Food
2026-01-01 open Expenses:Travel
2026-11-01 price HKD 0.90 CNY

2026-11-02 * "Work" "pay"
  Income:Salary  -1000.00 CNY
  Assets:Bank

2026-11-20 * "Cafe" "lunch"
  Expenses:Food  100.00 CNY
  Liabilities:Card:Blue

2026-12-02 * "Work" "pay"
  Income:Salary  -1000.00 CNY
  Assets:Bank

2026-12-20 * "Cafe" "lunch"
  Expenses:Food  150.00 CNY
  Assets:Bank

2026-12-20 * "Cafe" "lunch"
  Expenses:Food  150.00 CNY
  Assets:Bank

2026-12-21 * "Hotel" "trip"
  Expenses:Travel  500.00 HKD
  Assets:Old
"#;

fn loaded(text: &str) -> Arc<LedgerSnapshot> {
    let files = Files(BTreeMap::from([(MAIN.to_owned(), text.to_owned())]));
    LedgerDb::new(MAIN.to_owned(), Arc::new(files))
        .load_snapshot(0)
        .snapshot
}

fn ask(time: &str, settings: Option<&str>) -> Overview {
    let query = OverviewQuery {
        time: time.to_owned(),
        settings: settings.map(str::to_owned),
        ..OverviewQuery::default()
    };
    let all = loaded(TEXT).overview(query, PageLanguage::Chinese, TODAY.to_owned());
    all.unwrap().unwrap()
}

#[test]
fn a_month_is_said_in_the_first_currency() {
    let o = ask("", None);
    assert_eq!(
        (&*o.time, o.month, o.year, o.going),
        ("2026-12", true, false, true)
    );
    assert_eq!((o.since.as_deref(), o.same_days), (Some("2026-11"), false));
    let text = |i: usize| {
        let f = &o.figures[i];
        (&*f.amounts[0].text, &*f.change[0].signed)
    };
    // 300 and 500 HKD at 0.9
    assert_eq!(text(0), ("750.00", "+650.00"));
    assert_eq!(o.figures[0].parts[0].text, "500.00");
    assert_eq!(text(1), ("1,000.00", "0.00"));
    assert_eq!(text(2), ("250.00", "−650.00"));
    assert_eq!(text(3).0, "1,150.00");
    assert_eq!(o.kept.as_deref(), Some("25%"));
    let top = &o.categories[0].top;
    let said: Vec<_> = (top.iter())
        .map(|r| (&*r.account, &*r.amount.text, &*r.share_text))
        .collect();
    assert_eq!(
        said,
        [
            ("Expenses:Travel", "450.00", "60%"),
            ("Expenses:Food", "300.00", "40%")
        ]
    );
    let cafe = o.payees[0].top.iter().find(|r| r.name == "Cafe").unwrap();
    assert_eq!(
        (cafe.count, cafe.filter.as_deref()),
        (2, Some("payee:\"^Cafe$\""))
    );
    // the twelve months up to this one; a month has neither facts nor largest expenses
    assert_eq!(o.charts[0].points.len(), 12);
    assert!(o.facts.is_empty() && o.largest.is_empty());
}

#[test]
fn a_year_has_its_facts_and_largest() {
    let o = ask("2026", None);
    assert!(o.year && !o.month);
    let dearest = o.facts.iter().find(|f| f.kind == OverviewFactKind::Dearest);
    assert_eq!(dearest.unwrap().month, "2026-12");
    let first = &o.largest[0];
    assert_eq!((&*first.name, &*first.amount.text), ("Hotel", "450.00"));
    assert_eq!(
        (&*first.entry.file, &*first.entry.date),
        (MAIN, "2026-12-21")
    );
    let line = TEXT.lines().nth(first.entry.line as usize - 1).unwrap();
    assert!(line.contains("Hotel"), "{line}");
}

#[test]
fn the_settings_are_those_given_now() {
    let out = Some(r#"{"networth_exclude": ["Liabilities"]}"#);
    assert_eq!(ask("", out).figures[3].amounts[0].text, "1,250.00");
}

#[test]
fn what_waits_is_marked_once_looked_at() {
    let s = loaded(TEXT);
    let waiting = |set: Option<String>| {
        s.waiting(set, PageLanguage::Chinese, TODAY.to_owned())
            .unwrap()
    };
    let w = waiting(None);
    let WaitingTodo::Bill {
        title,
        standing,
        due,
        left,
        ..
    } = &w.todo[0]
    else {
        panic!("{:?}", w.todo)
    };
    assert_eq!(
        (&**title, *standing, &**due),
        ("Blue", BillStanding::Late, "2026-12-23")
    );
    assert_eq!(left.text, "100.00");
    let twice = &w.notices[0];
    assert_eq!(
        (twice.kind, twice.times, twice.fine),
        (NoticeKind::MaybeTwice, 2, false)
    );
    assert_eq!(twice.entries.len(), 2);
    assert_ne!(twice.entries[0].line, twice.entries[1].line);
    let set = format!("{{\"alerts_confirmed\": [{:?}]}}", twice.id);
    assert!(
        waiting(Some(set))
            .notices
            .iter()
            .any(|n| n.id == twice.id && n.fine)
    );
}

#[test]
fn a_ledger_not_read_whole_has_no_overview() {
    let s = loaded(&format!("include \"gone.bean\"\n{TEXT}"));
    let all = s.overview(
        OverviewQuery::default(),
        PageLanguage::English,
        TODAY.to_owned(),
    );
    assert!(matches!(all, Err(StatementProblem::Incomplete { .. })));
}
