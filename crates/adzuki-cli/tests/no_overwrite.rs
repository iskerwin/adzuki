//! `--output` never replaces a file: a wrong path, the ledger's own among them, fails and leaves the file as it was;
//! a new path gets the whole file, and no temporary file is left beside it.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A fresh directory holding a copy of a small fictional ledger.
fn dir(name: &str) -> (PathBuf, PathBuf) {
    let d = std::env::temp_dir().join(format!("adzuki-no-overwrite-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    let ledger = d.join("main.beancount");
    fs::write(
        &ledger,
        "2020-01-01 open Assets:Cash\n2020-01-01 open Equity:Opening\n\n\
         2020-02-01 * \"Opening\"\n  Assets:Cash  5.00 EUR\n  Equity:Opening\n",
    )
    .unwrap();
    (d, ledger)
}

fn adzuki(args: &[&Path]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_adzuki"))
        .args(args)
        .output()
        .unwrap()
}

fn names(d: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(d)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

fn xlsx(ledger: &Path, output: &Path) -> Output {
    adzuki(&[
        Path::new("query"),
        ledger,
        Path::new("SELECT account, sum(position)"),
        Path::new("--format"),
        Path::new("xlsx"),
        Path::new("--output"),
        output,
    ])
}

#[test]
fn xlsx_never_replaces_a_file() {
    let (d, ledger) = dir("xlsx");
    let before = fs::read(&ledger).unwrap();
    let out = xlsx(&ledger, &ledger);
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("exists"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(fs::read(&ledger).unwrap(), before, "the ledger was changed");
    assert_eq!(names(&d), ["main.beancount"], "a file was left behind");

    let book = d.join("result.xlsx");
    assert!(xlsx(&ledger, &book).status.success());
    assert!(
        fs::read(&book).unwrap().starts_with(b"PK"),
        "not a workbook"
    );
    assert_eq!(names(&d), ["main.beancount", "result.xlsx"]);
    let written = fs::read(&book).unwrap();
    assert!(
        !xlsx(&ledger, &book).status.success(),
        "a second export replaced the first"
    );
    assert_eq!(fs::read(&book).unwrap(), written);
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn dump_never_replaces_a_file() {
    let (d, ledger) = dir("dump");
    let before = fs::read(&ledger).unwrap();
    let out = adzuki(&[Path::new("dump"), &ledger, Path::new("--output"), &ledger]);
    assert!(!out.status.success());
    assert_eq!(fs::read(&ledger).unwrap(), before, "the ledger was changed");
    assert_eq!(names(&d), ["main.beancount"]);
    fs::remove_dir_all(&d).unwrap();
}
