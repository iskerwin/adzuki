//! `ledger-x.json`: where entries go by it, what is written of it, and what is left alone.

use std::path::{Path, PathBuf};

use adzuki_core::Date;
use adzuki_diag::Lang;
use adzuki_rava::Rava;
use serde_json::{Value, json};

const MAIN: &str = "option \"operating_currency\" \"CNY\"\ninclude \"journals/2026.bean\"\n\
2020-01-01 open Assets:Bank CNY\n2020-01-01 open Assets:Receivable:Reimbursement CNY\n2020-01-01 open Expenses:Food:Lunch\n\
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
