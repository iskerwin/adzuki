//! Transfers between imported accounts (adzuki's own; beangulp has none): which entries are a transfer's two
//! sides, and what becomes of them.

use std::sync::Arc;

use adzuki_core::data::Directive;
use adzuki_import::{Config, csv, deduplicate, print, rules, transfers};

const CONFIG: &str = "[transfers]\ndays = 3\n\n\
    [[importer]]\nname = \"bank\"\nfiles = \"bank*.csv\"\naccount = \"Assets:Bank\"\ncurrency = \"EUR\"\n\
    [importer.columns]\ndate = { column = \"D\" }\namount = { column = \"A\" }\nnarration = \"N\"\n\n\
    [[importer]]\nname = \"card\"\nfiles = \"card*.csv\"\naccount = \"Liabilities:Card\"\ncurrency = \"EUR\"\n\
    [importer.columns]\ndate = { column = \"D\" }\namount = { column = \"A\" }\nnarration = \"N\"\n\n\
    [[importer]]\nname = \"save\"\nfiles = \"save*.csv\"\naccount = \"Assets:Savings\"\ncurrency = \"EUR\"\n\
    [importer.columns]\ndate = { column = \"D\" }\namount = { column = \"A\" }\nnarration = \"N\"\n";

const BANK: &str = "D,A,N\n\
    2024-02-10,-500.00,Card repayment\n\
    2024-02-12,-200.00,To savings\n\
    2024-02-20,-75.00,Card repayment late\n\
    2024-02-21,-30.00,Lunch\n\
    2024-02-22,-30.00,Lunch again\n";

const CARD: &str = "D,A,N\n\
    2024-02-11,500.00,Payment received\n\
    2024-02-25,75.00,Payment received\n\
    2024-02-21,-30.00,Lunch charge\n";

// two candidates for the bank's -200: the nearer one (the 13th) is taken
const SAVE: &str = "D,A,N\n2024-02-15,200.00,From checking\n2024-02-13,200.00,From checking\n2024-02-22,30.00,Refund\n";

fn run(
    extra_rules: &str,
    ledger: &[Arc<Directive>],
) -> (Vec<adzuki_import::Extracted>, usize, String) {
    let config = Config::parse(&format!("{CONFIG}\n{extra_rules}")).unwrap();
    let read = |path: &str, text: &str| {
        let i = config.identify(path).unwrap().unwrap();
        (
            path.to_owned(),
            i.account.clone(),
            csv::extract(i, path, text.as_bytes()).unwrap(),
        )
    };
    let mut x = deduplicate(
        vec![
            read("bank1.csv", BANK),
            read("card1.csv", CARD),
            read("save1.csv", SAVE),
        ],
        ledger,
    );
    let joined = transfers::join(config.transfers.as_ref().unwrap(), &mut x, ledger);
    let names: Vec<String> = config.importers.iter().map(|i| i.name.clone()).collect();
    let compiled = rules::compile(&config.rules, &names).unwrap();
    rules::apply(&compiled, &mut x, |p| {
        config.identify(p).unwrap().unwrap().name.clone()
    });
    let printed = print(&x);
    (x, joined, printed)
}

