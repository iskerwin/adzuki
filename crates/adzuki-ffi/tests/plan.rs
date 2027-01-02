//! The holdings, the lists and the plan, as an app gets them.

use std::collections::BTreeMap;
use std::sync::Arc;

use adzuki_ffi::{
    FileSource, GoalStanding, HoldingsBy, LedgerDb, LedgerSnapshot, PageAmount, PageLanguage,
    SourceError, StatementQuery, SubscriptionStatus, WalkDir,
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
2026-01-01 open Assets:Broker
2026-01-01 open Liabilities:Card
2026-01-01 open Income:Pay
2026-01-01 open Expenses:Video
2026-01-01 open Expenses:Food
2026-01-02 price FUND 12 CNY
2026-06-01 price FUND 15 CNY
2026-01-01 event "location" "Taipei"
2026-05-01 event "location" "Tainan"
2026-01-01 custom "budget" Expenses:Food "monthly" 800 CNY
2026-03-01 custom "budget" Expenses:Food "monthly" 900 CNY
2026-01-01 custom "goal" "Trip" Assets:Bank 100 CNY 2027-06-30
2026-01-25 custom "recurring" "Pay" "monthly" Assets:Bank 5000 CNY Income:Pay
2026-10-05 custom "subscription" "Film" "monthly" 30.00 CNY
  account: "Expenses:Video"
  funding: "Liabilities:Card"
  link: "sub-film"

2026-01-03 * "buy"
  Assets:Broker  10 FUND {10 CNY}
  Assets:Broker  5 FUND {12 CNY}
  Income:Pay

2026-10-05 * "Film" "" ^sub-film
  Expenses:Video  30.00 CNY
  Liabilities:Card

2026-11-05 * "Film" "" ^sub-film
  Expenses:Video  30.00 CNY
  Liabilities:Card

2026-12-25 * "Work" "pay"
  recurring: "Pay"
  recurring-date: 2026-12-25
  Assets:Bank  5000 CNY
  Income:Pay
"#;

fn shown(text: &str) -> Arc<LedgerSnapshot> {
    let files = BTreeMap::from([(MAIN.to_owned(), text.to_owned())]);
    let db = LedgerDb::new(MAIN.to_owned(), Arc::new(Files(files)));
    db.load_snapshot(0).snapshot
}

fn texts(all: &[PageAmount]) -> Vec<&str> {
    all.iter().map(|a| a.text.as_str()).collect()
}

fn at(time: &str) -> StatementQuery {
    StatementQuery {
        time: time.to_owned(),
        ..StatementQuery::default()
    }
}

#[test]
fn holdings_are_valued_on_the_periods_last_day() {
    let s = shown(TEXT);
    let by = |by, time| {
        s.holdings(at(time), by, PageLanguage::English, TODAY.to_owned())
            .unwrap()
    };
    let all = by(HoldingsBy::Commodity, "");
    let fund = all.rows.iter().find(|r| r.name == "FUND").unwrap();
    assert_eq!(texts(&fund.worth), ["225"]);
    assert_eq!(texts(&fund.paid), ["160"]);
    assert_eq!(fund.gain[0].signed, "+65");
    assert_eq!(fund.percent, "+40.62%");
    assert_eq!(fund.price.as_ref().unwrap().text, "15");
    assert!(!fund.worth_again);
    assert_eq!(texts(&all.gain.amounts), ["65"]);
    let then = by(HoldingsBy::Commodity, "2026-01");
    assert_eq!(texts(&then.rows[0].worth), ["180"]);
    let lots = by(HoldingsBy::Lot, "").rows;
    let lots: Vec<_> = lots.iter().filter(|r| r.cost.is_some()).collect();
    assert_eq!(lots.len(), 2);
    assert!(
        lots.iter()
            .all(|r| r.bought == "2026-01-03" && r.account == "Assets:Broker")
    );
}

#[test]
fn the_lists_are_of_the_period() {
    let s = shown(TEXT);
    let prices = s.prices(at("2026-06"), TODAY.to_owned()).unwrap();
    assert_eq!((prices.len(), prices[0].points.len()), (1, 1));
    assert_eq!(prices[0].points[0].price.text, "15");
    let wanted = s.prices_wanted();
    assert_eq!(wanted[0].base, "FUND");
    assert_eq!(wanted[0].last.as_ref().unwrap().date, "2026-06-01");
    let events = s.events(at(""), TODAY.to_owned()).unwrap();
    assert_eq!(events[0].events[0].text, "Tainan");
    let all = s
        .statistics(at(""), PageLanguage::English, TODAY.to_owned())
        .unwrap();
    assert_eq!((all.days.len(), all.payees), (4, 2));
    let card = all.usage.iter().find(|u| u.account == "Liabilities:Card");
    assert_eq!(card.unwrap().count, 2);
    assert!(all.kinds.iter().any(|k| k.count == 4));
}

#[test]
fn a_plan_says_what_is_due_and_what_it_costs() {
    let s = shown(TEXT);
    let p = s
        .plan(None, PageLanguage::Chinese, TODAY.to_owned())
        .unwrap();
    assert!(!p.plain && !p.no_income && p.problems.is_empty());
    let film = &p.subscriptions[0];
    assert_eq!(film.status, SubscriptionStatus::Active);
    assert_eq!(
        (film.every.word.as_str(), &*film.every.text),
        ("monthly", "每月")
    );
    assert_eq!((film.times, texts(&film.paid)), (2, vec!["60"]));
    assert_eq!(film.charges[0].entry.date, "2026-11-05");
    assert_eq!(film.next, "2027-01-05");
    assert_eq!(texts(&p.annual), ["360"]);
    let food = &p.budgets[0];
    assert_eq!((&*food.amount.text, food.lines.len()), ("900", 2));
    assert_eq!(food.lines[0].entry.date, "2026-03-01");
    assert_eq!(p.goals[0].standing, GoalStanding::Reached);
    assert_eq!(p.rules[0].next, "2027-01-25");
    let ahead = &p.ahead[0];
    assert!(ahead.budgeted && ahead.points.len() > 1);
    let due: Vec<_> = p.due.iter().filter(|d| d.name == "Pay").collect();
    assert!(
        due.iter()
            .all(|d| d.text.contains("recurring-date") && d.skip.contains("recurring-skip"))
    );
}
