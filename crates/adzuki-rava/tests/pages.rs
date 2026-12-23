//! The pages of a small ledger, without a socket: what each shows, what it refuses, and that ledger text stays text.

use std::path::PathBuf;

use adzuki_core::Date;
use adzuki_diag::Lang;
use adzuki_rava::{Rava, Response};

struct Ledger(PathBuf);

impl Ledger {
    fn new(name: &str, text: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("adzuki-rava-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let l = Self(dir);
        l.write("main.bean", text);
        l
    }

    fn write(&self, name: &str, text: &str) {
        std::fs::write(self.0.join(name), text).unwrap();
    }

    fn rava(&self) -> Rava {
        let today = Date::new(2021, 6, 15).unwrap();
        let main = self.0.join("main.bean");
        Rava::new(main.to_str().unwrap(), Some(Lang::En), move || today)
    }
}

impl Drop for Ledger {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const TEXT: &str = "option \"title\" \"<b>Mine</b>\"\noption \"operating_currency\" \"EUR\"\n\
    2020-01-01 open Assets:Bank\n2020-01-01 open Assets:Bank:Cash\n2020-01-01 open Income:Pay\n\
    2020-01-01 open Expenses:Food\n\
    2020-02-01 * \"pay\"\n  Assets:Bank  1500 EUR\n  Income:Pay\n\
    2021-02-01 * \"lunch\" #work\n  Expenses:Food  12.345 EUR\n  Assets:Bank:Cash  -12.345 EUR\n\
    2021-02-02 * \"tea\"\n  Expenses:Food  2.50 EUR\n  Assets:Bank:Cash  -2.50 EUR\n";

fn get(r: &Rava, target: &str) -> (u16, String) {
    let Response { status, body, .. } = r.respond(target, "");
    (status, String::from_utf8(body).unwrap())
}

/// The `data-n` of an account's row, `own` for its own postings' row.
fn number(html: &str, account: &str, own: bool) -> Option<String> {
    let row = html.split("<tr ").find(|r| {
        r.contains(&format!("data-account=\"{account}\"")) && r.contains(" data-own") == own
    })?;
    Some(row.split("data-n=\"").nth(1)?.split('"').next()?.to_owned())
}

#[test]
fn a_page_shows_its_filters_numbers() {
    let l = Ledger::new("filters", TEXT);
    let r = l.rava();
    let food = |q: &str| {
        number(
            &get(&r, &format!("/income-statement/{q}")).1,
            "Expenses:Food",
            false,
        )
    };
    assert_eq!(food("").as_deref(), Some("14.845"));
    assert_eq!(food("?time=2020"), None);
    assert_eq!(food("?filter=%23work").as_deref(), Some("12.345"));
    // four months before the 2021-06 the server is told it is
    assert_eq!(
        food("?time=month-4&account=food").as_deref(),
        Some("14.845")
    );
}

#[test]
fn an_account_with_subaccounts_shows_its_own_postings_apart() {
    let l = Ledger::new("own", TEXT);
    let (_, html) = get(&l.rava(), "/trial-balance/");
    assert_eq!(
        number(&html, "Assets:Bank", false).as_deref(),
        Some("1485.155")
    );
    assert_eq!(number(&html, "Assets:Bank", true).as_deref(), Some("1500"));
    // the digits most of the ledger's amounts have
    assert!(html.contains(">1,485.155<"));
}

#[test]
fn what_cannot_be_read_is_said_without_numbers() {
    let l = Ledger::new("refused", TEXT);
    let r = l.rava();
    for q in ["time=2020-13", "filter=any(", "account=%5BA"] {
        let (status, html) = get(&r, &format!("/balance-sheet/?{q}"));
        assert_eq!(status, 400, "{q}");
        assert!(
            html.contains("role=\"alert\"") && !html.contains("data-n"),
            "{q}"
        );
    }
    assert_eq!(get(&r, "/nowhere/").0, 404);
}

#[test]
fn text_is_escaped() {
    let l = Ledger::new("escaped", TEXT);
    let (_, html) = get(&l.rava(), "/trial-balance/?account=%22%3E%3Cscript%3E");
    assert!(!html.contains("<b>Mine") && !html.contains("><script>"));
}

#[test]
fn an_incomplete_ledger_shows_no_numbers() {
    let l = Ledger::new("unread", &format!("include \"gone.bean\"\n{TEXT}"));
    let (_, html) = get(&l.rava(), "/trial-balance/");
    assert!(html.contains("gone.bean") && !html.contains("data-n"));
}

#[test]
fn a_change_on_disk_is_seen() {
    let l = Ledger::new("changed", &format!("include \"more/*.bean\"\n{TEXT}"));
    std::fs::create_dir(l.0.join("more")).unwrap();
    let r = l.rava();
    let food = || number(&get(&r, "/income-statement/").1, "Expenses:Food", false);
    // the pattern matches nothing yet
    assert_eq!(food(), None);
    let more = |n: &str| format!("2021-03-01 * \"x\"\n  Expenses:Food  {n} EUR\n  Assets:Bank\n");
    l.write("more/a.bean", &more("1"));
    assert_eq!(food().as_deref(), Some("15.845"));
    l.write("more/a.bean", &more("2"));
    assert_eq!(food().as_deref(), Some("16.845"));
    l.write("more/b.bean", &more("3"));
    assert_eq!(food().as_deref(), Some("19.845"));
}

/// As Fava: an account closed on the day after the period's last is still open in it.
#[test]
fn a_closed_account_is_shown_up_to_its_last_day() {
    let l = Ledger::new(
        "closed",
        &format!("{TEXT}2020-01-01 open Assets:Old\n2020-06-02 close Assets:Old\n"),
    );
    let r = l.rava();
    let shown = |t: &str| {
        get(&r, &format!("/trial-balance/?time={t}"))
            .1
            .contains("title=\"Assets:Old\"")
    };
    assert!(shown("2020-06-01"));
    assert!(!shown("2020-06-02"));
}

/// A file put into a folder that was empty when the ledger was read, under a pattern of an included file.
#[test]
fn a_new_file_deep_under_an_include_is_seen() {
    let l = Ledger::new("deep", &format!("include \"sub/all.bean\"\n{TEXT}"));
    std::fs::create_dir_all(l.0.join("sub/more/empty")).unwrap();
    l.write("sub/all.bean", "include \"more/**/*.bean\"\n");
    l.write("sub/more/a.bean", "2021-03-01 note Assets:Bank \"a\"\n");
    let r = l.rava();
    let food = || number(&get(&r, "/income-statement/").1, "Expenses:Food", false);
    assert_eq!(food().as_deref(), Some("14.845"));
    // past the load's own second, so nothing is read again for being too recent
    std::thread::sleep(std::time::Duration::from_millis(20));
    assert_eq!(food().as_deref(), Some("14.845"));
    l.write(
        "sub/more/empty/b.bean",
        "2021-03-01 * \"x\"\n  Expenses:Food  1 EUR\n  Assets:Bank\n",
    );
    assert_eq!(food().as_deref(), Some("15.845"));
}

#[test]
fn a_profit_is_positive() {
    let l = Ledger::new("signs", TEXT);
    let shown = |r: &Rava| {
        let (_, html) = get(r, "/income-statement/?time=2020");
        ["Income:Pay", "Net Profit"].map(|a| number(&html, a, false).unwrap())
    };
    assert_eq!(shown(&l.rava()), ["1500", "1500"]);
    let option =
        "2020-01-01 custom \"fava-option\" \"invert-income-liabilities-equity\" \"false\"\n";
    let l = Ledger::new("signs-booked", &format!("{TEXT}{option}"));
    assert_eq!(shown(&l.rava()), ["-1500", "-1500"]);
}
