//! The journal's search in its page: what keeps it, what it offers, and its calendar. What is found is checked by
//! `oracle/search_diff.py`.

use adzuki_core::Date;
use adzuki_diag::Lang;
use adzuki_rava::Rava;
use serde_json::json;

const MAIN: &str = "option \"operating_currency\" \"USD\"
2020-01-01 open Assets:Bank
2020-01-01 open Expenses:Food
2026-04-30 * \"Shop\" \"tea\"
  Expenses:Food  3.00 USD
  Assets:Bank
2026-05-02 ! \"Shop\" \"cake\" #refund
  Expenses:Food  9.00 USD
  Assets:Bank
";

struct Dir(std::path::PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn site(name: &str) -> (Dir, Rava) {
    with(name, MAIN)
}

fn with(name: &str, main: &str) -> (Dir, Rava) {
    let dir = std::env::temp_dir().join(format!("adzuki-search-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("main.bean"), main).unwrap();
    let at = dir.join("main.bean").to_str().unwrap().to_owned();
    let today = Date::new(2026, 6, 1).unwrap();
    (Dir(dir), Rava::new(&[at], Some(Lang::En), move || today))
}

fn page(r: &Rava, path: &str, query: &str) -> String {
    let said = r.respond(&format!("{path}?{query}"), "");
    assert_eq!(said.status, 200);
    String::from_utf8(said.body).unwrap()
}

fn total(page: &str) -> &str {
    let at = page.split("data-total=\"").nth(1);
    at.map_or("none", |s| s.split('"').next().unwrap())
}

#[test]
fn a_search_goes_with_the_journals_links_and_no_others() {
    let (_d, r) = site("links");
    let p = page(&r, "/journal/", "search=tea");
    assert_eq!(total(&p), "1");
    for link in [
        "/journal/?search=tea&amp;order=asc",
        "/journal/journal.beancount?search=tea",
        "name=\"search\" value=\"tea\"",
        // a filter from an entry is in addition
        "filter=payee",
    ] {
        assert!(
            p.contains(link) || p.contains(&link.replace("&amp;", "&#38;")),
            "{link}"
        );
    }
    assert!(!p.contains("/balance-sheet/?search"));
    assert_eq!(
        page(&r, "/balance-sheet/", "search=tea"),
        page(&r, "/balance-sheet/", "")
    );
    // a word that says nothing finds all; with nothing found, the box is still there
    let p = page(&r, "/journal/", "search=-%22");
    assert_eq!(total(&p), "4");
    let p = page(&r, "/journal/", "search=coffee");
    assert!(total(&p) == "none" && p.contains("value=\"coffee\""));
}

#[test]
fn offers_what_there_is() {
    let (d, r) = site("offers");
    let p = page(&r, "/journal/", "");
    assert!(
        p.contains(">This month</a>") && p.contains(">Flagged</a>") || p.contains(">Pending</a>")
    );
    assert!(p.contains(">#refund</a>") && !p.contains(">#fx</a>") && !p.contains(">Large</a>"));
    let set = |v| {
        let v = json!({"changes": [v]}).to_string();
        r.post("/edit/settings", r.token(), v.as_bytes(), "").status
    };
    assert_eq!(
        set(json!({"do": "search", "group": "Cakes", "value": "cake \"a b\""})),
        200
    );
    assert_eq!(
        set(json!({"do": "search", "group": "Nothing", "value": " "})),
        400
    );
    assert_eq!(set(json!({"do": "search", "group": "", "value": "x"})), 400);
    let p = page(&r, "/journal/", "");
    assert!(p.contains(">Cakes</a>") && p.contains(">Large</a>"));
    std::fs::write(d.0.join("ledger-x.json"), "{\"large_expense\": 0}").unwrap();
    assert!(!page(&r, "/journal/", "").contains(">Large</a>"));
}

#[test]
fn the_calendar_opens_where_something_is() {
    let (_d, r) = site("month");
    // nothing in June
    let p = page(&r, "/journal/", "month=latest");
    assert!(p.contains("<h2>2026-05</h2>") && total(&p) == "4");
    let p = page(&r, "/journal/", "month=2026-04&time=2026-04-30");
    assert!(
        p.contains("aria-current=\"date\"") && total(&p) == "1",
        "{}",
        total(&p)
    );
    let p = page(&r, "/journal/", "month=2026-04&search=cake");
    assert!(p.contains("<h2>2026-04</h2>") && !p.contains("aria-label=\"2026-04-30"));
    // no month there is
    assert!(page(&r, "/journal/", "month=2026-13").contains("<h2>2026-05</h2>"));
    let p = page(&r, "/journal/", "month=0001-01");
    assert!(p.contains("<h2>0001-01</h2>"));
}

#[test]
fn every_month_has_six_weeks() {
    let (_d, r) = site("weeks");
    // four weeks to the day, five, six, and the first and last there are
    for month in ["2027-02", "2026-04", "2026-08", "0001-01", "9999-12"] {
        let p = page(&r, "/journal/", &format!("month={month}"));
        let of = p.split("<div class=\"month\">").nth(1).unwrap();
        let of = of.split("</table>").next().unwrap();
        assert!(of.contains(&format!("<h2>{month}</h2>")));
        assert_eq!(of.matches("<td").count(), 42, "{month}");
    }
    let p = page(&r, "/journal/", "month=2026-04");
    // Wednesday the first, after the end of March
    let days: Vec<&str> = (p.split("class=\"other\">").skip(1))
        .map(|d| d.split('<').next().unwrap())
        .collect();
    assert_eq!(days[..3], ["30", "31", "1"]);
    assert_eq!((days.len(), days.last()), (12, Some(&"10")));
}

#[test]
fn what_a_plugin_made_is_in_the_list_and_sums_are_not() {
    let main = "plugin \"beancount.plugins.auto_accounts\"
2026-05-01 * \"a\"
  Income:Pay  -1 USD
  Assets:Bank
2026-05-02 * \"b\"
  Expenses:Food  1 USD
  Assets:Bank
";
    let (_d, r) = with("made", main);
    let count = |time: &str| {
        let p = page(&r, "/journal/", &format!("month=2026-05&time={time}"));
        total(&p).to_owned()
    };
    // with the accounts opened that day
    assert_eq!(count("2026-05-01"), "3");
    assert_eq!(count("2026-05-02"), "2");
    assert_eq!(count("2026-05"), "5");
}
