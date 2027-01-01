//! Accounts: what the oracle (accounts_diff.py) doesn't ask: running short, prices asked for, and forms gone stale.

use std::path::PathBuf;

use adzuki_core::Date;
use adzuki_diag::Lang;
use adzuki_rava::Rava;
use serde_json::{Value, json};

const MAIN: &str = "option \"operating_currency\" \"CNY\"
2020-01-01 open Assets:Bank
2020-01-01 open Assets:Loose
  allow_negative: TRUE
2020-01-01 open Assets:Receivable:Friends
2020-01-01 open Liabilities:Card CNY
  credit_limit: 100
2020-01-01 open Expenses:Food
2020-01-01 open Equity:Start

2026-05-01 * \"start\"
  Assets:Bank  50 CNY
  Equity:Start
";

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Dir {
    fn text(&self) -> String {
        std::fs::read_to_string(self.0.join("main.bean")).unwrap()
    }
}

fn site(name: &str, more: &str, settings: bool) -> (Dir, Rava) {
    let dir = std::env::temp_dir().join(format!("adzuki-accounts-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("main.bean"), format!("{MAIN}{more}")).unwrap();
    if settings {
        std::fs::write(dir.join("ledger-x.json"), "{}\n").unwrap();
    }
    let at = dir.join("main.bean").to_str().unwrap().to_owned();
    let today = Date::new(2026, 6, 1).unwrap();
    (Dir(dir), Rava::new(&[at], Some(Lang::En), move || today))
}

fn post(r: &Rava, path: &str, v: &Value) -> (u16, Value) {
    let said = r.post(path, r.token(), v.to_string().as_bytes(), "");
    (said.status, serde_json::from_slice(&said.body).unwrap())
}

fn spent(from: &str, sum: &str) -> Value {
    json!({"kind": "expense", "date": "2026-05-20", "sum": sum, "currency": "CNY", "category": "Expenses:Food", "from": from, "payee": "x"})
}

#[test]
fn running_short_is_asked_about_once_and_only_where_it_gets_worse() {
    let (d, r) = site("short", "", true);
    let was = d.text();
    let mut v = spent("Assets:Bank", "60");
    let (status, said) = post(&r, "/edit/add", &v);
    assert_eq!(status, 422, "{said}");
    assert_eq!(said["errors"][0], "2026-05-20 Bank: \u{2212}10 CNY");
    assert_eq!(d.text(), was);
    v["force"] = json!(true);
    assert_eq!(post(&r, "/edit/add", &v).0, 200);
    // short already, and no worse for money that comes in
    let earlier = json!({"kind": "transfer", "date": "2026-05-25", "sum": "3", "currency": "CNY", "from": "Assets:Loose", "to": "Assets:Bank"});
    let (status, said) = post(&r, "/edit/add", &earlier);
    assert_eq!(status, 200, "{said}");
    // one that may, and a card up to its limit
    assert_eq!(post(&r, "/edit/add", &spent("Assets:Loose", "900")).0, 200);
    assert_eq!(
        post(&r, "/edit/add", &spent("Assets:Receivable:Friends", "9")).0,
        200
    );
    assert_eq!(
        post(&r, "/edit/add", &spent("Liabilities:Card", "100")).0,
        200
    );
    let (status, said) = post(&r, "/edit/add", &spent("Liabilities:Card", "1"));
    assert_eq!(status, 422, "{said}");
    assert!(said.to_string().contains("Limit"), "{said}");
}

#[test]
fn without_ledger_x_only_limits_are_minded() {
    let (_d, r) = site("plain", "", false);
    assert_eq!(post(&r, "/edit/add", &spent("Assets:Bank", "60")).0, 200);
    assert_eq!(
        post(&r, "/edit/add", &spent("Liabilities:Card", "101")).0,
        422
    );
}

#[test]
fn prices_asked_for_are_given_and_not_written() {
    let more = "\n2026-05-02 * \"trip\"\n  Assets:Loose  10 USD\n  Equity:Start\n";
    let (d, r) = site("quotes", more, false);
    let page = String::from_utf8(r.respond("/prices/", "").body).unwrap();
    assert!(
        page.contains("data-base=\"USD\" data-quote=\"CNY\""),
        "{page}"
    );
    assert!(!page.contains("class=\"get\""));
    assert_eq!(post(&r, "/edit/quotes", &json!({})).0, 404);
    let r = r.with_quotes(Box::new(|_, pairs| {
        assert_eq!(pairs, [("USD".to_owned(), "CNY".to_owned())]);
        (
            vec![adzuki_rava::Quote {
                base: "USD".into(),
                quote: "CNY".into(),
                price: "7.1234".into(),
                date: Date::new(2026, 5, 29).unwrap(),
            }],
            vec!["no EUR".into()],
        )
    }));
    let page = String::from_utf8(r.respond("/prices/", "").body).unwrap();
    assert!(page.contains("class=\"get\""));
    let was = d.text();
    let (status, said) = post(&r, "/edit/quotes", &json!({}));
    assert_eq!(status, 200, "{said}");
    assert_eq!(said["prices"][0]["price"], "7.1234");
    assert_eq!(said["prices"][0]["date"], "2026-05-29");
    assert_eq!(said["errors"][0], "no EUR");
    assert_eq!(d.text(), was);
    let give = |n: &str| json!({"date": "2026-06-01", "prices": [{"base": "USD", "quote": "CNY", "price": n}]});
    assert_eq!(post(&r, "/edit/prices", &give("7.1234")).0, 200);
    assert_eq!(post(&r, "/edit/prices", &give("7.2")).0, 200);
    // nothing at or below zero is a price
    for n in ["0", "-7.2", "−7.2"] {
        assert_eq!(post(&r, "/edit/prices", &give(n)).0, 400, "{n}");
    }
    assert_eq!(d.text().matches(" price USD").count(), 1, "{}", d.text());
    assert!(d.text().contains("7.2 CNY"));
    // one that was asked for is of its own day
    let own = json!({"date": "2026-06-01", "prices": [{"base": "USD", "quote": "CNY", "price": "7.1", "date": "2026-05-29"}]});
    assert_eq!(post(&r, "/edit/prices", &own).0, 200);
    assert!(d.text().contains("2026-05-29 price USD"));
    let odd = json!({"date": "2026-06-01", "prices": [{"base": "USD", "quote": "CNY\n2026-06-01 open Assets:X", "price": "1"}]});
    assert_eq!(post(&r, "/edit/prices", &odd).0, 404);
}

#[test]
fn the_group_has_its_picture_and_the_account_its_name() {
    let (d, r) = site(
        "look",
        "2020-01-01 open Assets:Bank:One\n  name: \"First <bank>\"\n",
        true,
    );
    let changes = json!({"changes": [{"do": "icon", "group": "Assets:Bank", "value": "carrot"}, {"do": "color", "group": "Assets:Bank", "value": "green"}]});
    let (status, said) = post(&r, "/edit/settings", &changes);
    assert_eq!(status, 200, "{said}");
    let page = String::from_utf8(r.respond("/accounts/", "").body).unwrap();
    assert!(
        page.contains("t-green") && page.contains("First &#60;bank&#62;"),
        "{page}"
    );
    // there is nothing in it, so it waits behind its button
    assert!(
        page.contains("data-empty hidden title=\"Assets:Bank:One\"")
            && page.contains("class=\"empty\""),
        "{page}"
    );
    assert!(
        std::fs::read_to_string(d.0.join("ledger-x.json"))
            .unwrap()
            .contains("carrot")
    );
    let (status, _) = post(
        &r,
        "/edit/settings",
        &json!({"changes": [{"do": "icon", "group": "Assets:Nowhere", "value": "carrot"}]}),
    );
    assert_ne!(status, 200);
}

#[test]
fn reconciliation_starts_closed_with_no_answers() {
    let (_d, r) = site(
        "waiting",
        "2020-01-01 open Assets:Checking CNY\n  statement_day: 5\n",
        true,
    );
    let page = String::from_utf8(r.respond("/accounts/", "").body).unwrap();
    let form = page.split_once("whole checking").unwrap().1;
    let form = form.split_once("</form>").unwrap().0;
    assert!(form.contains("<details>") && !form.contains("<details open"));
    assert!(form.contains(r#"<progress value="0" max="1">"#));
    assert!(form.contains(r#"data-account="Assets:Checking""#));
    assert!(form.contains(r#"<button class="main" disabled>"#));
}

#[test]
fn a_bill_goes_where_bills_do_then_where_balances_do() {
    let card = "2020-01-01 open Liabilities:Visa CNY\n  statement_day: 5\n";
    let bill = |n: &str| json!({"do": "bill", "account": "Liabilities:Visa", "closed": "2026-05-05", "amount": n});
    let (d, r) = site(
        "bill",
        &format!("include \"b.bean\"\ninclude \"c.bean\"\n{card}"),
        true,
    );
    let (b, c) = (d.0.join("b.bean"), d.0.join("c.bean"));
    std::fs::write(&b, "2026-01-01 balance Assets:Bank 0 CNY\n").unwrap();
    std::fs::write(&c, "").unwrap();
    let read = |p: &PathBuf| std::fs::read_to_string(p).unwrap();
    let (status, said) = post(&r, "/edit/card", &bill("10"));
    assert_eq!(status, 200, "{said}");
    assert!(read(&b).contains("card-bill"), "{said}");
    std::fs::write(&b, "2026-01-01 balance Assets:Bank 0 CNY\n").unwrap();
    std::fs::write(
        &c,
        "2026-04-05 custom \"card-bill\" Liabilities:Visa 1 CNY\n",
    )
    .unwrap();
    let (status, said) = post(&r, "/edit/card", &bill("20"));
    assert_eq!(status, 200, "{said}");
    assert_eq!(read(&c).matches("card-bill").count(), 2);
}

#[test]
fn what_the_form_does_not_have_is_kept() {
    let more = "2020-1-2 open Expenses:Odd CNY \"FIFO\" ; mine\n  statement_day: 3\n  allow_negative: TRUE\n  name: \"Odd\"\n";
    let (d, r) = site("kept", more, true);
    let page = String::from_utf8(r.respond("/account/Expenses:Odd/", "").body).unwrap();
    let form = page.split_once("data-do=\"change\"").unwrap().1;
    let at = |k: &str| {
        let from = form.split_once(&format!("data-{k}=\"")).unwrap().1;
        from.split_once('"').unwrap().0.to_owned()
    };
    assert!(!page.contains("name=\"statement_day\""));
    let v = json!({"do": "change", "id": at("id"), "was": at("was"), "name": "Other", "date": "2019-12-31", "currencies": "CNY"});
    let (status, said) = post(&r, "/edit/account", &v);
    assert_eq!(status, 200, "{said}");
    let want = more
        .replace("2020-1-2", "2019-12-31")
        .replace("\"Odd\"", "\"Other\"");
    assert!(d.text().contains(&want), "{}", d.text());
}

#[test]
fn a_group_says_what_it_is_in_the_pages_language() {
    let (d, _) = site("words", "2020-01-01 open Assets:EWallet:One\n", false);
    let at = d.0.join("main.bean").to_str().unwrap().to_owned();
    let today = Date::new(2026, 6, 1).unwrap();
    let page = |lang| {
        let r = Rava::new(std::slice::from_ref(&at), Some(lang), move || today);
        String::from_utf8(r.respond("/accounts/", "").body).unwrap()
    };
    let zh = page(Lang::Zh);
    assert!(
        zh.contains("资产 · 电子钱包</h3>") && zh.contains("支出</h3>"),
        "{zh}"
    );
    assert!(page(Lang::En).contains("Assets · EWallet</h3>"));
}

#[test]
fn a_credit_limit_is_above_zero() {
    let (d, r) = site("limit", "", true);
    let before = d.text();
    for limit in ["-5000", "0", "-5000 CNY"] {
        let new = json!({"do": "open", "account": "Liabilities:New", "date": "2026-06-01", "currencies": "CNY", "limit": limit});
        assert_eq!(post(&r, "/edit/account", &new).0, 400, "{limit}");
    }
    assert_eq!(d.text(), before);
    let new = json!({"do": "open", "account": "Liabilities:New", "date": "2026-06-01", "currencies": "CNY", "limit": "5000"});
    assert_eq!(post(&r, "/edit/account", &new).0, 200);
    assert!(d.text().contains("credit_limit: 5000"));
}

#[test]
fn a_cards_bill_is_on_its_own_row() {
    // closed on May 20 and due June 10; Late was due on May 25, Paid has nothing left
    let more = "
2020-01-01 open Liabilities:Same CNY
  statement_day: 20
  due_day: 10
2020-01-01 open Liabilities:More CNY
  statement_day: 20
  due_day: 10
2020-01-01 open Liabilities:Late CNY
  statement_day: 5
  due_day: 25
2020-01-01 open Liabilities:Paid CNY
  statement_day: 20
  due_day: 10

2026-05-02 * \"spent\"
  Liabilities:Same  -10 CNY
  Liabilities:More  -20 CNY
  Liabilities:Late  -30 CNY
  Liabilities:Paid  -40 CNY
  Expenses:Food
2026-05-28 * \"after the bill\"
  Liabilities:More  -5 CNY
  Expenses:Food
2026-05-28 * \"paid\"
  Liabilities:Paid  40 CNY
  Assets:Loose
";
    let (_d, r) = site("bills", more, false);
    let page = String::from_utf8(r.respond("/accounts/", "").body).unwrap();
    let row = |name: &str| {
        let at = page.find(&format!("data-card=\"{name}\"")).expect(name);
        page[at..].split("</a>").next().unwrap().to_owned()
    };
    assert!(row("Liabilities:Same").contains("<span class=\"owed\">Due 2026-06-10</span>"));
    // what is left is said where it isn't the balance
    let more = row("Liabilities:More");
    assert!(
        more.contains("Due 2026-06-10 <span class=\"n\" data-n=\"20\""),
        "{more}"
    );
    assert!(row("Liabilities:Late").contains("<span class=\"owed bad\">Overdue 2026-05-25</span>"));
    assert!(!row("Liabilities:Paid").contains("owed"));
    // not a card: no statement day
    assert!(!page.contains("data-card=\"Liabilities:Card\""));
}

#[test]
fn an_event_is_written_as_one() {
    let (dir, r) = site("event", "", false);
    let mut v =
        json!({"kind": "event", "date": "2026-03-01", "type": "location", "comment": "Say \"hi\""});
    let (status, said) = post(&r, "/edit/add", &v);
    assert_eq!(status, 200, "{said}");
    let text = said["text"].as_str().unwrap();
    assert_eq!(text, "2026-03-01 event \"location\" \"Say \\\"hi\\\"\"\n");
    assert!(dir.text().contains(text));
    v["type"] = " ".into();
    assert_ne!(post(&r, "/edit/add", &v).0, 200);
}

#[test]
fn a_report_says_what_an_account_is_called() {
    let more = "2020-01-01 open Assets:Savings:Blue\n  name: \"Rainy days\"\n
2026-05-02 * \"kept\"\n  Assets:Savings:Blue  5 CNY\n  Assets:Bank\n
2026-05-03 * \"lunch\"\n  Expenses:Food  3 CNY\n  Assets:Bank\n";
    let (_dir, r) = site("names", more, false);
    let page = |path: &str| String::from_utf8(r.respond(path, "").body).unwrap();
    let sheet = page("/balance-sheet/");
    assert!(sheet.contains("Rainy days"), "{sheet}");
    assert!(sheet.contains("title=\"Assets:Savings:Blue\""));
    // the figures' last row adds up what came in and went out as well as the categories
    let income = page("/income-statement/");
    let foot = income.split("<tfoot>").nth(1).unwrap();
    let foot = foot.split("</tfoot>").next().unwrap();
    for n in ["0", "3", "-3"] {
        assert!(foot.contains(&format!("data-n=\"{n}\"")), "{foot}");
    }
}
