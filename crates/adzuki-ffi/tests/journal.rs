//! The accounts, one account, the journal and its calendar, as an app gets them.

use std::collections::BTreeMap;
use std::sync::Arc;

use adzuki_ffi::{
    AccountFigureKind, AccountHolder, AccountLook, AccountPage, BillStanding, FileSource, Journal,
    JournalCategory, JournalKind, JournalQuery, LedgerDb, LedgerSnapshot, PageLanguage,
    SourceError, StatementProblem, WalkDir,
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
2026-01-01 open Assets:Bank:Main
2026-01-01 open Assets:Bank:Spare
2026-01-01 open Liabilities:Card:Blue CNY
  name: "Blue"
  statement_day: 5
  due_day: 23
2026-01-01 open Income:Salary
2026-01-01 open Expenses:Food
2026-01-01 open Expenses:Food:Cafe
2026-01-01 custom "budget" Expenses:Food "monthly" 200.00 CNY

2026-11-02 * "Work" "pay"
  Income:Salary  -1000.00 CNY
  Assets:Bank:Main

2026-11-20 * "Cafe" "lunch" #team ^trip
  Expenses:Food:Cafe  100.00 CNY
  Liabilities:Card:Blue

2026-12-03 * "Cafe" "sent back"
  Expenses:Food:Cafe  -30.00 CNY
  Assets:Bank:Main

2026-12-20 ! "Market" "dinner"
  Expenses:Food  250.00 CNY
  Assets:Bank:Main

2026-12-21 * "to the spare"
  Assets:Bank:Spare  80.00 CNY
  Assets:Bank:Main

2026-12-22 balance Assets:Bank:Main  705.00 CNY
"#;

fn loaded(text: &str) -> Arc<LedgerSnapshot> {
    let files = Files(BTreeMap::from([(MAIN.to_owned(), text.to_owned())]));
    LedgerDb::new(MAIN.to_owned(), Arc::new(files))
        .load_snapshot(0)
        .snapshot
}

fn query(time: &str) -> JournalQuery {
    JournalQuery {
        time: time.to_owned(),
        most: 50,
        ..JournalQuery::default()
    }
}

fn journal(q: JournalQuery) -> Journal {
    let all = loaded(TEXT).journal(q, PageLanguage::English, TODAY.to_owned());
    all.unwrap()
}

fn account(name: &str, look: AccountLook, q: JournalQuery) -> Option<AccountPage> {
    let all = loaded(TEXT).account(
        name.to_owned(),
        look,
        q,
        PageLanguage::English,
        TODAY.to_owned(),
    );
    all.unwrap()
}

#[test]
fn accounts_stand_by_group_with_what_they_hold() {
    let all = loaded(TEXT)
        .accounts(None, PageLanguage::English, TODAY.to_owned())
        .unwrap();
    let holders = || all.groups.iter().flat_map(|g| &g.accounts);
    let of = |name: &str| -> &AccountHolder { holders().find(|a| a.account == name).unwrap() };
    assert_eq!(of("Assets:Bank:Main").holds[0].text, "700.00");
    let card = of("Liabilities:Card:Blue");
    assert!(card.card && !card.closed && !card.empty);
    let bill = card.bill.as_ref().unwrap();
    assert_eq!(
        (bill.standing, &*bill.due, &bill.left),
        (BillStanding::Late, "2026-12-23", &None)
    );
    assert!(of("Assets:Bank:Spare").bill.is_none());
    assert!(all.unopened.is_empty());
    assert_eq!(all.to_check, ["Liabilities:Card:Blue"]);
}

#[test]
fn a_journal_says_what_each_entry_is() {
    let j = journal(query("2026-12"));
    // the newest first; what sums up the time before is there too, as on Rava's page
    let own: Vec<_> = j
        .items
        .iter()
        .filter(|i| !i.sums && i.kind != JournalKind::Open)
        .collect();
    assert_eq!(j.total as usize, j.items.len());
    assert_eq!(own[0].kind, JournalKind::Balance);
    assert_eq!(own[0].accounts, ["Assets:Bank:Main"]);
    assert_eq!(own[0].checked.as_ref().unwrap().text, "705.00");
    assert_eq!(own[0].off.as_ref().unwrap().text, "−5.00");
    let said: Vec<_> = (own[1..].iter())
        .map(|i| (i.category.unwrap(), &*i.change[0].text))
        .collect();
    assert_eq!(
        said,
        [
            (JournalCategory::Moved, "80.00"),
            (JournalCategory::Spent, "250.00"),
            (JournalCategory::Refunded, "30.00")
        ]
    );
    // opening the accounts is there too, with what the ledger says of them
    let blue = (j.items.iter()).find(|i| i.accounts == ["Liabilities:Card:Blue"]);
    let first = &blue.unwrap().notes[0];
    assert_eq!((&*first.key, &*first.value), ("name", "Blue"));
    assert_eq!((&*own[2].payee, &*own[2].flag), ("Market", "!"));
    assert_eq!(own[2].postings[0].units, "250.00");
    let line = TEXT.lines().nth(own[2].entry.line as usize - 1).unwrap();
    assert!(line.contains("dinner"), "{line}");
}

#[test]
fn a_journal_is_sent_in_parts() {
    let whole = journal(query("")).items;
    let part = |first, oldest| {
        journal(JournalQuery {
            first,
            most: 2,
            oldest,
            ..query("")
        })
    };
    assert_eq!(part(0, false).items, whole[..2]);
    assert_eq!(part(2, false).items, whole[2..4]);
    assert_eq!(part(0, false).total as usize, whole.len());
    let first: Vec<_> = whole.iter().rev().take(2).cloned().collect();
    assert_eq!(part(0, true).items, first);
    assert!(part(u32::MAX, false).items.is_empty());
}

#[test]
fn a_search_finds_only_what_was_entered() {
    let j = journal(JournalQuery {
        search: "cafe".to_owned(),
        ..query("2026-12")
    });
    assert_eq!((j.total, &*j.items[0].text), (1, "sent back"));
    let named = Some(r#"{"categories": {"titles": {"Expenses:Food": "Meals"}}}"#.to_owned());
    let j = journal(JournalQuery {
        search: "meals".to_owned(),
        settings: named,
        ..query("")
    });
    assert!(j.items.iter().any(|i| i.text == "dinner"), "{j:?}");
}

#[test]
fn a_month_has_six_weeks() {
    let month = |m: &str| {
        loaded(TEXT)
            .calendar(
                query(""),
                m.to_owned(),
                PageLanguage::English,
                TODAY.to_owned(),
            )
            .unwrap()
    };
    let m = month("");
    assert_eq!((&*m.month, m.days.len()), ("2026-12", 42));
    // 1 December 2026 is a Tuesday
    assert_eq!((m.days[0].number, &*m.days[0].date), (30, ""));
    assert_eq!(m.days[1].date, "2026-12-01");
    let day = |d: &str| m.days.iter().find(|x| x.date == d).unwrap();
    assert_eq!(day("2026-12-20").spent[0].text, "250.00");
    assert_eq!(
        (day("2026-12-20").spent_level, day("2026-12-21").count),
        (3, 1)
    );
    assert_eq!(m.spent[0].text, "220.00");
    assert!(month("2026-02").days.iter().all(|d| d.count == 0));
}

#[test]
fn an_account_has_its_figures_entries_and_budget() {
    let a = account("Expenses:Food", AccountLook::Journal, query("2026-12")).unwrap();
    let of = |k: AccountFigureKind| {
        let f = a.figures.iter().find(|f| f.kind == k).unwrap();
        &*f.amounts[0].text
    };
    assert_eq!(of(AccountFigureKind::Total), "220.00");
    assert_eq!(of(AccountFigureKind::Budget), "200.00");
    assert_eq!(of(AccountFigureKind::Left), "−20.00");
    assert_eq!(a.since.as_deref(), Some("2026-11"));
    assert_eq!(a.figures[0].change[0].signed, "+120.00");
    let entries: Vec<_> = (a.journal.items.iter())
        .filter(|i| i.kind == JournalKind::Transaction)
        .map(|i| (&*i.text, &*i.change[0].text, &*i.balance[0].text))
        .collect();
    assert_eq!(
        entries,
        [
            ("dinner", "250.00", "220.00"),
            ("sent back", "−30.00", "−30.00")
        ]
    );
    let below = a.below.unwrap();
    assert!(below.rows.iter().any(|r| r.account == "Expenses:Food:Cafe"));
    assert!(a.bill.is_none() && a.wide.is_none());
    assert!(account("Expenses:No", AccountLook::Journal, query("")).is_none());
}

#[test]
fn an_account_by_interval() {
    let q = JournalQuery {
        interval: "month".to_owned(),
        ..query("2026")
    };
    let a = account("Expenses:Food", AccountLook::Changes, q).unwrap();
    let w = a.wide.unwrap();
    assert_eq!(w.columns[0], "2026-12");
    assert!(a.journal.items.is_empty());
    let top = &w.rows[0].cells[0][0];
    assert_eq!(top.amount.as_ref().unwrap().text, "220.00");
    assert!(top.over);
}

#[test]
fn a_card_has_its_bill() {
    let a = account("Liabilities:Card:Blue", AccountLook::Journal, query("")).unwrap();
    let b = a.bill.unwrap();
    assert_eq!((b.standing, &*b.left.text), (BillStanding::Late, "100.00"));
    assert_eq!(a.title, "Blue");
}

#[test]
fn a_ledger_not_read_whole_has_no_journal() {
    let s = loaded(&format!("include \"gone.bean\"\n{TEXT}"));
    let all = s.journal(query(""), PageLanguage::English, TODAY.to_owned());
    assert!(matches!(all, Err(StatementProblem::Incomplete { .. })));
    let all = s.accounts(None, PageLanguage::English, TODAY.to_owned());
    assert!(matches!(all, Err(StatementProblem::Incomplete { .. })));
}
