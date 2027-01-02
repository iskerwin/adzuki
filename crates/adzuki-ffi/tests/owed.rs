//! The payees, the claims, the people, pay and the documents, as an app gets them.

use std::collections::BTreeMap;
use std::sync::Arc;

use adzuki_ffi::{
    FileSource, LedgerDb, LedgerSnapshot, PageAmount, PageLanguage, SourceError, StatementQuery,
    WalkDir,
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
2026-01-01 open Assets:Bank
2026-01-01 open Assets:Claims
2026-01-01 open Assets:People
2026-01-01 open Assets:Employer
2026-01-01 open Income:Salary:Base
2026-01-01 open Income:Salary:Deduction
2026-01-01 open Expenses:Trip
2026-01-01 open Expenses:Government:IncomeTax
2026-01-01 custom "adzuki-report" "claims" Assets:Claims
2026-01-01 custom "adzuki-report" "people" Assets:People
2026-01-01 custom "adzuki-report" "employer" Assets:Employer

2026-11-01 * "Rail" "ticket" #reimbursed ^reimburse-20261101
  Assets:Claims  100.50 CNY
    category: "Expenses:Trip"
  Assets:Bank

2026-11-09 * "Firm" "paid" #reimbursement ^reimburse-20261101
  Assets:Bank  60.25 CNY
  Assets:Claims

2026-12-20 * "Inn" "room" ^room
  Assets:Claims  80.00 CNY
  Assets:Bank

2026-12-20 document Assets:Claims "/l/room.pdf" ^room #paper

2026-12-21 * "Ann" "lunch"
  Assets:People  30.00 CNY
    person: "Ann"
  Assets:Bank

2026-11-28 * "Firm" "pay" ^salary-firm-202611
  Income:Salary:Base  -1000.00 CNY
  Income:Salary:Deduction  100.00 CNY
  Expenses:Government:IncomeTax  10.00 CNY
  Assets:Bank  800.00 CNY
  Assets:Employer  90.00 CNY

2026-12-22 * "Rail" "own ticket"
  Expenses:Trip  40.00 CNY
  Assets:Bank
"#;

const SETTINGS: &str = r#"{"main": "main.bean", "payslips": [{"employer": "Firm", "account": "", "items": [
  {"name": "Base", "account": "Income:Salary:Base"},
  {"name": "Fund", "account": "Income:Salary:Deduction", "deduct": true}]}]}"#;

fn shown() -> Arc<LedgerSnapshot> {
    let files = BTreeMap::from([(MAIN.to_owned(), TEXT.to_owned())]);
    let db = LedgerDb::new(MAIN.to_owned(), Arc::new(Files(files)));
    db.load_snapshot(0).snapshot
}

fn texts(all: &[PageAmount]) -> Vec<&str> {
    all.iter().map(|a| a.text.as_str()).collect()
}

const ENGLISH: PageLanguage = PageLanguage::English;

#[test]
fn a_payee_has_its_months_and_last_entries() {
    let all = shown()
        .payees(StatementQuery::default(), None, ENGLISH, TODAY.to_owned())
        .unwrap();
    let rail = &all[0];
    assert_eq!((rail.name.as_str(), rail.count), ("Rail", 2));
    assert_eq!(texts(&rail.spent), ["40.00"]);
    assert_eq!(rail.filter, "payee:\"^Rail$\"");
    let months: Vec<_> = rail.months.iter().map(|m| &*m.date).collect();
    assert_eq!(months, ["2026-11", "2026-12"]);
    assert_eq!(rail.recent[0].narration, "own ticket");
    assert!(rail.recent[0].entry.as_ref().unwrap().line > 0);
}

#[test]
fn a_claim_is_open_until_it_is_paid() {
    let s = shown();
    let all = s.claims(None, ENGLISH, TODAY.to_owned()).unwrap();
    assert_eq!(all.accounts, ["Assets:Claims"]);
    assert_eq!((all.waiting.len(), texts(&all.totals)), (1, vec!["80.00"]));
    assert_eq!(all.next, "reimburse-20261231");
    assert_eq!((&*all.payer, &*all.into), ("Firm", "Assets:Bank"));
    let one = &all.batches[0];
    assert!(one.owed && !one.settled && !one.left);
    assert_eq!(one.open.text, "40.25");
    let claim = |link: &str| s.claim(link.to_owned(), None, ENGLISH, TODAY.to_owned());
    let sheet = claim(&one.link).unwrap().unwrap();
    assert_eq!((sheet.lines.len(), sheet.back.len()), (1, 1));
    assert_eq!(sheet.lines[0].category, "Expenses:Trip");
    assert_eq!((&*sheet.lines[0].other, &*sheet.payer), ("Bank", "Firm"));
    assert!(claim("reimburse-none").unwrap().is_none());
}

#[test]
fn people_and_an_employer_owe() {
    let all = shown().people(None, ENGLISH, TODAY.to_owned()).unwrap();
    assert!(all.lending);
    assert_eq!(all.people[0].name, "Ann");
    assert_eq!(texts(&all.people[0].owes), ["30.00"]);
    let month = &all.employer[0];
    assert_eq!(
        (&*month.link, &*month.amount.text),
        ("salary-firm-202611", "90.00")
    );
    assert!(!month.owed);
    assert_eq!(month.into, "Assets:Bank");
}

#[test]
fn pay_is_added_up_by_year() {
    let s = shown();
    assert!(s.pay(None, ENGLISH, TODAY.to_owned()).unwrap().is_none());
    let pay = s.pay(Some(SETTINGS.to_owned()), ENGLISH, TODAY.to_owned());
    let pay = pay.unwrap().unwrap();
    let slip = &pay.slips[0];
    assert_eq!((&*slip.slug, &*slip.month), ("firm", "2026-11"));
    let values: Vec<_> = slip.items.iter().map(|i| &*i.value).collect();
    assert_eq!(values, ["1000.00", "100.00"]);
    let year = &pay.years[0];
    assert_eq!((year.year, year.months), (2026, 1));
    assert_eq!(texts(&year.gross), ["1,000.00"]);
    assert_eq!(texts(&year.net), ["890.00"]);
}

#[test]
fn a_document_names_its_entry() {
    let all = shown()
        .documents(StatementQuery::default(), ENGLISH, TODAY.to_owned())
        .unwrap();
    assert_eq!((&*all[0].name, all[0].tags.len()), ("room.pdf", 1));
    assert_eq!(all[0].entries[0].payee, "Inn");
}
