//! `adzuki price` finds the files a ledger includes when the ledger is named from its own folder.

use std::fs;
use std::process::Command;

#[test]
fn a_ledger_named_from_its_folder_is_read_whole() {
    let d = std::env::temp_dir().join(format!("adzuki-price-paths-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    fs::write(
        d.join("main.beancount"),
        "2024-01-01 commodity KITE\n  price: \"USD:yahoo/KITE\"\n2024-01-01 open Assets:Bank\n\
         2024-01-01 open Equity:Start\n2024-01-02 * \"x\"\n  Assets:Bank  1 KITE {1.00 USD}\n  Equity:Start\n\
         include \"prices.beancount\"\n",
    )
    .unwrap();
    fs::write(
        d.join("prices.beancount"),
        "2024-01-03 price KITE  2.00 USD\n",
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_adzuki"))
        .current_dir(&d)
        .args(["price", "--update", "--dry-run", "--date", "2024-01-06"])
        .arg("main.beancount")
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{out:?}");
    // from the day after the included price
    assert!(
        said.contains("2024-01-04") && !said.contains("2024-01-03"),
        "{said}"
    );
    fs::remove_dir_all(&d).unwrap();
}
