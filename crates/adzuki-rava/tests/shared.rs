//! `ledger-x.json`: where entries go by it, what is written of it, and what is left alone.

use std::path::{Path, PathBuf};

use adzuki_core::Date;
use adzuki_diag::Lang;
use adzuki_rava::Rava;
use serde_json::{Value, json};

const MAIN: &str = "option \"operating_currency\" \"CNY\"\ninclude \"journals/2026.bean\"\n\
2020-01-01 open Assets:Bank CNY\n  allow_negative: TRUE\n2020-01-01 open Assets:Receivable:Reimbursement CNY\n2020-01-01 open Expenses:Food:Lunch\n\
2020-01-01 open Expenses:Home\n";
const YEAR: &str =
    "2026-05-01 * \"Noodles\" \"beef\"\n  Expenses:Food:Lunch  30.00 CNY\n  Assets:Bank\n";

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Dir {
    fn read(&self, f: &str) -> Option<String> {
        std::fs::read_to_string(self.0.join(f)).ok()
    }
}

/// A ledger whose main file is `main` in its folder, with `settings` beside the folder's top.
fn site(name: &str, main: &str, settings: Option<&str>) -> (Dir, Rava) {
    let dir = std::env::temp_dir().join(format!("adzuki-shared-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let at = dir.join(main);
    let folder = at.parent().unwrap();
    std::fs::create_dir_all(folder.join("journals")).unwrap();
    std::fs::write(&at, MAIN).unwrap();
    std::fs::write(folder.join("journals/2026.bean"), YEAR).unwrap();
    if let Some(s) = settings {
        std::fs::write(dir.join("ledger-x.json"), s).unwrap();
    }
    let today = Date::new(2027, 1, 2).unwrap();
    let at = at.to_str().unwrap().to_owned();
    (Dir(dir), Rava::new(&[at], Some(Lang::En), move || today))
}

fn post(r: &Rava, path: &str, v: &Value) -> (u16, Value) {
    let said = r.post(path, r.token(), v.to_string().as_bytes(), "");
    (said.status, serde_json::from_slice(&said.body).unwrap())
}

fn lunch() -> Value {
    json!({"kind": "expense", "date": "2027-01-02", "sum": "30", "currency": "CNY", "category": "Expenses:Food:Lunch",
        "from": "Assets:Bank", "payee": "Noodles", "narration": "beef"})
}

#[test]
fn a_new_year_has_its_file_and_undo_takes_it_away() {
    let (d, r) = site("year", "main.bean", Some("{\n}\n"));
    let (status, said) = post(&r, "/edit/add", &lunch());
    assert_eq!(status, 200, "{said}");
    assert!(d.read("journals/2027.bean").unwrap().contains("Noodles"));
    let main = d.read("main.bean").unwrap();
    assert_eq!(main.matches("include \"journals/2027.bean\"").count(), 1);
    assert_eq!(d.read("journals/2026.bean").unwrap(), YEAR);
    // the next one goes there too, without another include
    assert_eq!(post(&r, "/edit/add", &lunch()).0, 200);
    assert_eq!(d.read("main.bean").unwrap(), main);
    let (d, r) = site("undo", "main.bean", Some("{\n}\n"));
    assert_eq!(post(&r, "/edit/add", &lunch()).0, 200);
    let version = String::from_utf8(r.respond("/version", "").body).unwrap();
    let (status, said) = post(&r, "/edit/undo", &json!({"version": version.trim()}));
    assert_eq!(status, 200, "{said}");
    assert_eq!(d.read("journals/2027.bean"), None);
    assert_eq!(d.read("main.bean").unwrap(), MAIN);
}

#[test]
fn without_the_file_nothing_changes() {
    let (d, r) = site("none", "main.bean", None);
    assert_eq!(post(&r, "/edit/add", &lunch()).0, 200);
    assert_eq!(d.read("main.bean").unwrap(), MAIN);
    assert!(d.read("journals/2026.bean").unwrap().contains("2027-01-02"));
    assert_eq!(d.read("ledger-x.json"), None);
}

#[test]
fn a_file_set_is_used_from_the_settings_folder() {
    let set =
        r#"{"main": "book/main.bean", "files": {"transactions": "book/m/{year}-{month}.bean"}}"#;
    let (d, r) = site("folder", "book/main.bean", Some(set));
    let (status, said) = post(&r, "/edit/add", &lunch());
    assert_eq!(status, 200, "{said}");
    assert!(d.read("book/m/2027-01.bean").is_some());
    assert!(
        d.read("book/main.bean")
            .unwrap()
            .contains("include \"m/2027-01.bean\"")
    );
}

#[test]
fn a_file_that_is_something_else_is_refused() {
    let set = r#"{"files": {"transactions": "notes.txt"}}"#;
    let (d, r) = site("else", "main.bean", Some(set));
    std::fs::write(d.0.join("notes.txt"), "mine").unwrap();
    assert_ne!(post(&r, "/edit/add", &lunch()).0, 200);
    assert_eq!(d.read("notes.txt").unwrap(), "mine");
    let out = r#"{"files": {"transactions": "../out.bean"}}"#;
    std::fs::write(d.0.join("ledger-x.json"), out).unwrap();
    assert_ne!(post(&r, "/edit/add", &lunch()).0, 200);
    assert!(!Path::new(&d.0).parent().unwrap().join("out.bean").exists());
}

fn settle(r: &Rava, changes: Value) -> (u16, Value) {
    post(r, "/edit/settings", &json!({"changes": changes}))
}

#[test]
fn only_what_is_changed_is_written() {
    let before = "{\n  \"categories\" : {\n    \"icons\" : {\n      \"Expenses:Food\" : \"some.new.symbol\"\n    }\n  },\n  \"later\" : 1\n}\n";
    let (d, r) = site("write", "main.bean", Some(before));
    let title = json!([{"do": "title", "group": "Expenses:Home", "value": "Nest"}]);
    let (status, said) = settle(&r, title);
    assert_eq!(status, 200, "{said}");
    let names: Vec<_> = said["offers"]["expense"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| g["name"].clone())
        .collect();
    assert!(names.contains(&json!("Nest")));
    // the picture unknown here is still there
    let now = d.read("ledger-x.json").unwrap();
    let added = "    },\n    \"titles\" : {\n      \"Expenses:Home\" : \"Nest\"\n    }\n  },\n";
    assert_eq!(now, before.replacen("    }\n  },\n", added, 1));
    let back = json!([{"do": "title", "group": "Expenses:Home", "value": ""}]);
    assert_eq!(settle(&r, back).0, 200);
    assert_eq!(d.read("ledger-x.json").unwrap(), before);
}

#[test]
fn categories_are_in_the_order_they_were_put() {
    let (d, r) = site("order", "main.bean", None);
    let ids = |v: &Value| -> Vec<String> {
        let all = v["offers"]["expense"].as_array().unwrap();
        all.iter()
            .map(|g| g["id"].as_str().unwrap().to_owned())
            .collect()
    };
    let order = json!([{"do": "order", "group": "Expenses", "order": ["Expenses:Home"]},
        {"do": "show", "group": "Expenses:Food", "on": false}]);
    let (status, said) = settle(&r, order);
    assert_eq!(status, 200, "{said}");
    assert_eq!(ids(&said), ["Expenses:Home", "Expenses:Food"]);
    assert_eq!(said["offers"]["expense"][1]["hidden"], true);
    let set: Value = serde_json::from_str(&d.read("ledger-x.json").unwrap()).unwrap();
    let is = json!({"categories": {"hidden": ["Expenses:Food"], "order": {"Expenses:": ["Expenses:Home"]}}});
    assert_eq!(set, is);
    let (_, said) = settle(
        &r,
        json!([{"do": "order", "group": "Expenses", "order": []}]),
    );
    assert_eq!(ids(&said), ["Expenses:Food", "Expenses:Home"]);
}

#[test]
fn a_pinned_entry_is_offered_and_a_hidden_one_is_not() {
    let (d, r) = site("pin", "main.bean", None);
    std::fs::write(
        d.0.join("journals/2026.bean"),
        YEAR.replace("2026-05-01", "2026-12-01"),
    )
    .unwrap();
    let id = "Noodles|beef|Expenses:Food:Lunch|CNY";
    let (_, said) = settle(&r, json!([]));
    assert_eq!(said["offers"]["often"], json!([]));
    let (_, said) = settle(&r, json!([{"do": "pin", "value": id, "on": true}]));
    assert_eq!(said["offers"]["often"][0]["id"], id);
    let (_, said) = settle(&r, json!([{"do": "hide", "value": id}]));
    assert_eq!(said["offers"]["often"], json!([]));
    assert_eq!(said["offers"]["unseen"], 1);
    let set: Value = serde_json::from_str(&d.read("ledger-x.json").unwrap()).unwrap();
    assert_eq!(set, json!({"templates_hidden": [id]}));
}

#[test]
fn what_does_not_fit_or_cannot_be_read_is_not_written() {
    let (d, r) = site("refuse", "main.bean", None);
    for c in [
        json!({"do": "icon", "group": "Expenses:Food", "value": "no.such"}),
        json!({"do": "title", "group": "Assets:Bank", "value": "x"}),
        json!({"do": "file", "group": "price", "value": "../x.bean"}),
        json!({"do": "funding", "value": "Assets:Nowhere"}),
        json!({"do": "currency", "value": "cny"}),
        json!({"do": "alerts"}),
    ] {
        // one that fits beside it isn't written either
        let both = json!([{"do": "currency", "value": "CNY"}, c]);
        assert_eq!(settle(&r, both).0, 400, "{c}");
    }
    assert_eq!(d.read("ledger-x.json"), None);
    std::fs::write(d.0.join("ledger-x.json"), "{ \"a\": ").unwrap();
    assert_eq!(
        settle(&r, json!([{"do": "currency", "value": "CNY"}])).0,
        400
    );
    assert_eq!(d.read("ledger-x.json").unwrap(), "{ \"a\": ");
}

#[test]
fn a_rule_renamed_stays_where_it_was() {
    let set = r#"{"rules": [{"account": "Assets:Bank", "file": "a.bean", "why": 1}, {"account": "Expenses", "file": "b.bean"}]}"#;
    let (d, r) = site("rules", "main.bean", Some(set));
    let renamed =
        json!([{"do": "rule", "was": "Assets:Bank", "group": "Assets", "value": "c.bean"}]);
    assert_eq!(settle(&r, renamed).0, 200);
    let now: Value = serde_json::from_str(&d.read("ledger-x.json").unwrap()).unwrap();
    let first = json!({"account": "Assets", "file": "c.bean", "why": 1});
    assert_eq!(
        now["rules"],
        json!([first, {"account": "Expenses", "file": "b.bean"}])
    );
}

#[test]
fn an_entry_goes_with_its_kind_or_with_the_transactions() {
    let (d, r) = site("kinds", "main.bean", Some("{}"));
    let extra = "2026-06-01 balance Assets:Bank  -30.00 CNY\n";
    std::fs::write(d.0.join("journals/2026.bean"), format!("{YEAR}{extra}")).unwrap();
    let note = json!({"kind": "note", "date": "2027-01-02", "account": "Assets:Bank", "comment": "x", "look": true});
    let bal = json!({"kind": "balance", "date": "2027-01-02", "account": "Assets:Bank", "amount": "-30.00 CNY", "look": true});
    // no notes yet: beside the balances
    assert_eq!(post(&r, "/edit/add", &note).1["file"], "journals/2026.bean");
    assert_eq!(post(&r, "/edit/add", &bal).1["file"], "journals/2026.bean");
    std::fs::write(d.0.join("journals/2026.bean"), YEAR).unwrap();
    // nor balances: where a transaction of that day goes
    assert_eq!(post(&r, "/edit/add", &note).1["file"], "journals/2027.bean");
}
