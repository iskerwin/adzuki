//! The pages of a small ledger, without a socket: what each shows, what it refuses, and that ledger text stays text.

use std::path::PathBuf;

use adzuki_core::Date;
use adzuki_diag::Lang;
use adzuki_rava::{Rava, Response};
use serde_json::json;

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
        Rava::new(
            &[main.to_str().unwrap().to_owned()],
            Some(Lang::En),
            move || today,
        )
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
        &format!(
            "{TEXT}2020-01-01 open Assets:Old\n2020-06-02 close Assets:Old\n\
         2020-01-01 custom \"fava-option\" \"show-accounts-with-zero-balance\" \"true\"\n"
        ),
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
        let net = html.split("data-stat=\"net\"").nth(1).unwrap();
        let net = net.split("data-n=\"").nth(1).unwrap().split('"').next();
        let pay = number(&html, "Income:Pay", false).unwrap();
        [pay, net.unwrap().to_owned()]
    };
    assert_eq!(shown(&l.rava()), ["1500", "1500"]);
    let option =
        "2020-01-01 custom \"fava-option\" \"invert-income-liabilities-equity\" \"false\"\n";
    let l = Ledger::new("signs-booked", &format!("{TEXT}{option}"));
    assert_eq!(shown(&l.rava()), ["-1500", "-1500"]);
}

/// An account that only holds one other is on its row; one with postings of its own isn't, and an empty one is hidden.
#[test]
fn an_account_holding_one_other_is_joined_to_it() {
    let extra = "2020-01-01 open Assets:Shop:Till\n2020-01-01 open Assets:Empty\n\
                 2020-02-02 * \"till\"\n  Assets:Shop:Till  5 EUR\n  Assets:Bank\n";
    let l = Ledger::new("joined", &format!("{TEXT}{extra}"));
    let (_, html) = get(&l.rava(), "/balance-sheet/");
    assert!(html.contains("Shop:<wbr>Till"));
    assert_eq!(number(&html, "Assets:Shop", false), None);
    assert!(number(&html, "Assets:Bank", false).is_some());
    assert!(!html.contains("title=\"Assets:Empty\""));
}

/// Each number of a chart is in the page's table for it, with a link to that interval alone.
#[test]
fn a_chart_has_its_figures() {
    let l = Ledger::new("figures", TEXT);
    let (_, html) = get(&l.rava(), "/income-statement/?time=2021&interval=month");
    let row = html.split("data-point=\"2021-02\"").nth(1).unwrap();
    let row = row.split("</tr>").next().unwrap();
    assert!(row.contains("?time=2021-02&#38;interval=month"), "{row}");
    assert!(row.contains("data-n=\"14.845\""));
    // the change since the year before
    assert!(html.contains("data-n=\"-1514.845\""));
}

/// A currency without a column is under its own heading, with the accounts that have it.
#[test]
fn other_currencies_are_apart() {
    let extra = "2020-01-01 open Assets:Hours\n2020-01-01 open Income:Hours\n\
                 2020-02-02 * \"leave\"\n  Assets:Hours  8 VACHR\n  Income:Hours\n";
    let l = Ledger::new("others", &format!("{TEXT}{extra}"));
    let (_, html) = get(&l.rava(), "/balance-sheet/");
    assert_eq!(number(&html, "Assets:Hours", false), None);
    let held = html.split("data-holder=\"Assets:Hours\"").nth(1).unwrap();
    assert!(held.split("</tr>").next().unwrap().contains("data-n=\"8\""));
}

/// The interval is chosen by the transactions, not by an account opened long before them.
#[test]
fn a_ledger_of_a_year_is_shown_by_month() {
    let l = Ledger::new("interval", &format!("1980-01-01 open Assets:Old\n{TEXT}"));
    let (_, html) = get(&l.rava(), "/income-statement/");
    assert!(html.contains("data-interval=\"month\""));
}

