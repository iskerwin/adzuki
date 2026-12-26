//! `adzuki import --write` with rules: entries a rule gives their other posting balance, so they are written without
//! `--force`; one left with a single posting still stops the write, and nothing changes.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

const LEDGER: &str = "2024-01-01 open Assets:Bank\n2024-01-01 open Expenses:Food\n\
    2024-01-01 open Expenses:Uncategorized\n2024-01-01 open Income:Salary\n";

const STATEMENT: &str = "Date,Amount,Text\n2024-01-02,-3.50,Coffee\n2024-01-04,2500.00,Salary\n\
    2024-01-05,-12.00,Taxi\n";

const IMPORTER: &str = "[[importer]]\nname = \"bank\"\nfiles = \"*.csv\"\naccount = \"Assets:Bank\"\n\
    currency = \"EUR\"\n[importer.columns]\ndate = { column = \"Date\" }\namount = { column = \"Amount\" }\n\
    narration = \"Text\"\n\n\
    [[rule]]\nwhen = { narration = \"Coffee\" }\nset = { account = \"Expenses:Food\" }\n\n\
    [[rule]]\nwhen = { narration = \"Salary\", min = \"0\" }\nset = { account = \"Income:Salary\" }\n";

fn dir(name: &str, config: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("adzuki-import-rules-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    fs::write(d.join("main.beancount"), LEDGER).unwrap();
    fs::write(d.join("bank.csv"), STATEMENT).unwrap();
    fs::write(d.join("import.toml"), config).unwrap();
    d
}

fn import(d: &PathBuf) -> Output {
    Command::new(env!("CARGO_BIN_EXE_adzuki"))
        .current_dir(d)
        .args([
            "import",
            "-c",
            "import.toml",
            "-e",
            "main.beancount",
            "--write",
            "imported.beancount",
            "bank.csv",
        ])
        .output()
        .unwrap()
}

#[test]
fn one_entry_without_a_rule_stops_the_write() {
    let d = dir("partial", IMPORTER);
    let out = import(&d);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{err}");
    assert!(err.contains("--force"), "{err}");
    assert_eq!(
        fs::read_to_string(d.join("main.beancount")).unwrap(),
        LEDGER
    );
    assert!(!d.join("imported.beancount").exists());
}

#[test]
fn entries_every_rule_balances_are_written_without_force() {
    let config =
        format!("{IMPORTER}\n[[rule]]\nset = {{ account = \"Expenses:Uncategorized\" }}\n");
    let d = dir("all", &config);
    let out = import(&d);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{err}");
    let written = fs::read_to_string(d.join("imported.beancount")).unwrap();
    for account in ["Expenses:Food", "Income:Salary", "Expenses:Uncategorized"] {
        assert!(written.contains(account), "{account} in\n{written}");
    }
    let check = Command::new(env!("CARGO_BIN_EXE_adzuki"))
        .current_dir(&d)
        .args(["check", "main.beancount"])
        .output()
        .unwrap();
    assert!(
        check.status.success(),
        "{}",
        String::from_utf8_lossy(&check.stdout)
    );
}

/// `--write --review` with answers on standard input.
fn review(d: &PathBuf, answers: &str) -> Output {
    use std::io::Write;
    let mut child = Command::new(env!("CARGO_BIN_EXE_adzuki"))
        .current_dir(d)
        .args([
            "import",
            "-c",
            "import.toml",
            "-e",
            "main.beancount",
            "--write",
            "imported.beancount",
            "--review",
            "bank.csv",
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(answers.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn review_writes_only_what_is_accepted() {
    let config =
        format!("{IMPORTER}\n[[rule]]\nset = {{ account = \"Expenses:Uncategorized\" }}\n");
    // yes to the coffee, no to the salary, a wrong answer asked again, yes to the taxi
    let d = dir("review-some", &config);
    let out = review(&d, "y\nn\nmaybe\ny\n");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{err}");
    assert!(
        err.contains("(1 of 3)") && err.contains("y, n, a or q"),
        "{err}"
    );
    let written = fs::read_to_string(d.join("imported.beancount")).unwrap();
    assert!(
        written.contains("Coffee") && written.contains("Taxi"),
        "{written}"
    );
    assert!(!written.contains("Salary"), "{written}");
    // all from the second on
    let d = dir("review-all", &config);
    let out = review(&d, "n\na\n");
    assert!(out.status.success());
    let written = fs::read_to_string(d.join("imported.beancount")).unwrap();
    assert!(
        !written.contains("Coffee") && written.contains("Salary") && written.contains("Taxi"),
        "{written}"
    );
    // q, or the input ending, writes nothing
    for answers in ["y\nq\n", "y\n"] {
        let d = dir("review-quit", &config);
        let out = review(&d, answers);
        assert!(String::from_utf8_lossy(&out.stderr).contains("nothing written"));
        assert!(!d.join("imported.beancount").exists());
        assert_eq!(
            fs::read_to_string(d.join("main.beancount")).unwrap(),
            LEDGER
        );
    }
}
