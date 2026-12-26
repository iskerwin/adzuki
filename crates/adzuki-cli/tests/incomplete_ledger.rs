//! A ledger that wasn't read in full gives no query result, no report and no lint findings: the command names what it couldn't read
//! and fails, rather than print totals that look right but are short.

use std::path::Path;
use std::process::Command;

fn ledger() -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/incomplete/main.beancount")
        .display()
        .to_string()
}

fn refuses(args: &[&str]) {
    let out = Command::new(env!("CARGO_BIN_EXE_adzuki"))
        .args(args)
        .output()
        .unwrap();
    let missing = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/incomplete/missing.beancount");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{args:?} succeeded");
    assert!(
        out.stdout.is_empty(),
        "{args:?} printed {}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert!(
        stderr.contains(&missing.display().to_string()),
        "{args:?}: {stderr}"
    );
}

#[test]
fn query_refuses_an_incomplete_ledger() {
    let l = ledger();
    refuses(&["query", &l, "SELECT sum(position)"]);
    refuses(&["query", &l, "SELECT sum(position)", "--format", "json"]);
}

#[test]
fn report_refuses_an_incomplete_ledger() {
    refuses(&["report", "trial-balance", &ledger()]);
}

#[test]
fn lint_refuses_an_incomplete_ledger() {
    // a partial ledger makes accounts look unused and assertions missing
    refuses(&["lint", &ledger(), "--today", "2020-06-30"]);
}