/// An account's page: its numbers have the sign its row has on a report, its postings the ledger's.
#[test]
fn an_account_has_its_entries() {
    let l = Ledger::new("account", TEXT);
    let r = l.rava();
    let (status, html) = get(&r, "/account/Income:Pay/");
    assert_eq!(status, 200);
    let entry = html.split("data-kind=\"transaction\"").nth(1).unwrap();
    assert!(entry.contains("data-n=\"1500\"") && entry.contains("\u{2212}1,500 EUR"));
    // what the period opens with is in the balance, and nothing that came in
    let (_, html) = get(&r, "/account/Assets:Bank/?time=2021");
    let stat = |k: &str| {
        let s = html.split(&format!("data-stat=\"{k}\"")).nth(1).unwrap();
        s.split("data-n=\"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap()
            .to_owned()
    };
    assert_eq!(
        [stat("balance"), stat("up"), stat("down")],
        ["1485.155", "0", "14.845"]
    );
    assert_eq!(get(&r, "/account/Assets:Nowhere/").0, 404);
    // an account above others is one too, whatever its name is written with
    assert_eq!(get(&r, "/account/Assets%3ABank/?view=balances").0, 200);
}

/// The other currencies' balances are as the entry before left them.
#[test]
fn a_balance_is_in_what_the_entry_touches() {
    let l = Ledger::new(
        "touched",
        "2020-01-01 open Assets:Bank\n2020-01-01 open Equity:Start\n\
         2020-01-02 * \"a\"\n  Assets:Bank  10 EUR\n  Equity:Start\n\
         2020-01-03 * \"b\"\n  Assets:Bank  5 USD\n  Equity:Start\n\
         2020-01-04 * \"c\"\n  Assets:Bank  7 GBP\n  Equity:Start\n\
         2020-01-05 balance Assets:Bank  5 USD\n\
         2020-01-06 note Assets:Bank \"n\"\n\
         2020-01-07 * \"d\"\n  Assets:Bank  -10 EUR\n  Equity:Start\n\
         2020-01-08 open Assets:Cash\n\
         2020-01-09 * \"e\"\n  Assets:Bank  -2 USD\n  Assets:Cash  2 USD\n",
    );
    let r = l.rava();
    let cells = |account: &str| -> Vec<Vec<String>> {
        let (_, html) = get(&r, &format!("/account/{account}/?order=asc"));
        let cells = html.split("<td class=\"balance\">").skip(1).map(|s| {
            let cell = s.split("</td>").next().unwrap();
            let of = |s: &str| s.split('"').next().unwrap().to_owned();
            cell.split("data-n=\"").skip(1).map(of).collect::<Vec<_>>()
        });
        cells.collect()
    };
    let want: [&[&str]; 8] = [&[], &["10"], &["5"], &["7"], &["5"], &[], &["0"], &["3"]];
    assert_eq!(cells("Assets:Bank"), want);
    // moved between two of its subaccounts: no change, and still what is left of it
    assert_eq!(cells("Assets").last().unwrap(), &["5"]);
}

/// Subaccounts that add up to nothing still have their rows.
#[test]
fn balances_that_cancel_out_are_shown() {
    let extra = "2021-03-01 * \"move\"\n  Expenses:Food:Out  5 USD\n  Expenses:Food:In  -5 USD\n\
                 2020-01-01 open Expenses:Food:Out\n2020-01-01 open Expenses:Food:In\n";
    let l = Ledger::new("cancel", &format!("{TEXT}{extra}"));
    let (_, html) = get(
        &l.rava(),
        "/account/Expenses:Food/?view=changes&time=2021-03",
    );
    assert!(html.contains("data-wide=\"Expenses:Food:Out\""), "{html}");
}

#[test]
fn the_journal_is_paged_and_ordered() {
    let many: String = (0..501)
        .map(|i| format!("2021-03-01 * \"n{i}\"\n  Expenses:Food  1 EUR\n  Assets:Bank\n"))
        .collect();
    let l = Ledger::new("paged", &format!("{TEXT}{many}"));
    let r = l.rava();
    let count = |q: &str| {
        get(&r, &format!("/journal/{q}"))
            .1
            .matches("data-entry=")
            .count()
    };
    assert_eq!([count(""), count("?page=2"), count("?page=9")], [500, 8, 8]);
    let (_, html) = get(&r, "/journal/?order=asc");
    assert!(
        html.split("data-entry=\"")
            .nth(1)
            .unwrap()
            .starts_with("0\"")
    );
}

#[test]
fn payee_history_respects_range_and_refunds() {
    let extra = r#"2021-03-01 * "Cafe" "first"
  Expenses:Food  8 EUR
  Assets:Bank
2021-03-02 * "Cafe" "refund"
  Expenses:Food  -2 EUR
  Assets:Bank
2021-04-01 * "Cafe" "later"
  Expenses:Food  3 EUR
  Assets:Bank
"#;
    let l = Ledger::new("payee-history", &format!("{TEXT}{extra}"));
    let r = l.rava();
    let (status, html) = get(&r, "/payees/?time=2021-03");
    assert_eq!(status, 200);
    let history = html.split_once("id=\"payee-history\"").unwrap().1;
    assert!(history.contains("data-date=\"2021-03\" data-count=\"2\""));
    assert!(history.contains("data-n=\"6\" data-currency=\"EUR\""));
    assert!(history.find("refund").unwrap() < history.find("first").unwrap());
    assert!(!history.contains("2021-04-01"));
}

/// A payee leads to its entries, whatever is in its name.
#[test]
fn a_payee_filters_itself() {
    let extra =
        "2021-03-01 * \"A (b) \\\"c\\\" + d\" \"x\"\n  Expenses:Food  1 EUR\n  Assets:Bank\n";
    let l = Ledger::new("payee", &format!("{TEXT}{extra}"));
    let r = l.rava();
    let (_, html) = get(&r, "/journal/");
    let link = html.split("class=\"payee\"><a href=\"").nth(1).unwrap();
    let link = link.split('"').next().unwrap().replace("&#38;", "&");
    let (status, html) = get(&r, &link);
    assert_eq!(
        (status, html.matches("data-entry=").count()),
        (200, 1),
        "{link}"
    );
}

#[test]
fn activity_counts_a_split_once_per_account() {
    let extra = r#"2021-03-01 * "Shop" "split"
  Expenses:Food  5 EUR
  Assets:Bank  -2 EUR
  Assets:Bank  -3 EUR
"#;
    let l = Ledger::new("activity", &format!("{TEXT}{extra}"));
    let r = l.rava();
    let (_, html) = get(&r, "/statistics/?time=2021-03");
    let data = html
        .split_once("id=\"activity-data\"")
        .unwrap()
        .1
        .split_once("</template>")
        .unwrap()
        .0;
    assert!(data.contains("data-payees=\"1\""));
    assert!(data.contains("data-date=\"2021-03-01\" data-count=\"1\""));
    assert!(data.contains("data-month=\"2021-03\" data-count=\"1\""));
    assert!(!data.contains("2021-02"));
}

const LISTS: &str = "option \"operating_currency\" \"EUR\"\n\
    2020-01-01 open Assets:Broker\n2020-01-01 open Assets:Bank\n2020-01-01 open Income:Pay\n\
    2020-01-02 * \"buy\"\n  Assets:Broker  2 HOOL {10 EUR}\n  Income:Pay\n\
    2020-01-03 * \"receipt\"\n  document: \"slip.txt\"\n  Assets:Bank  1 EUR\n  Income:Pay\n\
    2020-06-01 price HOOL 12 EUR\n2021-06-01 price HOOL 20 EUR\n\
    2020-01-03 document Assets:Bank \"docs/slip.txt\"\n2020-01-04 document Assets:Bank \"docs/page.html\"\n\
    2020-01-01 query \"mine\" \"SELECT account, sum(position) GROUP BY account\"\n";

#[test]
fn holdings_are_worth_what_they_were_at_the_periods_end() {
    let l = Ledger::new("holdings", LISTS);
    let r = l.rava();
    let (_, now) = get(&r, "/holdings/");
    assert!(
        now.contains("data-n=\"40\"") && now.contains("+100.00%"),
        "{now}"
    );
    let (_, then) = get(&r, "/holdings/?time=2020");
    assert!(
        then.contains("data-n=\"24\"") && then.contains("+20.00%"),
        "{then}"
    );
}

#[test]
fn a_query_runs_over_the_entries_shown() {
    let l = Ledger::new("query", LISTS);
    let r = l.rava();
    let q = "query_string=SELECT+account,+sum(position)+GROUP+BY+account";
    let (_, all) = get(&r, &format!("/query/?{q}"));
    assert!(
        all.contains("data-name=\"Assets:Broker\"") && all.contains("data-name=\"Assets:Bank\"")
    );
    let (_, some) = get(&r, &format!("/query/?{q}&account=Bank"));
    assert!(!some.contains("data-name=\"Assets:Broker\""), "{some}");
    let (status, saved) = get(&r, "/query/?query_string=run+mine");
    assert!(status == 200 && saved.contains("data-name=\"Assets:Broker\""));
    let (status, csv) = get(&r, "/query/result.csv?query_string=run+mine&account=Bank");
    assert_eq!((status, csv.lines().count()), (200, 3), "{csv}");
    for bad in ["SELECT", "run+nothing", "SELECT+nothing", "help"] {
        let (status, html) = get(&r, &format!("/query/?query_string={bad}"));
        assert!(
            status == 400 && html.contains("role=\"alert\""),
            "{bad}: {status}"
        );
    }
}

#[test]
fn a_query_nested_deep_leaves_the_server_running() {
    let l = Ledger::new("nested", LISTS);
    let r = l.rava();
    for (open, close) in [("(", ")"), ("NOT ", ""), ("- ", ""), ("abs(", ")")] {
        let n = 7900 / (open.len() + close.len());
        let q = format!("SELECT {}1{}", open.repeat(n), close.repeat(n)).replace(' ', "+");
        let (status, _) = get(&r, &format!("/query/?query_string={q}"));
        assert!(status == 200 || status == 400, "{open}: {status}");
    }
    let (status, _) = get(&r, &format!("/query/?query_string={}", "(".repeat(9000)));
    assert_eq!(status, 400);
}

#[test]
fn only_the_ledgers_documents_are_served() {
    let l = Ledger::new("documents", LISTS);
    let docs = l.0.join("docs");
    std::fs::create_dir_all(&docs).unwrap();
    std::fs::write(docs.join("slip.txt"), "a receipt").unwrap();
    std::fs::write(docs.join("page.html"), "<script>1</script>").unwrap();
    std::fs::write(docs.join("other.txt"), "not a document").unwrap();
    let r = l.rava();
    let at = |p: &str| r.respond(&format!("/document/?name={}", docs.join(p).display()), "");
    let slip = at("slip.txt");
    assert_eq!((slip.status, &*slip.body), (200, &b"a receipt"[..]));
    assert!(slip.disposition.unwrap().starts_with("inline"));
    let page = at("page.html");
    assert_eq!(page.content_type, "application/octet-stream");
    assert!(page.disposition.unwrap().starts_with("attachment"));
    for no in [
        "other.txt",
        "../docs/slip.txt",
        "../main.bean",
        "/etc/hosts",
        "%2e%2e/docs/slip.txt",
    ] {
        assert_eq!(at(no).status, 404, "{no}");
    }
    // an entry leads to the document its metadata names
    let (_, journal) = get(&r, "/journal/");
    assert!(
        journal.matches("/document/?name=").count() == 3,
        "{journal}"
    );
}

#[test]
fn an_incomplete_ledger_still_lists_its_errors() {
    let l = Ledger::new(
        "errors",
        "include \"gone.beancount\"\n2020-01-01 open assets:Bad\n",
    );
    let r = l.rava();
    let (status, html) = get(&r, "/errors/");
    assert!(status == 200 && html.contains("main.bean:2"), "{html}");
    assert!(!get(&r, "/statistics/").1.contains("data-n"));
}

const BUDGETS: &str = "option \"operating_currency\" \"EUR\"\n\
    2020-01-01 open Assets:Bank\n2020-01-01 open Expenses:Food\n2020-01-01 open Expenses:Food:Out\n2020-01-01 open Expenses:Fun\n\
    2020-01-01 custom \"budget\" Expenses:Food \"monthly\" 300 EUR\n\
    2020-01-01 custom \"budget\" Expenses:Food:Out \"daily\" 1 EUR\n\
    2020-01-01 custom \"budget\" Expenses:Fun \"yearly\" 366 EUR\n\
    2020-01-05 * \"shop\"\n  Expenses:Food  100 EUR\n  Assets:Bank\n\
    2020-01-06 * \"dinner\"\n  Expenses:Food:Out  50 EUR\n  Assets:Bank\n";

#[test]
fn budgets_are_set_against_what_was_spent() {
    let l = Ledger::new("budgets", BUDGETS);
    let r = l.rava();
    let (_, html) = get(&r, "/income-statement/?time=2020-01");
    // the food with what is under it: 300 and 31 days at 1; dinners went over; nothing was spent on fun
    for (account, spent, left) in [
        ("Expenses:Food", "150", "181"),
        ("Expenses:Food:Out", "50", "-19"),
        ("Expenses:Fun", "0", "31"),
    ] {
        let row = html
            .split(&format!("data-budgeted=\"{account}\""))
            .nth(1)
            .unwrap();
        let row = row.split("</tr>").next().unwrap();
        let n = |key: &str| {
            row.split(&format!("{key}=\""))
                .nth(1)
                .unwrap()
                .split('"')
                .next()
                .unwrap()
                .parse::<f64>()
                .unwrap()
                .round()
        };
        assert_eq!(
            (n("data-spent"), n("data-left")),
            (spent.parse().unwrap(), left.parse().unwrap()),
            "{account}: {row}"
        );
        assert_eq!(
            row.contains("class=\"over\""),
            left.starts_with('-'),
            "{account}"
        );
    }
    // without a period there is nothing to hold them to
    assert!(!get(&r, "/income-statement/").1.contains("data-budgeted"));
    let (_, html) = get(
        &r,
        "/account/Expenses:Food/?time=2020-01&view=changes&interval=month",
    );
    assert!(
        html.contains("data-stat=\"left\"") && html.contains("limit over"),
        "{html}"
    );
}

#[test]
fn the_journal_is_exported_as_a_ledger() {
    let l = Ledger::new(
        "export",
        "option \"title\" \"My \\\"own\\\" book\"\n2020-01-01 open Assets:Bank\n2020-01-01 open Equity:Open\n\
        2020-01-01 pad Assets:Bank Equity:Open\n2020-01-02 event \"home\" \"the \\\"old\\\" one\"\n2020-02-01 balance Assets:Bank  5 EUR\n",
    );
    let r = l.rava();
    let file = r.respond("/journal/journal.beancount", "");
    assert_eq!(file.status, 200);
    assert!(file.disposition.unwrap().starts_with("attachment"));
    let text = String::from_utf8(file.body).unwrap();
    assert!(
        text.contains("\"the \\\"old\\\" one\"")
            && text.contains("Padding inserted")
            && !text.contains(" pad "),
        "{text}"
    );
    // it loads to the same balance, without an error
    let back = Ledger::new("exported", &text);
    let again = back.rava();
    assert!(get(&again, "/balance-sheet/").1.contains("data-n=\"5\""));
    assert!(!get(&again, "/errors/").1.contains("main.bean:"));
    assert_eq!(
        r.respond("/journal/journal.beancount?time=nonsense", "")
            .status,
        400
    );
}

const EXTRAS: &str = "2021-01-01 open Assets:Bank\n  fava-uptodate-indication: TRUE\n2021-01-01 open Assets:Old\n  fava-uptodate-indication: TRUE\n\
    2021-01-01 open Assets:Off\n  fava-uptodate-indication: TRUE\n2021-01-01 open Income:Pay\n\
    2021-01-02 * \"a\"\n  Assets:Bank  1 EUR\n  Assets:Old  1 EUR\n  Assets:Off  1 EUR\n  Income:Pay\n\
    2021-06-10 balance Assets:Bank  1 EUR\n2021-06-11 balance Assets:Off  2 EUR\n\
    2021-06-15 event \"trip\" \"today\"\n2021-06-21 event \"trip\" \"in six days\"\n2021-06-22 event \"trip\" \"later\"\n\
    2021-01-01 custom \"fava-sidebar-link\" \"Then\" \"../income_statement?time=2014\"\n\
    2021-01-01 custom \"fava-sidebar-link\" \"Month\" \"/jump?time=month\"\n\
    2021-01-01 custom \"fava-sidebar-link\" \"No tag\" \"/toggle?filter=-%23a\"\n\
    2021-01-01 custom \"fava-sidebar-link\" \"Bad\" \"javascript:alert(1)\"\n\
    2021-01-01 custom \"fava-option\" \"default-page\" \"balance_sheet/?time=year\"\n\
    2021-01-01 custom \"fava-option\" \"auto-reload\" \"true\"\n";

/// Where the link called `name` leads.
fn leads(html: &str, name: &str) -> Option<String> {
    let a = html
        .split("<a ")
        .find(|a| a.contains(&format!(">{name}<")))?;
    Some(
        a.split("href=\"")
            .nth(1)?
            .split('"')
            .next()?
            .replace("&#38;", "&")
            .replace("&amp;", "&"),
    )
}

#[test]
fn the_sidebar_has_the_ledgers_links_and_the_events_to_come() {
    let l = Ledger::new("extras", EXTRAS);
    let r = l.rava();
    let (_, html) = get(&r, "/journal/?time=2021&filter=%23b");
    assert_eq!(
        leads(&html, "Then").as_deref(),
        Some("/income-statement/?time=2014")
    );
    assert_eq!(
        leads(&html, "Month").as_deref(),
        Some("/journal/?filter=%23b&time=month")
    );
    assert_eq!(
        leads(&html, "No tag").as_deref(),
        Some("/journal/?time=2021&filter=%23b%20-%23a")
    );
    assert!(!html.contains("javascript:"));
    let (_, html) = get(&r, "/journal/?filter=%23b+-%23a");
    assert_eq!(
        leads(&html, "No tag").as_deref(),
        Some("/journal/?filter=%23b")
    );
    // today and in six days, of the week ahead
    assert!(html.contains("Events<b>2</b>"), "{html}");
    assert_eq!(
        r.respond("/", "").location.as_deref(),
        Some("/balance-sheet/?time=year")
    );
    assert!(html.contains("data-reload"));
}

#[test]
fn an_account_shows_how_it_stands() {
    let l = Ledger::new("standing", EXTRAS);
    let r = l.rava();
    let (_, html) = get(&r, "/balance-sheet/");
    for (account, class) in [
        ("Assets:Bank", "good"),
        ("Assets:Off", "bad"),
        ("Assets:Old", "late"),
    ] {
        let row = html
            .split("<tr ")
            .find(|t| t.contains(&format!("data-account=\"{account}\"")))
            .unwrap();
        assert!(row.contains(&format!("dot-{class}")), "{account}: {row}");
    }
    assert!(get(&r, "/account/Assets:Off/").1.contains("dot-bad"));
}

#[test]
fn several_ledgers_are_apart() {
    let one = Ledger::new("one", TEXT);
    let two = Ledger::new("two", EXTRAS);
    let path = |l: &Ledger| l.0.join("main.bean").to_str().unwrap().to_owned();
    let today = Date::new(2021, 6, 15).unwrap();
    let r = Rava::new(&[path(&one), path(&two)], Some(Lang::En), move || today);
    assert_eq!(
        r.respond("/", "").location.as_deref(),
        Some("/@main/overview/")
    );
    let (status, html) = get(&r, "/@main/income-statement/?time=2021");
    assert!(status == 200 && html.contains("Expenses:Food"));
    // every link of its own begins with its address
    let hrefs = html
        .split("href=\"/")
        .skip(1)
        .filter(|h| !h.starts_with("static/"));
    let other: Vec<&str> = hrefs
        .map(|h| h.split('"').next().unwrap())
        .filter(|h| !h.starts_with("@main/"))
        .collect();
    assert_eq!(other.len(), 1, "{other:?}");
    let second = format!("/{}", other[0]);
    assert_eq!(
        r.respond(&second, "").location.unwrap(),
        format!("{}balance-sheet/?time=year", second)
    );
    let (_, html) = get(&r, &format!("{second}journal/"));
    assert!(html.contains("in six days") && !html.contains("lunch"));
    for no in [
        "/income-statement/",
        "/@main",
        "/@mainx/journal/",
        "/@none/journal/",
    ] {
        assert_eq!(r.respond(no, "").status, 404, "{no}");
    }
}

#[test]
fn a_changed_ledger_has_another_version() {
    let l = Ledger::new("version", TEXT);
    let r = l.rava();
    std::thread::sleep(std::time::Duration::from_millis(20));
    get(&r, "/version");
    let first = get(&r, "/version");
    assert_eq!(first, get(&r, "/version"));
    l.write(
        "main.bean",
        &format!("{TEXT}2021-03-01 note Assets:Bank \"x\"\n"),
    );
    assert_ne!(first, get(&r, "/version"));
}

#[test]
fn income_is_split_by_source() {
    let l = Ledger::new(
        "sources",
        "2021-01-01 open Assets:Bank\n2021-01-01 open Income:Job:Pay\n2021-01-01 open Income:Interest\n\
         2021-01-02 * \"a\"\n  Assets:Bank  100 EUR\n  Income:Job:Pay  -90 EUR\n  Income:Interest  -10 EUR\n",
    );
    let (_, html) = get(&l.rava(), "/income-statement/?time=2021");
    for (source, total) in [("Income:Job", "90"), ("Income:Interest", "10")] {
        assert!(
            html.contains(&format!("data-key=\"source\" data-group=\"{source}\"")),
            "{html}"
        );
        let sums = html
            .split("<tfoot>")
            .nth(1)
            .unwrap()
            .split("</tfoot>")
            .next()
            .unwrap();
        assert!(sums.contains(&format!("data-n=\"{total}\"")), "{sums}");
    }
}

// ── what the pages write ──

const WRITTEN: &str = "option \"documents\" \"papers\"\r\n2021-01-01 open Assets:Bank\r\n2021-01-01 open Expenses:Food\r\n\r\n\
    2021-01-05 * \"Shop\" \"first\"\r\n  Assets:Bank  -5 EUR\r\n  Expenses:Food\r\n\r\n\
    2021-01-09 balance Assets:Bank  -5 EUR\r\n";

fn post(r: &Rava, path: &str, body: &serde_json::Value) -> (u16, serde_json::Value) {
    let x = r.post(path, r.token(), body.to_string().as_bytes(), "");
    let v = serde_json::from_slice(&x.body).unwrap_or_default();
    (x.status, v)
}

/// The page of the entry that `text` is in: its id and what its text is known by.
fn entry_of(r: &Rava, text: &str) -> (String, String) {
    let (_, html) = get(r, "/journal/?order=asc");
    let ids = html
        .split("data-id=\"")
        .skip(1)
        .map(|s| s.split('"').next().unwrap());
    for id in ids {
        let (status, page) = get(r, &format!("/entry/{id}/"));
        assert_eq!(status, 200);
        let written = page.split("<textarea").nth(1).unwrap();
        let written = written.split("</textarea>").next().unwrap();
        if written.contains(text) {
            let was = page
                .split("data-was=\"")
                .nth(1)
                .unwrap()
                .split('"')
                .next()
                .unwrap();
            return (id.to_owned(), was.to_owned());
        }
    }
    panic!("no entry with {text}");
}

impl Ledger {
    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.0.join(name)).unwrap()
    }
}