fn kept(x: &[adzuki_import::Extracted]) -> Vec<String> {
    x.iter()
        .flat_map(|s| &s.entries)
        .filter(|(_, dup)| dup.is_none())
        .map(|(d, _)| {
            adzuki_edit::print::entry(d, false)
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect()
}

#[test]
fn a_transfer_is_one_entry() {
    let (x, joined, _) = run("", &[]);
    let k = kept(&x);
    // repayment within three days: one entry, the earlier side's, with the card's account
    assert!(
        k.contains(
            &"2024-02-10 * \"Card repayment\" Assets:Bank -500.00 EUR Liabilities:Card".to_owned()
        ),
        "{k:#?}"
    );
    // the nearer of two candidates
    assert!(
        k.contains(
            &"2024-02-12 * \"To savings\" Assets:Bank -200.00 EUR Assets:Savings".to_owned()
        ),
        "{k:#?}"
    );
    assert!(
        k.contains(&"2024-02-15 * \"From checking\" Assets:Savings 200.00 EUR".to_owned()),
        "{k:#?}"
    );
    // five days apart: not a transfer
    assert!(
        k.contains(&"2024-02-20 * \"Card repayment late\" Assets:Bank -75.00 EUR".to_owned()),
        "{k:#?}"
    );
    assert!(
        k.contains(&"2024-02-25 * \"Payment received\" Liabilities:Card 75.00 EUR".to_owned()),
        "{k:#?}"
    );
    // the same sign on both sides: two payments, not a transfer
    assert!(
        k.contains(&"2024-02-21 * \"Lunch charge\" Liabilities:Card -30.00 EUR".to_owned()),
        "{k:#?}"
    );
    // -30 on the 21st pairs with the refund of +30 a day later in savings, the nearest; the 22nd's -30 is left
    assert!(
        k.contains(&"2024-02-21 * \"Lunch\" Assets:Bank -30.00 EUR Assets:Savings".to_owned()),
        "{k:#?}"
    );
    assert!(
        k.contains(&"2024-02-22 * \"Lunch again\" Assets:Bank -30.00 EUR".to_owned()),
        "{k:#?}"
    );
    assert_eq!(joined, 3);
    assert_eq!(k.len(), 11 - 3);
}

#[test]
fn the_other_side_is_printed_commented_out() {
    let (_, _, printed) = run("", &[]);
    let card = printed.split("**** card1.csv").nth(1).unwrap();
    assert!(
        card.contains("; duplicate of bank1.csv:2\n; 2024-02-11 * \"Payment received\""),
        "{printed}"
    );
}

#[test]
fn a_rule_keeps_a_joined_entry_s_other_account() {
    let rule = "[[rule]]\nwhen = { narration = \"(?i)card repayment\" }\n\
                set = { account = \"Expenses:Wrong\", payee = \"Card\" }\n";
    let (x, _, _) = run(rule, &[]);
    let k = kept(&x);
    assert!(
        k.contains(
            &"2024-02-10 * \"Card\" \"Card repayment\" Assets:Bank -500.00 EUR Liabilities:Card"
                .to_owned()
        ),
        "{k:#?}"
    );
    assert!(
        k.contains(
            &"2024-02-20 * \"Card\" \"Card repayment late\" Assets:Bank -75.00 EUR Expenses:Wrong"
                .to_owned()
        ),
        "{k:#?}"
    );
}

#[test]
fn a_side_the_ledger_has_is_not_joined() {
    // the repayment is already in the ledger, written with the card's amount left out and filled in by Beancount
    // (beangulp's test leaves that posting out, so only the bank's side is its duplicate); the card's side is found
    // by its account and exact amount
    let dir = std::env::temp_dir().join(format!("adzuki-transfers-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let main = dir.join("main.beancount");
    std::fs::write(
        &main,
        "2024-01-01 open Assets:Bank\n2024-01-01 open Liabilities:Card\n\
         2024-02-10 * \"Card repayment\"\n  Assets:Bank  -500.00 EUR\n  Liabilities:Card\n",
    )
    .unwrap();
    let loaded = adzuki_engine::load(
        main.to_str().unwrap(),
        &adzuki_engine::FsSource,
        adzuki_engine::Stage::Full,
    );
    let ledger = loaded.directives;
    let (x, _, _) = run("", &ledger);
    let k = kept(&x);
    assert!(
        !k.iter()
            .any(|e| e.contains("Card repayment\" Assets:Bank -500.00")),
        "{k:#?}"
    );
    // the card's +500 too
    assert!(!k.iter().any(|e| e.starts_with("2024-02-11")), "{k:#?}");
}

#[test]
fn transfers_are_off_unless_configured() {
    let config = Config::parse(&CONFIG.replace("[transfers]\ndays = 3\n", "")).unwrap();
    assert!(config.transfers.is_none());
    let config = Config::parse(&CONFIG.replace("days = 3\n", "")).unwrap();
    assert_eq!(config.transfers.unwrap().days, 3);
}

#[test]
fn only_a_transfer_between_imported_accounts_is_looked_for_in_the_ledger() {
    // three days after the 22nd's -30 (past beangulp's two days): a ledger entry on the bank's account with the same
    // amount, its other leg an expense, is no transfer, and the statement's entry stays
    let dir = std::env::temp_dir().join(format!("adzuki-transfers-expense-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let main = dir.join("main.beancount");
    std::fs::write(
        &main,
        "2024-01-01 open Assets:Bank\n2024-01-01 open Expenses:Food\n\
         2024-02-25 * \"Lunch\"\n  Assets:Bank  -30.00 EUR\n  Expenses:Food\n",
    )
    .unwrap();
    let ledger = adzuki_engine::load(
        main.to_str().unwrap(),
        &adzuki_engine::FsSource,
        adzuki_engine::Stage::Full,
    )
    .directives;
    let (x, _, _) = run("", &ledger);
    assert!(
        kept(&x).contains(&"2024-02-22 * \"Lunch again\" Assets:Bank -30.00 EUR".to_owned()),
        "{:#?}",
        kept(&x)
    );
}
