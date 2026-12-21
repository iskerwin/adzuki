//! `adzuki reconcile`: the exit status, and the entries either side lacks (the ledger's balance itself is checked
//! against Beancount by `oracle/reconcile_diff.py`).

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

const LEDGER: &str = "2024-01-01 open Assets:Fict:Giro\n2024-01-01 open Assets:Fict:Giro:Pocket\n\
    2024-01-01 open Expenses:Food\n2024-01-01 open Income:Salary\n2024-01-01 open Equity:Opening\n\n\
    2024-01-01 * \"Opening\"\n  Assets:Fict:Giro  1000.00 EUR\n  Equity:Opening\n\n\
    2024-01-03 * \"Fernhill Markt\"\n  Assets:Fict:Giro  -89.50 EUR\n  Expenses:Food\n\n\
    2024-01-20 * \"Pocket money\"\n  Assets:Fict:Giro:Pocket  10.00 EUR\n  Equity:Opening\n\n\
    2024-01-30 * \"Northwind AG\"\n  Assets:Fict:Giro  1400.00 EUR\n  Income:Salary\n\n\
    2024-01-31 * \"Bakery\"\n  Assets:Fict:Giro  -5.00 EUR\n  Expenses:Food\n\n\
    2024-02-01 * \"Next day\"\n  Assets:Fict:Giro  -1.00 EUR\n  Expenses:Food\n";

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("adzuki-reconcile-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    fs::write(d.join("main.beancount"), LEDGER).unwrap();
    d
}

fn adzuki(d: &PathBuf, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_adzuki"))
        .current_dir(d)
        .arg("reconcile")
        .args(["-e", "main.beancount"])
        .args(args)
        .output()
        .unwrap()
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

#[test]
fn a_balance_by_hand() {
    let d = dir("hand");
    // 1000 - 89.50 + 10 (a subaccount) + 1400 - 5 (on the last day); the next day's -1 left out
    let ok = adzuki(
        &d,
        &[
            "Assets:Fict:Giro",
            "--date",
            "2024-01-31",
            "--balance",
            "2315.50 EUR",
        ],
    );
    assert!(ok.status.success(), "{}", text(&ok));
    assert!(text(&ok).contains("agrees"));
    assert!(
        text(&ok).contains("2024-02-01 balance Assets:Fict:Giro"),
        "{}",
        text(&ok)
    );
    let off = adzuki(
        &d,
        &[
            "Assets:Fict:Giro",
            "--date",
            "2024-01-31",
            "--balance",
            "2310.50 EUR",
        ],
    );
    assert_eq!(off.status.code(), Some(1));
    assert!(
        text(&off).contains("difference  -5.00 EUR"),
        "{}",
        text(&off)
    );
    // a debt's balance is negative, and reads as a value, not an option
    let neg = adzuki(
        &d,
        &[
            "Assets:Fict:Giro",
            "--date",
            "2023-12-31",
            "--balance",
            "-1 EUR",
        ],
    );
    assert_eq!(neg.status.code(), Some(1), "{}", text(&neg));
    assert!(text(&neg).contains("ledger      0 EUR"), "{}", text(&neg));
    // nothing is written
    assert_eq!(
        fs::read_to_string(d.join("main.beancount")).unwrap(),
        LEDGER
    );
}

#[test]
fn usage_errors_exit_2() {
    let d = dir("usage");
    for args in [
        &[
            "Assets:Fict:Giro",
            "--date",
            "31.01.2024",
            "--balance",
            "1 EUR",
        ][..],
        &["Assets:Fict:Giro", "--date", "2024-01-31", "--balance", "1"],
        &["Assets:Fict:Giro", "--date", "2024-01-31"],
    ] {
        assert_eq!(adzuki(&d, args).status.code(), Some(2), "{args:?}");
    }
}

#[test]
fn a_statement_against_the_ledger() {
    let d = dir("statement");
    let statement = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../adzuki-import/tests/camt/statement.xml"
    );
    fs::write(
        d.join("import.toml"),
        "[[importer]]\nname = \"camt\"\nformat = \"camt053\"\nfiles = \"*.xml\"\naccount = \"Assets:Other\"\n\
         accounts = { \"DE00123456780000000001\" = \"Assets:Fict:Giro\" }\n",
    )
    .unwrap();
    let out = adzuki(&d, &["-c", "import.toml", "--statement", statement]);
    let t = text(&out);
    assert_eq!(out.status.code(), Some(1), "{t}");
    // the closing balance (2310.50) against the ledger's on the statement's last day
    assert!(t.contains("statement   2310.50 EUR"), "{t}");
    assert!(t.contains("ledger      2315.50 EUR"), "{t}");
    // the batch isn't in the ledger; the bakery and the subaccount's entry aren't on the statement; the salary
    // (a day apart) and the groceries match
    let lacks_ledger = t
        .split("On the statement, not in the ledger")
        .nth(1)
        .unwrap();
    let lacks_ledger = lacks_ledger.split("In the ledger").next().unwrap();
    assert!(
        lacks_ledger.contains("Batch of two") && !lacks_ledger.contains("Northwind"),
        "{t}"
    );
    let lacks_statement = t
        .split("In the ledger, not on the statement")
        .nth(1)
        .unwrap();
    assert!(
        lacks_statement.contains("Bakery") && lacks_statement.contains("Pocket money"),
        "{t}"
    );
    assert!(
        !lacks_statement.contains("Northwind") && !lacks_statement.contains("Fernhill"),
        "{t}"
    );
    assert!(!lacks_statement.contains("Next day"), "{t}");
}