#[test]
fn an_entry_is_changed_and_nothing_else() {
    let l = Ledger::new("change", WRITTEN);
    let r = l.rava();
    let (id, was) = entry_of(&r, "first");
    let new = "2021-01-05 * \"Shop\" \"second\"\n  Assets:Bank  -5 EUR\n  Expenses:Food";
    let body = json!({"id": id, "was": was, "text": new});
    assert_eq!(post(&r, "/edit/entry", &body).0, 200);
    assert_eq!(l.read("main.bean"), WRITTEN.replace("first", "second"));
    // the page's text is no longer what is there
    let (status, v) = post(&r, "/edit/entry", &body);
    assert!(status == 409 || status == 404, "{v}");
    assert_eq!(l.read("main.bean"), WRITTEN.replace("first", "second"));
}

#[test]
fn a_change_that_adds_errors_waits_for_a_yes() {
    let l = Ledger::new("errors-added", WRITTEN);
    let r = l.rava();
    let (id, was) = entry_of(&r, "first");
    let mut body = json!({"id": id, "was": was});
    let (status, v) = post(&r, "/edit/delete", &body);
    assert_eq!(status, 422);
    assert_eq!(v["errors"].as_array().unwrap().len(), 1, "{v}");
    assert_eq!(l.read("main.bean"), WRITTEN);
    body["force"] = true.into();
    assert_eq!(post(&r, "/edit/delete", &body).0, 200);
    let left = l.read("main.bean");
    assert!(!left.contains("Shop") && left.contains("balance"));
    assert!(!left.contains("\r\n\r\n\r\n"), "{left:?}");
}

#[test]
fn a_file_changed_meanwhile_is_left_alone() {
    let l = Ledger::new("meanwhile", WRITTEN);
    let r = l.rava();
    let (id, was) = entry_of(&r, "first");
    let file = l.0.join("main.bean").to_str().unwrap().to_owned();
    let (_, source) = get(&r, &format!("/source?file={file}"));
    let source: serde_json::Value = serde_json::from_str(&source).unwrap();
    let theirs = WRITTEN.replace("first", "theirs, longer");
    l.write("main.bean", &theirs);
    let entry = json!({"id": id, "was": was, "text": "2021-01-05 * \"mine\"", "force": true});
    let whole = json!({"file": file, "was": source["was"], "text": "mine"});
    for (path, body) in [
        ("/edit/entry", &entry),
        ("/edit/delete", &entry),
        ("/edit/source", &whole),
    ] {
        let status = post(&r, path, body).0;
        assert!(status == 409 || status == 404, "{path}: {status}");
        assert_eq!(l.read("main.bean"), theirs);
    }
}

#[test]
fn a_source_saved_as_it_was_keeps_its_bytes() {
    let mixed = "\r\n; a\n2021-01-01 open Assets:Bank\r\n; no end";
    let l = Ledger::new("bytes", mixed);
    let r = l.rava();
    let file = l.0.join("main.bean").to_str().unwrap().to_owned();
    let read = || -> serde_json::Value {
        serde_json::from_str(&get(&r, &format!("/source?file={file}")).1).unwrap()
    };
    let v = read();
    let (status, saved) = post(
        &r,
        "/edit/source",
        &json!({"file": file, "was": v["was"], "text": v["text"]}),
    );
    assert_eq!((status, l.read("main.bean")), (200, mixed.to_owned()));
    let text = v["text"].as_str().unwrap().replace("; a", "; b");
    let (status, _) = post(
        &r,
        "/edit/source",
        &json!({"file": file, "was": saved["was"], "text": text}),
    );
    assert_eq!(
        (status, l.read("main.bean")),
        (200, mixed.replace("; a\n", "; b\r\n"))
    );
    let other = json!({"file": "/etc/hosts", "was": "", "text": ""});
    assert_eq!(post(&r, "/edit/source", &other).0, 404);
    assert_eq!(get(&r, "/source?file=/etc/hosts").0, 404);
}

fn shop(narration: &str) -> serde_json::Value {
    json!({"kind": "transaction", "date": "2021-01-07", "flag": "*", "payee": "Shop", "narration": narration, "marks": "#a ^b",
        "postings": [{"account": "Assets:Bank", "amount": "-2 EUR"}, {"account": "Expenses:Food", "amount": ""}, {"account": "", "amount": ""}]})
}

#[test]
fn a_new_entry_goes_where_it_belongs() {
    let l = Ledger::new("new", WRITTEN);
    let r = l.rava();
    let mut look = shop("say \"hi\"");
    look["look"] = true.into();
    let (status, v) = post(&r, "/edit/add", &look);
    assert_eq!((status, l.read("main.bean")), (200, WRITTEN.to_owned()));
    assert_eq!(
        v["errors"].as_array().unwrap().len(),
        1,
        "the balance after it: {v}"
    );
    let mut body = shop("say \"hi\"");
    assert_eq!(post(&r, "/edit/add", &body).0, 422);
    body["force"] = true.into();
    assert_eq!(post(&r, "/edit/add", &body).0, 200);
    let text = v["text"].as_str().unwrap().replace('\n', "\r\n");
    assert!(
        text.starts_with("2021-01-07 * \"Shop\" \"say \\\"hi\\\"\" #a ^b\r\n"),
        "{text}"
    );
    let at = WRITTEN.find("\r\n2021-01-09").unwrap();
    let want = format!("{}\r\n{text}{}", &WRITTEN[..at], &WRITTEN[at..]);
    assert_eq!(l.read("main.bean"), want);
    let note = json!({"kind": "note", "date": "2021-02-01", "account": "Assets:Bank", "comment": "called"});
    assert_eq!(post(&r, "/edit/add", &note).0, 200);
    let end = "\r\n\r\n2021-02-01 note Assets:Bank \"called\"\r\n";
    assert!(l.read("main.bean").ends_with(end));
}

#[test]
fn the_form_brings_one_entry_and_nothing_else() {
    let l = Ledger::new("one-entry", WRITTEN);
    let r = l.rava();
    let with = |k: &str, v: serde_json::Value| {
        let mut b = shop("x");
        b[k] = v;
        b["force"] = true.into();
        b
    };
    let two = "x\"\n\noption \"title\" \"y\"\n2021-01-01 open Assets:X";
    let bad = [
        with("payee", two.into()),
        with("narration", "a\rb".into()),
        with("marks", "#a\n2021-01-01 open Assets:X".into()),
        with("date", "2021-02-30".into()),
        with(
            "postings",
            json!([{"account": "Assets:Bank 1 EUR\n  Assets:X", "amount": ""}]),
        ),
        with(
            "postings",
            json!([{"account": "nobody", "amount": "1 EUR"}]),
        ),
        with("postings", json!([{"account": "", "amount": "1 EUR"}])),
        with(
            "postings",
            json!([{"account": "Assets:Bank", "amount": "1 EUR 2"}]),
        ),
        json!({"kind": "balance", "date": "2021-02-01", "account": "Assets:Bank", "amount": "", "force": true}),
        json!({"kind": "note", "date": "2021-02-01", "account": "", "comment": "x", "force": true}),
    ];
    for b in bad {
        let (status, v) = post(&r, "/edit/add", &b);
        assert_eq!(status, 400, "{b}: {v}");
        assert_eq!(l.read("main.bean"), WRITTEN);
    }
}

#[test]
fn the_ledgers_options_say_where_an_entry_goes() {
    let main = "include \"2020.bean\"\ninclude \"2021.bean\"\n2020-01-01 open Assets:Bank\n2020-01-01 open Expenses:Food\n";
    let l = Ledger::new("where", main);
    let years = ["2020", "2021"].map(|y| format!("{y}-01-01 * \"{y}\"\n  Assets:Bank  0 EUR\n"));
    l.write("2020.bean", &years[0]);
    l.write("2021.bean", &years[1]);
    let r = l.rava();
    let goes = |date: &str| {
        let mut b = shop("x");
        b["look"] = true.into();
        b["date"] = date.into();
        post(&r, "/edit/add", &b).1["file"].clone()
    };
    assert_eq!(
        (goes("2020-05-01"), goes("2021-05-01")),
        (json!("2020.bean"), json!("2021.bean"))
    );
    let option = |k: &str, v: &str| format!("2020-06-01 custom \"fava-option\" \"{k}\" \"{v}\"\n");
    l.write(
        "main.bean",
        &format!("{main}{}", option("default-file", "2020.bean")),
    );
    assert_eq!(goes("2021-05-01"), json!("2020.bean"));
    let marked = format!("; food\n{}; rest\n", option("insert-entry", ".*:Food"));
    l.write("2020.bean", &format!("{}{marked}", years[0]));
    assert_eq!(goes("2020-05-01"), json!("2020.bean"));
    assert_eq!(post(&r, "/edit/add", &shop("x")).0, 200);
    let now = l.read("2020.bean");
    assert!(now.contains("; food\n2021-01-07 * \"Shop\""), "{now}");
    assert!(now.contains("\n\n2020-06-01 custom"), "{now}");
}

#[test]
fn documents_are_put_named_and_moved() {
    let l = Ledger::new("papers", WRITTEN);
    let r = l.rava();
    let up = |q: &str, body: &[u8]| {
        let x = r.post(&format!("/edit/document?{q}"), r.token(), body, "");
        (x.status, String::from_utf8(x.body).unwrap())
    };
    let bank = "account=Assets:Bank&date=2021-01-05";
    let (status, v) = up(&format!("{bank}&name=a/../..%2Fb.txt"), b"one");
    assert_eq!(status, 200, "{v}");
    let first = "papers/Assets/Bank/2021-01-05 a .. .. b.txt";
    assert_eq!(l.read(first), "one");
    assert_eq!(up(&format!("{bank}&name=a .. .. b.txt"), b"two").0, 400);
    assert_eq!(l.read(first), "one");
    for q in [
        "account=Assets:No&name=x",
        "account=Assets:Bank&name=..",
        "account=Assets:Bank&name=x&folder=/etc",
    ] {
        assert_eq!(up(q, b"x").0, 400, "{q}");
    }
    // a date that isn't exactly YYYY-MM-DD is not taken: it can't lead out of the folder
    for date in ["2021-01-05/../../..", "2021/01/05", "2021-01-05x"] {
        let (status, v) = up(
            &format!("account=Assets:Bank&date={date}&name=out.txt"),
            b"x",
        );
        assert_eq!(status, 200, "{v}");
        let file = serde_json::from_str::<serde_json::Value>(&v).unwrap()["file"].clone();
        let file = file.as_str().unwrap().to_owned();
        assert!(file.starts_with("papers/Assets/Bank/"), "{date}: {file}");
        assert!(!file.contains(date), "{date}: {file}");
        std::fs::remove_file(l.0.join(&file)).unwrap();
    }
    let (id, was) = entry_of(&r, "first");
    let (status, v) = up(&format!("{bank}&name=c.txt&id={id}&was={was}"), b"c");
    assert_eq!(status, 200, "{v}");
    let named = "\"first\"\r\n  document: \"2021-01-05 c.txt\"\r\n  Assets";
    assert!(l.read("main.bean").contains(named));
    let v: serde_json::Value = serde_json::from_str(&v).unwrap();
    let (new, new_was) = entry_of(&r, "first");
    assert_eq!(
        (v["id"].as_str(), v["was"].as_str()),
        (Some(&*new), Some(&*new_was))
    );
    // it isn't as it was: the document isn't kept either
    let (status, _) = up(&format!("{bank}&name=d.txt&id={id}&was={was}"), b"d");
    assert!(status == 409 || status == 404);
    assert!(!l.0.join("papers/Assets/Bank/2021-01-05 d.txt").exists());

    let path = |p: &str| l.0.join(p).to_str().unwrap().to_owned();
    let to = |file: &str, name: &str| json!({"file": path(file), "account": "Expenses:Food", "name": name});
    let second = "papers/Assets/Bank/2021-01-05 c.txt";
    assert_eq!(
        post(&r, "/edit/move", &to(second, "2021-01-05 c.txt")).0,
        400
    );
    assert!(l.0.join(second).exists());
    assert_eq!(post(&r, "/edit/move", &to(first, "b.txt")).0, 200);
    assert_eq!(l.read("papers/Expenses/Food/2021-01-05 b.txt"), "one");
    assert!(!l.0.join(first).exists());
    assert_eq!(post(&r, "/edit/move", &to("main.bean", "b.txt")).0, 404);
}

