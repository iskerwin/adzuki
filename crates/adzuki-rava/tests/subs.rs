//! Subscriptions on the forms: a new expense gets the link of the one it can be, and the page shows what it writes.
//! `oracle/subs_diff.py` checks the lines themselves.

use adzuki_core::Date;
use adzuki_diag::Lang;
use adzuki_rava::Rava;
use serde_json::{Value, json};

const MAIN: &str = "option \"operating_currency\" \"USD\"
2020-01-01 open Assets:Bank
2020-01-01 open Expenses:Sub
2026-01-10 custom \"subscription\" \"Cloud\" \"5 weeks\"  10.00 USD ; mine
  account: \"Expenses:Sub\"
  funding: \"Assets:Bank\"
  payee: \"Shop\"
  link: \"sub-cloud\"
2026-01-10 custom \"subscription\" \"Tunes\" \"monthly\"  30.00 USD
  account: \"Expenses:Sub\"
  funding: \"Assets:Bank\"
  payee: \"Shop\"
  link: \"sub-tunes\"
";

struct Dir(std::path::PathBuf);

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

fn site(name: &str) -> (Dir, Rava) {
    let dir = std::env::temp_dir().join(format!("adzuki-subs-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("main.bean"), MAIN).unwrap();
    let at = dir.join("main.bean").to_str().unwrap().to_owned();
    let today = Date::new(2026, 6, 1).unwrap();
    (Dir(dir), Rava::new(&[at], Some(Lang::En), move || today))
}

fn post(r: &Rava, path: &str, v: &Value) -> (u16, Value) {
    let said = r.post(path, r.token(), v.to_string().as_bytes(), "");
    (said.status, serde_json::from_slice(&said.body).unwrap())
}

fn seen(r: &Rava, name: &str) -> String {
    let page = String::from_utf8(r.respond("/planning/", "").body).unwrap();
    let at = page
        .split(&format!("data-name=\"{name}\" data-seen=\""))
        .nth(1)
        .unwrap();
    at.split('"').next().unwrap().to_owned()
}

#[test]
fn renewals_use_active_rules_and_their_actual_intervals() {
    let (_d, r) = site("renewals");
    let calendar = || {
        let page = String::from_utf8(r.respond("/planning/", "").body).unwrap();
        page.split("<template id=\"renewals\">")
            .nth(1)
            .unwrap()
            .split("</template>")
            .next()
            .unwrap()
            .to_owned()
    };
    let first = calendar();
    // 10 every five weeks and 30 every month.
    assert!(first.contains(">464.00 "), "{first}");
    assert!(first.contains("2026-06-10 2026-07-10"), "{first}");
    let skip =
        json!({"do": "skip", "next": "2026-06-10", "name": "Tunes", "seen": seen(&r, "Tunes")});
    assert_eq!(post(&r, "/edit/subscription", &skip).0, 200);
    let after = calendar();
    assert!(!after.contains("2026-06-10") && after.contains("2026-07-10"));
    let pause =
        json!({"do": "pause", "name": "Tunes", "date": "2026-06-01", "seen": seen(&r, "Tunes")});
    assert_eq!(post(&r, "/edit/subscription", &pause).0, 200);
    let paused = calendar();
    assert!(
        !paused.contains("Tunes") && paused.contains(">104.00 "),
        "{paused}"
    );
}

#[test]
fn an_expense_gets_the_link_of_the_one_it_can_be() {
    let (d, r) = site("link");
    let spent = |sum: &str, payee: &str| {
        json!({"kind": "expense", "date": "2026-05-20", "sum": sum, "currency": "USD",
            "category": "Expenses:Sub", "from": "Assets:Bank", "payee": payee, "force": true})
    };
    for (sum, payee, link) in [
        ("11", "Shop", Some("sub-cloud")),
        ("28", "Shop", Some("sub-tunes")),
        ("18", "Shop", None),
        ("10", "Other", None),
    ] {
        let was = d.text();
        assert_eq!(post(&r, "/edit/add", &spent(sum, payee)).0, 200);
        let now = d.text();
        let new = now.replace(&was, "");
        assert_eq!(link.is_some(), new.contains('^'), "{new}");
        assert!(link.is_none_or(|l| new.contains(&format!("^{l}"))), "{new}");
    }
}

#[test]
fn an_unusual_interval_is_there_to_choose_and_only_what_differs_is_written() {
    let (d, r) = site("change");
    let page = String::from_utf8(r.respond("/planning/", "").body).unwrap();
    assert!(
        page.contains("<option value=\"5 weeks\" selected>"),
        "{page}"
    );
    let mut v =
        json!({"do": "change", "name": "Cloud", "seen": seen(&r, "Cloud"), "date": "2026-06-01"});
    assert_eq!(post(&r, "/edit/subscription", &v).0, 400, "nothing differs");
    v["next"] = json!("2026-05-01");
    assert_eq!(post(&r, "/edit/subscription", &v).0, 400, "too early");
    v["next"] = json!("2026-07-01");
    assert_eq!(post(&r, "/edit/subscription", &v).0, 200);
    let now = d.text();
    let line = now.split("2026-06-01 custom").nth(1).unwrap();
    assert!(line.contains("\"5 weeks\""), "{line}");
    assert_eq!(
        line.lines().filter(|l| l.contains(": ")).count(),
        1,
        "{line}"
    );
    // the same day again, in its place, the first plan's comment where it was
    let again = json!({"do": "change", "name": "Cloud", "seen": seen(&r, "Cloud"), "date": "2026-06-01", "amount": "12"});
    assert_eq!(post(&r, "/edit/subscription", &again).0, 200);
    let now = d.text();
    assert_eq!(now.matches("\"Cloud\"").count(), 2, "{now}");
    assert!(
        now.contains("12 USD\n  next: 2026-07-01") && now.contains("10.00 USD ; mine"),
        "{now}"
    );
    assert_eq!(
        post(&r, "/edit/subscription", &again).0,
        409,
        "changed since"
    );
}

#[test]
fn what_is_ignored_is_not_found_again() {
    let (d, r) = site("ignored");
    let mut text = d.text();
    for m in 2..=5 {
        text.push_str(&format!(
            "2026-0{m}-15 * \"Paper\" \"news\"\n  Expenses:Sub  7 USD\n  Assets:Bank\n"
        ));
    }
    std::fs::write(d.0.join("main.bean"), &text).unwrap();
    let page = || String::from_utf8(r.respond("/planning/", "").body).unwrap();
    assert!(
        page().contains("data-value=\"Paper|Expenses:Sub\""),
        "{}",
        page()
    );
    let v = json!({"changes": [{"do": "not-a-subscription", "value": "Paper|Expenses:Sub", "on": true}]});
    assert_eq!(post(&r, "/edit/settings", &v).0, 200);
    assert!(!page().contains("Paper|Expenses:Sub"));
    let kept = std::fs::read_to_string(d.0.join("ledger-x.json")).unwrap();
    assert!(kept.contains("subs_ignored"), "{kept}");
}

#[test]
fn a_budget_counts_from_where_it_is_put_or_is_refused() {
    let (d, r) = site("budget");
    let new = |date: &str, amount: &str| json!({"do": "new", "account": "Expenses:Sub", "currency": "USD", "every": "monthly", "amount": amount, "date": date});
    assert_eq!(post(&r, "/edit/budget", &new("2026-05-20", "50")).0, 200);
    let page = || String::from_utf8(r.respond("/planning/", "").body).unwrap();
    let mark = |p: &str| {
        let at = p
            .split("limits\"")
            .nth(1)
            .unwrap()
            .split("data-seen=\"")
            .nth(1);
        at.unwrap().split('"').next().unwrap().to_owned()
    };
    let mut stop = json!({"stop": true, "seen": mark(&page()), "account": "Expenses:Sub", "currency": "USD", "every": "monthly", "date": "2026-05-01"});
    let (status, said) = post(&r, "/edit/budget", &stop);
    assert!(
        status == 400 && said.to_string().contains("2026-05-20"),
        "{said}"
    );
    stop["date"] = json!("2026-06-01");
    assert_eq!(post(&r, "/edit/budget", &stop).0, 200);
    assert!(!page().contains("data-account=\"Expenses:Sub\""));
    // taken up again the same day, in the stopped one's place
    assert_eq!(post(&r, "/edit/budget", &new("2026-06-01", "70")).0, 200);
    assert_eq!(d.text().matches("\"budget\"").count(), 2);
    assert_eq!(post(&r, "/edit/budget", &new("2026-06-01", "80")).0, 400);
}