#[test]
fn the_editor_asks_without_leaving_a_trace() {
    let l = Ledger::new("asks", WRITTEN);
    std::fs::create_dir_all(l.0.join("papers")).unwrap();
    let r = l.rava();
    let file = l.0.join("main.bean").to_str().unwrap().to_owned();
    let text = WRITTEN.replace("\r\n", "\n");
    let broken = text.replace("  Expenses:Food\n", "  Expenses:Foo\n");
    let ask = |what: &str, text: &str, line: u32, character: u32| {
        let position = json!({"line": line, "character": character});
        let (status, v) = post(
            &r,
            "/edit/ask",
            &json!({"file": file, "what": what, "text": text, "position": position}),
        );
        assert_eq!(status, 200);
        v
    };
    let v = ask("check", &broken, 0, 0);
    assert_eq!(v["errors"][0]["range"]["start"]["line"], 6, "{v}");
    assert!(!v["fixes"].as_array().unwrap().is_empty(), "{v}");
    assert_eq!(
        ask("check", &text, 0, 0)["errors"]
            .as_array()
            .map_or(0, Vec::len),
        0
    );
    let names = ask(
        "complete",
        &text.replace("  Expenses:Food\n", "  Ex:F\n"),
        6,
        6,
    );
    assert_eq!(names[0]["label"], "Expenses:Food", "{names}");
    assert_eq!(ask("define", &text, 6, 6)["line"], 2);
    assert_eq!(l.read("main.bean"), WRITTEN);
}

#[test]
fn a_fix_in_another_file_changes_only_that() {
    let main = "include \"b.bean\"\n2021-01-01 open Assets:Bank\n";
    let l = Ledger::new("others", main);
    let other = "2021-01-05 * \"咖啡😀\" \"x\"\r\n  Assets:Bank  0 EUR\r\n; end";
    l.write("b.bean", other);
    let r = l.rava();
    let file = l.0.join("b.bean").to_str().unwrap().to_owned();
    let v: serde_json::Value =
        serde_json::from_str(&get(&r, &format!("/source?file={file}")).1).unwrap();
    let at = |line: u32, from: u32, to: u32| json!({"start": {"line": line, "character": from}, "end": {"line": line, "character": to}});
    // columns are UTF-16's: the emoji is two
    let edits = json!([
        {"range": at(1, 0, 0), "newText": "  a: 1\n"},
        {"range": at(0, 21, 22), "newText": "y"},
    ]);
    let body = json!({"files": [{"file": file, "was": v["was"], "edits": edits}]});
    assert_eq!(post(&r, "/edit/others", &body).0, 200);
    let want = other.replace("\"x\"\r\n", "\"y\"\r\n  a: 1\r\n");
    assert_eq!(
        (l.read("b.bean"), l.read("main.bean")),
        (want.clone(), main.to_owned())
    );
    assert_eq!(post(&r, "/edit/others", &body).0, 409);
    assert_eq!(l.read("b.bean"), want);
}

#[test]
fn writing_needs_the_servers_token() {
    let l = Ledger::new("token", WRITTEN);
    let r = l.rava();
    let body = shop("x").to_string();
    for token in ["", "0", &r.token()[1..]] {
        assert_eq!(r.post("/edit/add", token, body.as_bytes(), "").status, 403);
    }
    // a GET never writes
    for path in ["/edit/add", "/edit/delete", "/edit/source"] {
        assert_eq!(r.respond(path, "").status, 404);
    }
    assert_eq!(l.read("main.bean"), WRITTEN);
}

// ── statements ──

const IMPORTERS: &str = "[[importer]]\nname = \"bank\"\nfiles = \"bank*.csv\"\naccount = \"Assets:Bank\"\ncurrency = \"EUR\"\n\
    [importer.columns]\ndate = { column = \"D\" }\namount = { column = \"A\" }\nnarration = \"N\"\n\
    [[rule]]\nwhen = { narration = \"rent\" }\nset = { account = \"Expenses:Rent\" }\n";

fn statements(name: &str, option: &str) -> Ledger {
    let l = Ledger::new(
        name,
        &format!(
            "{option}option \"documents\" \"papers\"\n\
        2021-01-01 open Assets:Bank\n2021-01-01 open Expenses:Food\n2021-01-01 open Expenses:Rent\n\
        2021-01-01 custom \"fava-option\" \"import-config\" \"import.py\"\n\
        2021-01-01 custom \"fava-option\" \"import-dirs\" \"in\"\n\n\
        2021-01-05 * \"known\"\n  Assets:Bank  -5 EUR\n  Expenses:Food\n"
        ),
    );
    std::fs::create_dir_all(l.0.join("in")).unwrap();
    std::fs::create_dir_all(l.0.join("papers")).unwrap();
    l.write("import.toml", IMPORTERS);
    l.write(
        "in/bank1.csv",
        "D,A,N\n2021-01-05,-5,known\n2021-01-20,-7,<b>lunch\n2021-01-03,-300,rent\n",
    );
    l.write("in/notes.txt", "x");
    l
}

fn real(l: &Ledger, name: &str) -> String {
    std::fs::canonicalize(l.0.join(name))
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned()
}

/// The texts on a review page, and whether each is a duplicate.
fn proposals(html: &str) -> Vec<(String, bool)> {
    let text = |t: &str| {
        let t = t
            .split("<textarea")
            .nth(1)
            .unwrap()
            .split_once('>')
            .unwrap()
            .1;
        let t = t.split("</textarea>").next().unwrap();
        ["&#34;\"", "&#60;<", "&#62;>"]
            .iter()
            .fold(t.to_owned(), |t, r| t.replace(&r[..5], &r[5..]))
    };
    let each = html.split("<tbody class=\"").skip(1);
    each.map(|t| (text(t), t.starts_with("duplicate")))
        .collect()
}

#[test]
fn statements_are_listed_and_reviewed() {
    let l = statements("review", "");
    let r = l.rava();
    let (status, html) = get(&r, "/import/");
    assert_eq!(status, 200);
    assert!(
        html.contains("in/bank1.csv</a>")
            && html.contains("<li><a")
            && html.contains("in/notes.txt")
    );
    let (_, html) = get(&r, &format!("/import/?file={}", real(&l, "in/bank1.csv")));
    let all = proposals(&html);
    let want = [
        ("2021-01-05 * \"known\"\n  Assets:Bank  -5 EUR\n", true),
        ("2021-01-20 * \"<b>lunch\"\n  Assets:Bank  -7 EUR\n", false),
        (
            "2021-01-03 * \"rent\"\n  Assets:Bank    -300 EUR\n  Expenses:Rent\n",
            false,
        ),
    ];
    let mut have: Vec<_> = all.iter().map(|(t, d)| (&**t, *d)).collect();
    let mut want = want.to_vec();
    have.sort_unstable();
    want.sort_unstable();
    assert_eq!(have, want);
    assert!(!html.contains("<b>lunch"));
    // no other file is read
    l.write("bank2.csv", "D,A,N\n2021-01-05,-5,secret\n");
    let (_, html) = get(&r, &format!("/import/?file={}", real(&l, "bank2.csv")));
    assert!(!html.contains("secret"));
    assert_eq!(
        get(&r, &format!("/document/?name={}", real(&l, "bank2.csv"))).0,
        404
    );
    assert_eq!(
        get(&r, &format!("/document/?name={}", real(&l, "in/bank1.csv"))).0,
        200
    );
}

#[test]
fn a_ledger_with_favas_importers_alone_is_told_what_is_missing() {
    let l = statements("no-toml", "");
    std::fs::remove_file(l.0.join("import.toml")).unwrap();
    let (status, html) = get(&l.rava(), "/import/");
    assert_eq!(status, 200);
    assert!(html.contains("docs/import.md): import.toml</p>"));
}

#[test]
fn accepted_entries_go_where_new_ones_do() {
    let l = statements("accepted", "include \"feb.bean\"\n");
    l.write(
        "feb.bean",
        "2021-01-15 * \"mid\"\r\n  Assets:Bank  0 EUR\r\n",
    );
    let r = l.rava();
    let lunch = "2021-01-20 * \"lunch\"\n  Assets:Bank  -7 EUR\n";
    let rent = "2021-01-03 * \"rent\"\n  Assets:Bank  -300 EUR\n  Expenses:Rent\n";
    let main = l.read("main.bean");
    // unbalanced: said first
    assert_eq!(
        post(&r, "/edit/import", &json!({"entries": [lunch, rent]})).0,
        422
    );
    assert_eq!(
        (l.read("main.bean"), l.read("feb.bean").len()),
        (main.clone(), 42)
    );
    let whole = format!("{lunch}  Expenses:Food\n");
    let (status, v) = post(
        &r,
        "/edit/import",
        &json!({"entries": [whole], "version": "0"}),
    );
    assert_eq!((status, v["errors"].as_array().unwrap().len()), (422, 1));
    let (status, v) = post(&r, "/edit/import", &json!({"entries": [whole, rent]}));
    assert_eq!(
        (status, &v["written"]),
        (200, &json!([["feb.bean", 1], ["main.bean", 1]]))
    );
    assert!(l.read("feb.bean").ends_with(
        "0 EUR\r\n\r\n2021-01-20 * \"lunch\"\r\n  Assets:Bank  -7 EUR\r\n  Expenses:Food\r\n"
    ));
    assert!(l.read("main.bean").contains(rent));
    for bad in [
        "",
        "; x",
        "option \"title\" \"x\"",
        "2021-01-01 open Assets:A\n2021-01-01 open Assets:B",
        "2021-01-01 * \"x",
    ] {
        let (status, v) = post(
            &r,
            "/edit/import",
            &json!({"entries": [bad], "force": true}),
        );
        assert_eq!(status, 400, "{bad}: {v}");
    }
    assert_eq!(post(&r, "/edit/import", &json!({"entries": []})).0, 400);
}

#[test]
fn a_statement_is_put_in_and_moved_to_the_documents() {
    let l = statements("filed", "");
    let r = l.rava();
    let up = |name: &str| {
        r.post(
            &format!("/edit/statement?name={name}"),
            r.token(),
            b"D,A,N\n",
            "",
        )
        .status
    };
    assert_eq!((up("../bank3.csv"), up("bank1.csv")), (200, 400));
    assert!(
        l.0.join("in/ bank3.csv").exists()
            || l.0.join("in/bank3.csv").exists()
            || l.0.join("in/. bank3.csv").exists()
    );
    assert!(!l.0.join("bank3.csv").exists());
    let body = json!({"file": real(&l, "in/bank1.csv"), "account": "Assets:Bank", "name": "bank1.csv", "date": "2021-01-31"});
    assert_eq!(post(&r, "/edit/move", &body).0, 200);
    assert!(
        l.0.join("papers/Assets/Bank/2021-01-31 bank1.csv").exists()
            && !l.0.join("in/bank1.csv").exists()
    );
}

const PLANS: &str = "2021-04-30 custom \"recurring\" \"<b>Rent\" \"monthly\" Assets:Bank -300 EUR Expenses:Rent\n\
    2021-01-01 custom \"budget\" Expenses:Food \"monthly\" 30 EUR\n\
    2021-01-01 custom \"goal\" \"Trip\" Assets:Bank 1000 EUR 2021-12-31\n\
    2021-01-01 custom \"goal\" \"No day\" Assets:Bank 1000 EUR\n\
    2020-01-01 open Assets:Bank\n2020-01-01 open Expenses:Rent\n2020-01-01 open Expenses:Food\n\
    2020-01-01 open Equity:Start\n\
    2021-01-01 * \"start\"\n  Assets:Bank  900 EUR\n  Equity:Start\n\
    2021-05-02 * \"April's\"\n  Assets:Bank  -300 EUR\n  Expenses:Rent\n";

#[test]
fn calendar_uses_the_price_in_force_on_each_date() {
    let ledger = Ledger::new(
        "renewal-prices",
        r#"2020-01-01 open Assets:Bank
2020-01-01 open Expenses:Rent
2021-06-20 custom "recurring" "Rent" "monthly" Assets:Bank -300.00 EUR Expenses:Rent
2021-07-20 custom "recurring" "Rent" "monthly" Assets:Bank -350.00 EUR Expenses:Rent
"#,
    );
    let (_, page) = get(&ledger.rava(), "/planning/");
    assert!(page.contains("data-price=\"−300.00 EUR\">2021-06-20 </i>"));
    assert!(page.contains("data-price=\"−350.00 EUR\">2021-07-20 2021-08-20 "));
}

#[test]
fn what_is_due_is_offered_and_written() {
    let l = Ledger::new("plans", PLANS);
    let r = l.rava();
    let (status, html) = get(&r, "/planning/");
    assert_eq!(status, 200);
    assert!(!html.contains("<b>Rent"), "{html}");
    assert!(html.contains("main.bean:4</a> not `custom"), "{html}");
    // April's is there; May's isn't
    assert_eq!(html.matches("data-offer=").count(), 1);
    assert!(html.contains("data-date=\"2021-05-30\""), "{html}");
    assert!(html.contains("Planning<b>1</b>"));
    // today's balance, then June's end: May's and June's rent, and the budget for food
    for (day, planned, left) in [("2021-06-15", "600", "600"), ("2021-06-30", "0", "-30.00")] {
        let row = html.split(&format!("data-point=\"{day}\"")).nth(1).unwrap();
        let mut n = row
            .split("data-n=\"")
            .skip(1)
            .map(|x| x.split('"').next().unwrap());
        assert_eq!((n.next(), n.next()), (Some(planned), Some(left)), "{day}");
    }
    let goal = html.split("data-goal=\"Trip\"").nth(1).unwrap();
    assert!(goal.contains("data-now=\"600\"") && goal.contains("falls short"));

    let text = proposals(&html.replace("<tbody data-offer", "<tbody class=\"\" data-offer"))
        .remove(0)
        .0;
    let (status, done) = post(&r, "/edit/import", &json!({"entries": [text], "file": ""}));
    assert_eq!(status, 200, "{done}");
    let (_, html) = get(&r, "/planning/");
    assert!(!html.contains("data-offer=") && html.contains("data-rule="));
    assert!(html.contains(">2021-06-30</td>"), "{html}");
}

#[test]
fn a_ledger_without_plans_is_told_how() {
    let l = Ledger::new("no-plans", TEXT);
    let (status, html) = get(&l.rava(), "/planning/");
    assert_eq!(status, 200);
    assert!(html.contains("2021-06-15 custom \"recurring\"") && !html.contains("id=\"chart\""));
    assert!(html.contains(">Planning</a>"));
    let l = Ledger::new("plans-unread", &format!("{PLANS}include \"gone.bean\"\n"));
    let (_, html) = get(&l.rava(), "/planning/");
    assert!(html.contains("gone.bean") && !html.contains("data-point"));
}

fn git(l: &Ledger, args: &[&str]) {
    let done = std::process::Command::new("git")
        .arg("-C")
        .arg(&l.0)
        .args(["-c", "user.name=Ann", "-c", "user.email=ann@example.com"])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(done.status.success(), "{done:?}");
}

#[test]
fn the_history_is_shown_and_a_backup_kept() {
    let l = Ledger::new("history", TEXT);
    let r = l.rava();
    let (status, html) = get(&r, "/history/");
    assert!(
        status == 200
            && html.contains("in a git repository")
            && html.contains("data-history-problem"),
        "{html}"
    );
    git(&l, &["init", "-q"]);
    git(&l, &["add", "-A"]);
    git(&l, &["commit", "-q", "-m", "<b>first"]);
    l.write("main.bean", &TEXT.replace("2.50 EUR", "3.50 EUR"));
    let (_, html) = get(&r, "/history/");
    assert!(
        html.contains("Not committed yet") && !html.contains("<b>first"),
        "{html}"
    );
    assert_eq!(html.matches("data-change=\"changed\"").count(), 1);
    assert!(
        html.contains("<span class=\"gone\">-   Expenses:Food  2.50 EUR"),
        "{html}"
    );
    let food = html.split("data-balance=\"Expenses:Food\"").nth(1).unwrap();
    let n: Vec<&str> = (food.split("data-n=\"").skip(1).take(2))
        .map(|x| x.split('"').next().unwrap())
        .collect();
    assert_eq!(n, ["14.845", "15.845"]);
    git(&l, &["commit", "-qam", "second"]);
    // nothing open: the last commit; then the first, which has nothing before it
    let (_, html) = get(&r, "/history/");
    assert!(html.contains("<h2>second</h2>"), "{html}");
    let first = html
        .split("commit=")
        .last()
        .unwrap()
        .split('"')
        .next()
        .unwrap();
    let (status, html) = get(&r, &format!("/history/?commit={first}"));
    assert!(
        status == 200 && !html.contains("data-change=\"changed\""),
        "{html}"
    );
    assert_eq!(html.matches("data-change=\"added\"").count(), 7);
    let (_, html) = get(&r, &format!("/history/?before={first}"));
    assert_eq!(html.matches("data-change=").count(), 1);
    for wrong in ["--all", "nothing", "HEAD;x"] {
        assert_eq!(get(&r, &format!("/history/?commit={wrong}")).0, 400);
    }

    let (id, _) = entry_of(&r, "3.50 EUR");
    let (_, html) = get(&r, &format!("/history/?entry={id}"));
    let steps: Vec<&str> = (html.split("data-step=\"").skip(1))
        .map(|x| x.split('"').next().unwrap())
        .collect();
    assert_eq!(steps, ["changed", "added"]);
    assert!(!html.contains("data-history-problem"));

    let zip = r.respond("/backup.zip", "");
    assert_eq!((zip.status, zip.content_type), (200, "application/zip"));
    assert!(
        zip.body.starts_with(b"PK") && zip.disposition.unwrap().contains("main-2021-06-15.zip")
    );
}

#[test]
fn documents_are_searched_and_linked() {
    let l = Ledger::new(
        "paper-text",
        "option \"documents\" \"papers\"\n2021-01-01 open Assets:Bank\n2021-01-01 open Expenses:Food\n\
         2021-03-05 * \"Corner Cafe\" \"lunch\"\n  Expenses:Food  12.50 EUR\n  Assets:Bank\n\
         2021-03-06 * \"Other\" \"\"\n  Expenses:Food  9.00 EUR\n  Assets:Bank\n",
    );
    let folder = l.0.join("papers/Assets/Bank");
    std::fs::create_dir_all(&folder).unwrap();
    let write = |name: &str, text: &str| std::fs::write(folder.join(name), text).unwrap();
    write(
        "2021-03-20 a.txt",
        "CORNER CAFE\n2021-03-05\n<b>soup</b> 12.50\nTotal 12.50\n",
    );
    write("2021-03-21 b.txt", "Something else\nTotal 77.00\n");
    let r = l.rava().with_cache(&l.0.join("cache"));
    let (_, html) = get(&r, "/documents/");
    // opening the page reads nothing
    assert!(
        html.contains("Read text (2)") && !l.0.join("cache").exists(),
        "{html}"
    );
    let (status, done) = post(&r, "/edit/read", &json!({}));
    assert_eq!((status, &done["left"]), (200, &json!(0)));
    let (_, html) = get(&r, "/documents/");
    assert!(!html.contains("Read text"));
    assert_eq!(html.matches("data-was=").count(), 1);
    assert!(!html.contains("data-linked"));
    assert!(html.contains("2021-03-05 Corner Cafe</a>"), "{html}");
    let (_, found) = get(&r, "/documents/?text=soup+corner");
    assert_eq!(found.matches("<tr data-name=").count(), 1);
    assert!(
        found.contains("soup") && !found.contains("<b>soup"),
        "{found}"
    );
    assert!(
        get(&r, "/documents/?text=tea")
            .1
            .contains("No document has it")
    );

    let part = |name: &str| {
        let rest = html.split("class=\"link\"").nth(1).unwrap();
        let rest = rest.split(&format!("{name}=\"")).nth(1).unwrap();
        rest.split('"').next().unwrap().to_owned()
    };
    let file = folder
        .join("2021-03-20 a.txt")
        .to_string_lossy()
        .into_owned();
    let ask = |file: &str, was: &str| json!({"file": file, "id": part("data-id"), "was": was});
    let main = real(&l, "main.bean");
    assert_eq!(
        post(&r, "/edit/link", &ask(&main, &part("data-was"))).0,
        404
    );
    assert_eq!(post(&r, "/edit/link", &ask(&file, "other")).0, 409);
    let (status, done) = post(&r, "/edit/link", &ask(&file, &part("data-was")));
    assert_eq!(status, 200, "{done}");
    let text = std::fs::read_to_string(&main).unwrap();
    assert!(
        text.contains("\"lunch\"\n  document: \"2021-03-20 a.txt\"\n"),
        "{text}"
    );
    let (_, html) = get(&r, "/documents/");
    assert_eq!(html.matches("data-linked").count(), 1);
    assert!(!html.contains("data-was=") && html.contains("2021-03-05 Corner Cafe</a>"));
}

#[test]
fn a_document_of_another_account_is_linked_by_its_path() {
    let l = Ledger::new(
        "paper-elsewhere",
        "option \"documents\" \"papers\"\n2021-01-01 open Assets:Bank\n2021-01-01 open Assets:Card\n\
         2021-01-01 open Expenses:Food\n\
         2021-03-05 * \"Corner Cafe\" \"lunch\"\n  Expenses:Food  12.50 EUR\n  Assets:Bank\n",
    );
    let name = "2021-03-05 a.txt";
    for (account, text) in [
        ("Bank", "Nothing of it"),
        ("Card", "Corner Cafe 2021-03-05 Total 12.50"),
    ] {
        let folder = l.0.join("papers/Assets").join(account);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(name), text).unwrap();
    }
    let r = l.rava().with_cache(&l.0.join("cache"));
    assert_eq!(post(&r, "/edit/read", &json!({})).0, 200);
    let (_, html) = get(&r, "/documents/");
    assert_eq!(html.matches("data-was=").count(), 1, "{html}");
    let rest = html.split("class=\"link\"").nth(1).unwrap();
    let part = |n: &str| {
        let rest = rest.split(&format!("{n}=\"")).nth(1).unwrap();
        rest.split('"').next().unwrap().to_owned()
    };
    let file = l.0.join("papers/Assets/Card").join(name);
    let ask =
        json!({"file": file.to_string_lossy(), "id": part("data-id"), "was": part("data-was")});
    assert_eq!(post(&r, "/edit/link", &ask).0, 200);
    let text = std::fs::read_to_string(l.0.join("main.bean")).unwrap();
    assert!(
        text.contains("document: \"papers/Assets/Card/2021-03-05 a.txt\""),
        "{text}"
    );
    let (_, html) = get(&r, "/documents/");
    // the one it names has it, the other of that name hasn't
    assert_eq!(
        html.matches("2021-03-05 Corner Cafe</a>").count(),
        1,
        "{html}"
    );
    assert!(!html.contains("data-was="));
}

#[test]
fn a_narrow_window_has_everything_behind_two_buttons() {
    let l = Ledger::new("narrow", TEXT);
    let r = l.rava();
    let (_, html) = get(&r, "/income-statement/");
    // closed as they come, so that nothing jumps when the script starts
    assert_eq!(
        html.matches("aria-expanded=\"false\" aria-controls=")
            .count(),
        2
    );
    let at = |s: &str| html.find(s).unwrap_or_else(|| panic!("{s} in {html}"));
    assert!(at("id=\"pages\"") < at("<nav") && at("id=\"more\"") < at("name=\"account\""));
    // the interval is chosen by the chart, and sent with the filters
    assert!(at("id=\"chart\"") < at("form=\"bar\" name=\"interval\""));
    assert!(!html.contains("class=\"filters on\""));
    let (_, html) = get(&r, "/income-statement/?account=Expenses");
    assert!(html.contains("class=\"filters on\""));
}

#[test]
fn many_currencies_leave_room_for_the_names() {
    let ledger = |n: usize| {
        let mut text = "2020-01-01 open Assets:Bank\n2020-01-01 open Equity:Start\n".to_owned();
        for c in &["CNY", "HKD", "USD"][..n] {
            text += &format!(
                "option \"operating_currency\" \"{c}\"\n\
                 2020-01-02 * \"start\"\n  Assets:Bank  10 {c}\n  Equity:Start\n"
            );
        }
        text + "2020-01-03 * \"start\"\n  Assets:Bank  10 JPY\n  Equity:Start\n"
    };
    // cells of the account's row: its name, its bar, its amounts
    let cells = |n: usize| {
        let l = Ledger::new(&format!("currencies{n}"), &ledger(n));
        let html = get(&l.rava(), "/trial-balance/").1;
        // the other currencies have a column for each root there: not in half the width
        assert!(
            html.contains(if n < 3 {
                "</div>\n<div class=\"card others\">"
            } else {
                "<div class=\"stacks\">\n<div class=\"card others\">"
            }),
            "{html}"
        );
        let row = html
            .split("<tr ")
            .find(|r| r.contains("data-account=\"Assets:Bank\""));
        let row = row.unwrap().split("</tr>").next().unwrap();
        assert_eq!(row.matches("data-n=").count(), n);
        row.matches("<td").count()
    };
    assert_eq!(cells(2), 3, "two side by side");
    assert_eq!(
        cells(3),
        4,
        "three in a table of their own, over the whole width"
    );
}

const TRAVELS: &str = "option \"operating_currency\" \"CNY\"\noption \"operating_currency\" \"HKD\"\n\
option \"operating_currency\" \"MOP\"\n2020-01-01 open Assets:Bank:One\n2020-01-01 open Assets:Bank:Two\n\
2020-01-01 open Assets:Cash\n2020-01-01 open Expenses:Food\n2020-01-01 open Expenses:Fee\n2020-01-01 price HKD 0.9 CNY\n\
2020-01-05 * \"Shop\" \"\"\n  Expenses:Food  10 CNY\n  Assets:Bank:One\n\
2020-01-06 * \"Shop\" \"\"\n  Expenses:Food  20 HKD\n  Assets:Bank:Two\n\
2020-01-07 * \"Ferry\" \"\"\n  Expenses:Fee  5 MOP\n  Assets:Cash\n";

#[test]
fn multi_currency_views_keep_the_unit_with_each_balance() {
    let l = Ledger::new("unit-rows", TRAVELS);
    let r = l.rava();
    let (id, _) = entry_of(&r, "20 HKD");
    let entry = get(&r, &format!("/entry/{id}/")).1;
    assert!(entry.contains(r#"data-unit="Currency" data-change="Change""#));
    assert!(entry.contains(r#"data-context="Expenses:Food""#));
    assert!(entry.contains("10 CNY, 20 HKD"));
    for page in ["/income-statement/", "/balance-sheet/"] {
        let report = get(&r, page).1;
        assert!(report.contains(r#"data-report-currency="Currency""#));
        let stats = report.split_once(r#"class="card stats""#).unwrap().1;
        let net = stats.split_once("</div>").unwrap().0;
        for unit in ["CNY", "HKD", "MOP"] {
            assert!(net.contains(&format!(r#"data-currency="{unit}""#)));
        }
    }
}

#[test]
fn accounts_are_drawn_as_a_tree() {
    let l = Ledger::new("lines", TRAVELS);
    let html = get(&l.rava(), "/balance-sheet/").1;
    let lines = |account: &str| {
        let row = html
            .split("<tr ")
            .find(|r| r.contains(&format!("data-account=\"{account}\" data-depth")));
        let row = row.unwrap_or_else(|| panic!("{account} in {html}"));
        let s = row.split("aria-hidden=\"true\">").nth(1).unwrap();
        s.split("</span>").next().unwrap().to_owned()
    };
    let (on, off) = ("<i class=\"on\"></i>", "<i></i>");
    assert_eq!(lines("Assets:Bank"), on, "another follows");
    assert_eq!(lines("Assets:Bank:One"), format!("{on}{on}"));
    assert_eq!(lines("Assets:Bank:Two"), format!("{on}{off}"));
    assert_eq!(lines("Assets:Cash"), off, "the last");
}

#[test]
fn the_overview_ranks_currencies_together() {
    let l = Ledger::new("together", TRAVELS);
    let html = get(&l.rava(), "/overview/?time=2020-01").1;
    let of = |kind: &str| -> Vec<(String, Vec<String>)> {
        html.split(&format!("<table data-ranked=\"{kind}\" data-currency=\""))
            .skip(1)
            .map(|t| {
                let t = t.split("</table>").next().unwrap();
                let all = t.split("data-n=\"").skip(1);
                (
                    t[..3].to_owned(),
                    all.map(|n| n.split('"').next().unwrap().to_owned())
                        .collect(),
                )
            })
            .collect()
    };
    let spent = html.split("data-stat=\"expenses\"").nth(1).unwrap();
    let spent = spent.split("</div>").next().unwrap();
    let all: Vec<&str> = (spent.split("data-n=\"").skip(1))
        .map(|n| n.split('"').next().unwrap())
        .collect();
    assert_eq!(all[..3], ["28.0", "5", "20"], "{spent}");
    // the currency of the figures is said once, beside the month and the year
    let above = html.split("class=\"tabs whole\"").nth(1).unwrap();
    let above = above.split("</div>").next().unwrap();
    assert_eq!(above.matches("<small>CNY").count(), 1, "{above}");
    // 10 CNY and 20 HKD at 0.9, with the 20 HKD beside; what has no price is by itself
    for kind in ["categories", "payees"] {
        let all = of(kind);
        assert_eq!(all.len(), 2, "{all:?}");
        assert_eq!((&*all[0].0, all[0].1.join(" ")), ("CNY", "20 28.0".into()));
        assert_eq!((&*all[1].0, all[1].1.join(" ")), ("MOP", "5".into()));
    }
    assert_eq!(html.matches("class=\"card budgets ranked\"").count(), 2);
    assert!(html.contains(r#"class="parts" data-unit="Currency""#));
}

/// Undoes with the version a page loaded now has.
fn undo(r: &Rava) -> u16 {
    let version = get(r, "/version").1;
    post(r, "/edit/undo", &json!({"version": version})).0
}

const BOUGHT: &str = "2021-01-01 open Assets:Bank\n2021-01-01 open Expenses:Food\n2021-01-01 open Assets:Shares\n\n\
2021-01-05 * \"Corner Shop\" \"Lunch\" #trip ^sub-1 ; with Ann\n  document: \"a.pdf\"\n  Expenses:Food  12.50 USD @ 0.90 EUR\n  Assets:Bank\n\n\
; between\n2021-01-05 * \"Second\"\n  Expenses:Food  1+2 EUR\n  Assets:Bank\n\n\
2021-01-05 * \"Third\"\n  Assets:Shares  1 HOOL {5 EUR}\n  Assets:Bank";

#[test]
fn an_entry_is_copied_as_it_is_written() {
    let l = Ledger::new("copy", BOUGHT);
    let r = l.rava();
    let like = |text: &str, more: &str| {
        let (status, v) = get(&r, &format!("/like?id={}{more}", entry_of(&r, text).0));
        (
            status,
            serde_json::from_str::<serde_json::Value>(&v).unwrap(),
        )
    };
    let (_, v) = like("Lunch", "");
    assert_eq!(v["marks"], "#trip");
    assert_eq!(
        v["postings"][0],
        json!({"account": "Expenses:Food", "amount": "12.50 USD @ 0.90 EUR"})
    );
    assert_eq!(
        v["postings"][1],
        json!({"account": "Assets:Bank", "amount": ""})
    );
    assert!(v["refund"].is_null());
    let mut third = like("Third", "").1;
    assert_eq!(third["postings"][0]["amount"], "1 HOOL {5 EUR}");
    // not spent on anything, or not a number to turn
    assert_eq!(like("Third", "&refund=1").0, 404);
    assert_eq!(like("Second", "&refund=1").0, 404);
    third["kind"] = "transaction".into();
    third["date"] = "2021-02-01".into();
    assert_eq!(post(&r, "/edit/add", &third).0, 200);
    let now = l.read("main.bean");
    let (_, new) = now.split_once("2021-02-01 * \"Third\"").unwrap();
    assert!(new.contains("1 HOOL {5 EUR}"), "{now}");
}

#[test]
fn a_refund_and_what_it_refunds_are_linked_and_undone_together() {
    let l = Ledger::new("refund", BOUGHT);
    let r = l.rava();
    let (id, _) = entry_of(&r, "Lunch");
    let (_, v) = get(&r, &format!("/like?id={id}&refund=1"));
    let mut v: serde_json::Value = serde_json::from_str(&v).unwrap();
    assert_eq!(v["marks"], "#trip #refund ^refund-corner-shop-20210105");
    assert_eq!(v["narration"], "Lunch (refund)");
    assert_eq!(v["postings"][0]["amount"], "-12.50 USD @ 0.90 EUR");
    v["kind"] = "transaction".into();
    v["date"] = "2021-01-06".into();
    let (status, done) = post(&r, "/edit/add", &v);
    assert_eq!(status, 200, "{done}");
    let now = l.read("main.bean");
    assert!(
        now.contains("#trip ^sub-1 ^refund-corner-shop-20210105 ; with Ann\n"),
        "{now}"
    );
    assert!(now.contains("2021-01-06 * \"Corner Shop\" \"Lunch (refund)\" #trip #refund ^refund-corner-shop-20210105\n"), "{now}");
    // deleted, the other is linked to nothing
    let (id, was) = entry_of(&r, "(refund)");
    assert_eq!(
        post(&r, "/edit/delete", &json!({"id": id, "was": was})).0,
        200
    );
    assert!(!l.read("main.bean").contains("refund"));
    assert_eq!(undo(&r), 200);
    assert_eq!(l.read("main.bean"), now);
    assert_eq!(undo(&r), 400);
    // both changes of one write, taken back together
    std::fs::write(l.0.join("main.bean"), BOUGHT).unwrap();
    let (id, was) = entry_of(&r, "Lunch");
    v["refund"]["id"] = id.into();
    v["refund"]["was"] = was.into();
    assert_eq!(post(&r, "/edit/add", &v).0, 200);
    assert_eq!(l.read("main.bean"), now);
    assert_eq!(undo(&r), 200);
    assert_eq!(l.read("main.bean"), BOUGHT);
    // without its link, what is refunded is left as it is
    let (id, was) = entry_of(&r, "Lunch");
    let of = json!({"id": id, "was": was, "link": v["refund"]["link"]});
    let v = json!({"kind": "transaction", "date": "2021-01-06", "payee": "Corner Shop", "marks": "#refund",
        "postings": v["postings"], "refund": of});
    assert_eq!(post(&r, "/edit/add", &v).0, 200);
    assert!(l.read("main.bean").contains("^sub-1 ; with Ann\n"));
    // written by something else meanwhile: not undone
    std::fs::write(l.0.join("main.bean"), format!("{BOUGHT}\n; more\n")).unwrap();
    assert_eq!(undo(&r), 409);
    assert!(l.read("main.bean").ends_with("; more\n"));
}

#[test]
fn a_days_entries_change_places() {
    let l = Ledger::new("order", BOUGHT);
    let r = l.rava();
    let e = |text| {
        let (id, was) = entry_of(&r, text);
        json!({"id": id, "was": was})
    };
    let new = json!({"entries": [e("Third"), e("Lunch"), e("Second")]});
    assert_eq!(post(&r, "/edit/order", &new).0, 200);
    let now = l.read("main.bean");
    let at = |t: &str| now.find(t).unwrap();
    let order = [at("Third"), at("; between"), at("Lunch"), at("Second")];
    assert!(order.is_sorted(), "{now}");
    assert!(
        now.ends_with("Expenses:Food  1+2 EUR\n  Assets:Bank"),
        "{now}"
    );
    assert_eq!(now.len(), BOUGHT.len());
    assert_eq!(post(&r, "/edit/order", &new).0, 404);
    let twice = json!({"entries": [e("Third"), e("Third")]});
    assert_eq!(post(&r, "/edit/order", &twice).0, 404);
    assert_eq!(undo(&r), 200);
    assert_eq!(l.read("main.bean"), BOUGHT);
}

#[test]
fn pending_claim_totals_net_refunds_by_currency_and_exclude_batches() {
    let l = Ledger::new(
        "claim-totals",
        r#"2021-01-01 custom "adzuki-report" "claims" Assets:Owed
2021-01-01 open Assets:Owed
2021-01-01 open Assets:Bank
2021-05-01 * "Taxi" ""
  Assets:Owed  12.50 EUR
  Assets:Bank
2021-05-02 * "Taxi" "" #refund
  Assets:Owed  -2.30 EUR
  Assets:Bank
2021-05-03 * "Rail" ""
  Assets:Owed  20.25 USD
  Assets:Bank
2021-05-04 * "Hotel" "" ^reimburse-1
  Assets:Owed  100.00 EUR
  Assets:Bank
"#,
    );
    let (_, html) = get(&l.rava(), "/claims/");
    let totals = html
        .split("pending-totals")
        .nth(1)
        .unwrap()
        .split("</div>")
        .next()
        .unwrap();
    assert!(
        totals.contains("10.20") && totals.contains("20.25"),
        "{totals}"
    );
    assert_eq!(totals.matches("data-currency").count(), 2);
}

#[test]
fn a_claim_is_a_csv_a_spreadsheet_reads_as_text() {
    let ledger = "2021-01-01 custom \"adzuki-report\" \"claims\" Assets:Owed\n2021-01-01 open Assets:Owed\n2021-01-01 open Assets:Bank\n\
        2021-01-05 * \"=1+1\" \"Taxi, late\" ^reimburse-1\n  Assets:Owed  12.50 EUR\n  Assets:Bank\n\
        2021-01-06 * \" +Taxi\" \"Back\" #refund ^reimburse-1\n  Assets:Owed  -2.50 EUR\n  Assets:Bank\n";
    let l = Ledger::new("claim-csv", ledger);
    let (status, csv) = get(&l.rava(), "/claims/?link=reimburse-1&csv=1");
    assert_eq!(status, 200, "{csv}");
    let mut lines = csv.lines();
    assert_eq!(
        lines.next(),
        Some("\u{feff}Date,Payee,Narration,Paid with,Category,Voucher,Amount,Currency")
    );
    assert_eq!(
        lines.next(),
        Some("2021-01-05,'=1+1,\"Taxi, late\",Bank,,,12.50,EUR")
    );
    assert_eq!(
        lines.next(),
        Some("2021-01-06,' +Taxi,Back,Bank,,,-2.50,EUR")
    );
    assert_eq!(lines.next(), None);
}

#[test]
fn only_an_entry_on_the_claims_account_is_claimed() {
    let ledger = "2021-01-01 custom \"adzuki-report\" \"claims\" Assets:Owed\n2021-01-01 open Assets:Owed\n2021-01-01 open Assets:Bank\n2021-01-01 open Expenses:Food\n\
        2021-01-05 * \"Taxi\" \"owed\"\n  Assets:Owed  12.50 EUR\n  Assets:Bank\n\
        2021-01-06 * \"Cafe\" \"mine\"\n  Expenses:Food  4 EUR\n  Assets:Bank\n";
    let l = Ledger::new("claim-only-owed", ledger);
    let r = l.rava();
    let claim = |text: &str| {
        let (id, was) = entry_of(&r, text);
        let body =
            json!({"do": "claim", "link": "reimburse-1", "entries": [{"id": id, "was": was}]});
        post(&r, "/edit/claim", &body).0
    };
    assert_eq!(claim("mine"), 400);
    assert!(!l.read("main.bean").contains("#reimbursed"));
    assert_eq!(claim("owed"), 200);
    assert!(l.read("main.bean").contains("#reimbursed"));
}

#[test]
fn petty_cash_given_back_isnt_spent() {
    let ledger = "2021-01-01 custom \"adzuki-report\" \"claims\" Assets:Owed\n2021-01-01 open Assets:Owed\n2021-01-01 open Assets:Bank\n\
        2021-01-02 * \"Co\" \"\" ^float-1\n  Assets:Owed  -20 EUR\n  Assets:Bank\n\
        2021-01-05 * \"Taxi\" \"\" ^float-1\n  Assets:Owed  12.50 EUR\n  Assets:Bank\n";
    let l = Ledger::new("float-back", ledger);
    let r = l.rava();
    let body = json!({"do": "give-back", "link": "float-1", "currency": "EUR", "owed": "-7.50", "date": "2021-01-09", "payee": "Co", "account": "Assets:Bank"});
    let (status, done) = post(&r, "/edit/claim", &body);
    assert_eq!(status, 200, "{done}");
    let (_, csv) = get(&r, "/claims/?link=float-1&csv=1");
    assert_eq!(csv.lines().count(), 2, "{csv}");
    let (_, html) = get(&r, "/claims/?link=float-1");
    let foot = html.split("<tfoot>").nth(1).unwrap();
    let of = |n: usize| foot.split("data-n=\"").nth(n).unwrap().split('"').next();
    assert_eq!(
        (of(1), of(2), of(3)),
        (Some("12.50"), Some("20"), Some("-7.50"))
    );
}

#[test]
fn a_claim_has_its_documents_once() {
    let ledger = "2021-01-01 custom \"adzuki-report\" \"claims\" Assets:Owed\n2021-01-01 open Assets:Owed\n2021-01-01 open Assets:Bank\n\
        2021-01-05 * \"Taxi\" \"\" ^reimburse-1 ^doc-1\n  Assets:Owed  12.50 EUR\n  Assets:Bank\n\
        2021-01-06 * \"Rail\" \"\" ^reimburse-1 ^doc-1\n  document: \"c.pdf\"\n  Assets:Owed  2.50 EUR\n  Assets:Bank\n\
        2021-01-05 document Assets:Bank \"a.pdf\" ^doc-1\n2021-01-05 document Assets:Owed \"b.pdf\" ^reimburse-1\n\
        2021-01-05 document Assets:Bank \"c.pdf\"\n2021-01-05 document Assets:Bank \"not-this.pdf\"\n";
    let l = Ledger::new("claim-documents", ledger);
    // neither is a PDF
    l.write("a.pdf", "x");
    l.write("not-known.pdf", "x");
    let r = l.rava();
    let (_, html) = get(&r, "/claims/?link=reimburse-1");
    let list = html.split("class=\"receipts\"").nth(1).unwrap();
    let list = list.split("</ul>").next().unwrap();
    let said: Vec<&str> = (list.split("<li>").skip(1))
        .map(|x| {
            x.split_once("\">")
                .unwrap()
                .1
                .split("</li>")
                .next()
                .unwrap()
        })
        .collect();
    assert_eq!(
        said,
        [
            "a.pdf</a> <small>2021-01-05 Taxi</small>",
            "c.pdf</a> <small>2021-01-06 Rail</small>",
            "b.pdf</a>"
        ]
    );
    // only the ledger's own documents are made into pictures, and what isn't there can't be
    let href = list.split("href=\"").nth(1).unwrap().split('"').next();
    let page = |of: &str| get(&r, &format!("/document/{}&page=0", of)).0;
    let known = href.unwrap().split_once("/document/").unwrap().1;
    let other = known.replace("a.pdf", "not-known.pdf");
    assert_eq!((page(known), page(&other)), (415, 404));
}

#[test]
fn an_undo_is_of_the_change_it_was_offered_for() {
    let l = Ledger::new("undo", BOUGHT);
    let r = l.rava();
    let (id, was) = entry_of(&r, "Second");
    let (_, done) = post(&r, "/edit/delete", &json!({"id": id, "was": was}));
    // saved in the editor on another page meanwhile
    let (_, page) = get(&r, "/editor/");
    let select = page.split("class=\"file\"").nth(1).unwrap();
    let file = select.split("value=\"").nth(1).unwrap();
    let file = file.split('"').next().unwrap();
    let (status, src) = get(&r, &format!("/source?file={file}"));
    assert_eq!(status, 200, "{file}");
    let mut src: serde_json::Value = serde_json::from_str(&src).unwrap();
    src["file"] = file.into();
    src["text"] = format!("{}\n; mine\n", src["text"].as_str().unwrap()).into();
    assert_eq!(post(&r, "/edit/source", &src).0, 200);
    let now = l.read("main.bean");
    let of = json!({"version": done["version"]});
    assert_eq!(post(&r, "/edit/undo", &of).0, 409);
    assert_eq!(post(&r, "/edit/undo", &json!({})).0, 409);
    assert_eq!(l.read("main.bean"), now);
}

#[test]
fn an_advance_refunded_is_claimed_for_less() {
    let ledger = "2021-01-01 custom \"adzuki-report\" \"claims\" Assets:Owed\n2021-01-01 open Assets:Owed\n2021-01-01 open Assets:Bank\n\
        2021-01-05 * \"Taxi\" \"Late\" #reimbursed ^reimburse-1\n  Assets:Owed  12.50 EUR\n  Assets:Bank\n";
    let l = Ledger::new("advance", ledger);
    let r = l.rava();
    let (id, _) = entry_of(&r, "Late");
    let draft = |more: &str| -> serde_json::Value {
        serde_json::from_str(&get(&r, &format!("/like?id={id}{more}")).1).unwrap()
    };
    assert_eq!(draft("")["marks"], "", "a copy is on no claim");
    let mut v = draft("&refund=1");
    v["kind"] = "transaction".into();
    v["date"] = "2021-01-06".into();
    v["postings"][0]["amount"] = "-2.50 EUR".into();
    let (status, done) = post(&r, "/edit/add", &v);
    assert_eq!(status, 200, "{done}");
    let (_, csv) = get(&r, "/claims/?link=reimburse-1&csv=1");
    assert!(
        csv.ends_with("2021-01-06,Taxi,Late (refund),Bank,,,-2.50,EUR\r\n"),
        "{csv}"
    );
    let (_, html) = get(&r, "/claims/?link=reimburse-1");
    let foot = html.split("<tfoot>").nth(1).unwrap();
    assert!(foot.contains("10.00"), "{foot}");
}

#[test]
fn what_is_worth_a_look_has_ledger_xs_names_and_is_put_away() {
    let l = Ledger::new(
        "looks",
        r#"option "operating_currency" "CNY"
2021-01-01 open Assets:Bank
2021-01-01 open Expenses:Food
2021-06-10 * "Shop" "two"
  Expenses:Food  12.5 CNY
  Assets:Bank
2021-06-10 * "Shop" "two"
  Assets:Bank  -12.50 CNY
  Expenses:Food  12.500 CNY
2021-06-11 * "Shop" "large"
  Expenses:Food  3000 CNY
  Assets:Bank
"#,
    );
    let settings = l.0.join("ledger-x.json");
    let twice = "dup|2021-06-10|Shop|two|Assets:Bank -12.50 CNY;Expenses:Food 12.50 CNY";
    let large = "large|2021-06-11|Shop|large|Assets:Bank -3000.00 CNY;Expenses:Food 3000.00 CNY";
    let of = |html: &str, id: &str| html.contains(&format!("data-notice=\"{id}\""));
    let (_, html) = get(&l.rava(), "/overview/");
    // what is large is Ledger X's to say
    assert!(of(&html, twice) && !of(&html, large));
    std::fs::write(&settings, "{}").unwrap();
    let (_, html) = get(&l.rava(), "/overview/");
    assert!(of(&html, twice) && of(&html, large));
    assert!(!html.contains("Looked at"));
    std::fs::write(
        &settings,
        format!("{{\"alerts_confirmed\": [\"{twice}\"]}}"),
    )
    .unwrap();
    assert!(get(&l.rava(), "/overview/").1.contains("Looked at 1"));
    // another year isn't about today
    assert!(!of(&get(&l.rava(), "/overview/?time=2020").1, large));
}

#[test]
fn a_document_taken_away_comes_back_as_it_was() {
    let l = Ledger::new(
        "bin",
        "option \"documents\" \"papers\"\n2021-01-01 open Assets:Bank\n2021-01-01 open Expenses:Food\n\
         2021-03-05 * \"Cafe\" \"\"\n  document: \"2021-03-05 a.txt\"\n  note: \"x\"\n  Expenses:Food  2 EUR\n    document: \"papers/Assets/Bank/2021-03-05 a.txt\"\n  Assets:Bank\n\n\
         2021-03-06 document Assets:Bank \"papers/Assets/Bank/2021-03-05 a.txt\"\n\n\
         2021-03-07 * \"Other\" \"\"\n  document: \"2021-03-07 b.txt\"\n  Expenses:Food  3 EUR\n  Assets:Bank\n",
    );
    let folder = l.0.join("papers/Assets/Bank");
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("2021-03-05 a.txt");
    std::fs::write(&file, "one").unwrap();
    std::fs::write(folder.join("2021-03-07 b.txt"), "two").unwrap();
    let main = l.0.join("main.bean");
    let read = || std::fs::read_to_string(&main).unwrap();
    let was = read();
    let r = l.rava().with_data(&l.0.join("data"));
    let named = json!({"file": file.to_str().unwrap()});
    let kept = || get(&r, "/documents/").1.matches("days left").count();
    let id = || {
        let (_, html) = get(&r, "/documents/");
        let rest = html.split("class=\"gone\"").nth(1).unwrap().to_owned();
        let id = rest.split("data-id=\"").nth(1).unwrap();
        id.split('"').next().unwrap().to_owned()
    };

    // out of the entry only: the file stays, and so does an entry of its own
    assert_eq!(post(&r, "/edit/unlink", &named).0, 200);
    assert!(file.exists() && read().contains("document Assets:Bank"));
    assert!(!read().contains("document: \"2021-03-05 a.txt\"") && read().contains("note: \"x\""));
    assert_eq!(post(&r, "/edit/unlink", &named).0, 404);
    std::fs::write(&main, &was).unwrap();

    // away, and back to the letter
    assert_eq!(post(&r, "/edit/discard", &named).0, 200);
    assert!(!file.exists() && !read().contains("a.txt") && read().contains("b.txt"));
    assert_eq!(kept(), 1);
    assert_eq!(post(&r, "/edit/restore", &json!({"id": "../x"})).0, 404);
    let (status, said) = post(&r, "/edit/restore", &json!({"id": id()}));
    assert_eq!((status, &said["said"]), (200, &json!(null)));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "one");
    assert_eq!((read(), kept()), (was.clone(), 0));

    // the entry changed meanwhile, or another file is there
    assert_eq!(post(&r, "/edit/discard", &named).0, 200);
    std::fs::write(&main, read().replace("\"Cafe\"", "\"Bar\"")).unwrap();
    std::fs::write(&file, "new").unwrap();
    assert_eq!(post(&r, "/edit/restore", &json!({"id": id()})).0, 400);
    assert_eq!(
        (std::fs::read_to_string(&file).unwrap(), kept()),
        ("new".to_owned(), 1)
    );
    std::fs::remove_file(&file).unwrap();
    let (status, said) = post(&r, "/edit/restore", &json!({"id": id()}));
    assert!(status == 200 && said["said"].is_string(), "{said}");
    assert!(
        file.exists()
            && read().contains("\"Bar\"")
            && !read().contains("document: \"2021-03-05 a.txt\"")
    );
    // only the ledger's own documents
    assert_eq!(
        post(
            &r,
            "/edit/discard",
            &json!({"file": main.to_str().unwrap()})
        )
        .0,
        404
    );
}

#[test]
fn a_budget_counts_what_was_spent_in_other_currencies() {
    let l = Ledger::new(
        "budget-currencies",
        &format!(
            "{TEXT}2020-01-01 custom \"budget\" Expenses:Food \"monthly\" 300 EUR\n\
             2021-02-01 price JPY 0.01 EUR\n\
             2021-02-05 * \"sushi\"\n  Expenses:Food  5000 JPY\n  Assets:Bank  -5000 JPY\n\
             2021-02-06 * \"tacos\"\n  Expenses:Food  7 CHF\n  Assets:Bank  -7 CHF\n"
        ),
    );
    let page = get(&l.rava(), "/income-statement/?time=2021-02").1;
    let row = page
        .split("data-budgeted=\"Expenses:Food\"")
        .nth(1)
        .unwrap();
    let row = row.split("</tr>").next().unwrap();
    // 14.845 EUR as typed, and 5000 JPY at 0.01: 64.845
    assert!(row.contains("data-spent=\"64.845\""), "{row}");
    // no price for francs: said, not counted
    let apart = row.split("class=\"uncounted\"").nth(1).unwrap();
    assert!(apart.contains("CHF") && apart.contains('7'), "{row}");
}

#[test]
fn a_figure_says_what_it_holds_in_other_currencies() {
    let l = Ledger::new(
        "besides",
        &format!("{TEXT}2021-02-03 * \"dollars\"\n  Assets:Bank  300 USD\n  Income:Pay\n"),
    );
    let r = l.rava();
    for path in [
        "/balance-sheet/?time=2021-02",
        "/income-statement/?time=2021-02",
        "/overview/?time=2021-02",
    ] {
        let page = get(&r, path).1;
        let besides = page
            .split("class=\"besides\"")
            .nth(1)
            .unwrap_or_else(|| panic!("{path}"));
        let besides = besides.split("</small>").next().unwrap();
        assert!(
            besides.contains("USD") && besides.contains("300"),
            "{path}: {besides}"
        );
    }
    // a ledger in one currency says nothing more
    assert!(
        !get(&Ledger::new("one-currency", TEXT).rava(), "/balance-sheet/")
            .1
            .contains("class=\"besides\"")
    );
}

#[test]
fn reports_show_the_basis_and_warn_about_ledger_errors() {
    let good = Ledger::new("basis", TEXT);
    let r = good.rava();
    let report = get(&r, "/income-statement/?time=2021-02").1;
    assert!(report.contains("2021-02-01 – 2021-02-28") && report.contains(" · EUR"));
    assert!(!report.contains("Ledger errors may affect totals"));
    let journal = get(&r, "/journal/").1;
    for label in ["Income", "Expense"] {
        assert!(journal.contains(&format!("data-category=\"{label}\"")));
    }
    assert!(journal.contains("class=\"edit-entry\""));
    // money back to an expense is a refund, not an expense
    let back = Ledger::new(
        "refund-label",
        &format!("{TEXT}2021-03-02 * \"back\"\n  Assets:Bank  5 EUR\n  Expenses:Food  -5 EUR\n"),
    );
    let journal = get(&back.rava(), "/journal/?search=back").1;
    assert!(journal.contains("data-category=\"Refund\""), "{journal}");
    assert!(!journal.contains("data-category=\"Expense\""));
    let broken = Ledger::new(
        "broken-overview",
        &format!("{TEXT}2021-03-02 * \"bad\"\n  Assets:Bank  5 EUR\n  Expenses:Food  5 EUR\n"),
    );
    let r = broken.rava();
    for path in ["/overview/", "/balance-sheet/", "/trial-balance/"] {
        assert!(get(&r, path).1.contains("Ledger errors may affect totals"));
    }
    assert!(
        !get(&r, "/errors/")
            .1
            .contains("Ledger errors may affect totals")
    );
}

#[test]
fn the_shell_loads_its_controls_and_fonts_locally() {
    let ledger = Ledger::new("assets", TEXT);
    let r = ledger.rava();
    let page = r.respond("/overview/", "");
    assert!(page.headers().iter().any(|(key, value)| {
        *key == "Content-Security-Policy" && value.contains("font-src 'self';")
    }));
    assert!(page.headers().contains(&("Cache-Control", "no-store")));
    let html = String::from_utf8(page.body).unwrap();
    assert!(html.contains(r#"data-today="2021-06-15""#));
    // The startup hook must run before the parser can paint the unenhanced body.
    let head = html.split_once("</head>").unwrap().0;
    assert!(head.contains(r#"<script src="/static/controls.js"></script>"#));
    for file in ["rava.js", "edit.js"] {
        assert!(head.contains(&format!(r#"<script src="/static/{file}" defer></script>"#)));
    }
    let css = get(&r, "/static/design.css").1;
    for (file, kind) in [
        ("controls.js", "text/javascript"),
        ("design.css", "text/css"),
        ("inter.woff2", "font/woff2"),
        ("han.ttf", "font/ttf"),
    ] {
        let path = format!("/static/{file}");
        let source = if kind.starts_with("font/") {
            &css
        } else {
            &html
        };
        assert!(source.contains(&path));
        let response = r.respond(&path, "");
        assert_eq!(response.status, 200);
        assert!(response.content_type.starts_with(kind));
        if kind.starts_with("font/") {
            assert!(css.contains(&format!("{path}?v=")));
            assert!(
                response
                    .headers()
                    .iter()
                    .any(|(key, value)| { *key == "Cache-Control" && value.contains("immutable") })
            );
        }
        assert!(!response.body.is_empty());
    }
}

#[test]
fn a_query_that_cant_be_read_says_where_under_the_query() {
    let l = Ledger::new("query-place", TEXT);
    let r = l.rava();
    let (status, html) = get(&r, "/query/?query_string=SELECT+account%0AWHERE+%3D%3D");
    assert_eq!(status, 400);
    let wrong = html.split(r#"<p class="wrong""#).nth(1).expect(&html);
    assert!(
        wrong.contains(r#"<span class="at">line 2, column"#),
        "{wrong}"
    );
    // what to do and where come before the engine's own words, and the example can still be had
    assert!(
        html.find(r#"class="wrong""#) < html.find(r#"class="tabs saved""#).or(Some(usize::MAX))
    );
    assert!(html.contains(r#"class="example""#), "{html}");
}

#[test]
fn the_journals_order_link_says_what_it_turns_to_and_a_filter_can_be_taken_off() {
    let l = Ledger::new("journal-bar", TEXT);
    let r = l.rava();
    let (_, html) = get(&r, "/journal/");
    // the link shows the order in force and names the other as what it does
    assert!(html.contains(r#"title="Switch to Oldest first""#), "{html}");
    let (_, html) = get(&r, "/journal/?order=asc");
    assert!(html.contains(r#"title="Switch to Newest first""#), "{html}");
    // a filter in force is a chip with its own way off
    let (_, html) = get(&r, "/journal/?filter=food");
    let chip = html.split(r#"class="clear-filters""#).nth(1).expect(&html);
    assert!(
        chip.contains(r#"class="x""#) && chip.contains("food"),
        "{chip}"
    );
}

#[test]
fn an_entrys_page_groups_its_balances_and_asks_before_deleting() {
    let l = Ledger::new(
        "entry-page",
        "2020-01-01 open Assets:Bank\n2020-01-01 open Equity:Start\n2020-01-01 open Expenses:Food\n\
         2020-01-02 * \"start\"\n  Assets:Bank  6763.51 CNY\n  Equity:Start\n\
         2020-01-03 * \"Shop\" \"\"\n  Expenses:Food  12.00 CNY\n  Assets:Bank\n\
         2020-01-03 * \"Cafe\" \"\"\n  Expenses:Food  3.00 CNY\n  Assets:Bank\n",
    );
    let r = l.rava();
    let (id, _) = entry_of(&r, "12.00 CNY");
    let page = get(&r, &format!("/entry/{id}/")).1;
    // as every other figure: with its thousands
    assert!(page.contains("6,763.51 CNY"), "{page}");
    // the page's own question, Keep first, and no browser box
    assert!(
        page.contains(r#"<button type="button" class="delete danger">"#),
        "{page}"
    );
    let sure = page
        .split(r#"class="put sure-delete""#)
        .nth(1)
        .expect(&page);
    assert!(
        sure.find(r#"value="keep""#) < sure.find(r#"value="delete""#),
        "{sure}"
    );
    // its form is its own: inside the entry's, Keep would save the entry
    let source = page.split("entry-source").nth(1).expect(&page);
    assert!(
        source.find("</form>") < source.find("sure-delete"),
        "{source}"
    );
    // a day's order goes both ways, and its Save says what it saves
    let day = page
        .split(r#"class="card beside day-order""#)
        .nth(1)
        .expect(&page);
    assert!(
        day.contains(r#"class="up""#) && day.contains(r#"class="down""#),
        "{day}"
    );
    assert!(day.contains("Save order"), "{day}");
}

#[test]
fn every_page_lets_the_keyboard_skip_to_its_content() {
    let l = Ledger::new("skip", TRAVELS);
    let r = l.rava();
    for path in ["/income-statement/", "/journal/", "/balance-sheet/"] {
        let page = get(&r, path).1;
        let skip = page.find(r##"<a class="skip-link" href="#main">Skip to content</a>"##);
        let header = page.find("<header>");
        assert!(
            skip.is_some() && skip < header,
            "{path}: the first stop is before the pages"
        );
        assert!(page.contains(r#"<main id="main" tabindex="-1">"#), "{path}");
    }
}

#[test]
fn an_entry_is_under_no_subscription_until_one_is_picked() {
    let l = Ledger::new(
        "join-none",
        "2020-01-01 open Assets:Card\n2020-01-01 open Expenses:Software\n\
         2021-01-15 custom \"subscription\" \"Cloud\" \"monthly\" 21.00 USD\n  account: \"Expenses:Software\"\n  funding: \"Assets:Card\"\n\
         2021-02-15 * \"Other shop\" \"\"\n  Expenses:Software  19.00 USD\n  Assets:Card\n",
    );
    let r = l.rava();
    let (id, _) = entry_of(&r, "19.00 USD");
    let page = get(&r, &format!("/entry/{id}/")).1;
    let join = page.split("class=\"card below join\"").nth(1).expect(&page);
    let join = join.split("</form>").next().unwrap();
    // the first choice is none, and Save waits for one
    assert!(join.contains(r#"<option value="" selected disabled>Pick a subscription</option><option>Cloud</option>"#), "{join}");
    assert!(join.contains("<button disabled>"), "{join}");
}

#[test]
fn the_payees_offered_are_the_last_used_and_not_who_opens_the_books() {
    let l = Ledger::new(
        "add-payees",
        "2020-01-01 open Assets:Bank\n2020-01-01 open Equity:Opening\n2020-01-01 open Expenses:Food\n\
         2020-01-02 * \"Opening\" \"\"\n  Assets:Bank  100 CNY\n  Equity:Opening\n\
         2020-01-03 * \"Often\" \"\"\n  Expenses:Food  1 CNY\n  Assets:Bank\n\
         2020-01-04 * \"Often\" \"\"\n  Expenses:Food  1 CNY\n  Assets:Bank\n\
         2020-02-01 * \"Lately\" \"\"\n  Expenses:Food  1 CNY\n  Assets:Bank\n",
    );
    let r = l.rava();
    let page = get(&r, "/add/").1;
    let list = page.split(r#"<datalist id="payees">"#).nth(1).expect(&page);
    let list = list.split("</datalist>").next().unwrap();
    assert!(!list.contains("Opening"), "{list}");
    assert!(list.find("Lately") < list.find("Often"), "{list}");
}
