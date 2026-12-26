//! Rules (no oracle: beangulp has none): the first matching rule sets what it names, and nothing else changes.

use adzuki_core::data::{Directive, Kind};
use adzuki_import::{Config, csv, deduplicate, print, rules};

const IMPORTERS: &str = "[[importer]]\nname = \"bank\"\nfiles = \"bank*.csv\"\naccount = \"Assets:Bank\"\n\
    currency = \"EUR\"\n[importer.columns]\ndate = { column = \"D\" }\namount = { column = \"A\" }\n\
    narration = \"N\"\npayee = \"P\"\n\n\
    [[importer]]\nname = \"card\"\nfiles = \"card*.csv\"\naccount = \"Liabilities:Card\"\ncurrency = \"EUR\"\n\
    [importer.columns]\ndate = { column = \"D\" }\namount = { column = \"A\" }\nnarration = \"N\"\n";

const BANK: &str = "D,A,N,P\n\
    2024-01-02,-3.50,COFFEE SHOP 12,\n\
    2024-01-03,-80.00,Coffee machine,Acme\n\
    2024-01-04,2500.00,Salary January,Northwind\n\
    2024-01-05,-12.00,Taxi,Kestrel Taxis\n\
    2024-01-06,-40.00,Card repayment,\n";

const CARD: &str = "D,A,N\n2024-01-02,-3.50,COFFEE SHOP 12\n";

fn run(rules: &str) -> Result<String, String> {
    let config = Config::parse(&format!("{IMPORTERS}\n{rules}")).map_err(|e| e.to_string())?;
    let names: Vec<String> = config.importers.iter().map(|i| i.name.clone()).collect();
    let compiled = rules::compile(&config.rules, &names)?;
    let read = |path: &str, text: &str| {
        let i = config.identify(path).unwrap().unwrap();
        (
            path.to_owned(),
            i.account.clone(),
            csv::extract(i, path, text.as_bytes()).unwrap(),
        )
    };
    let mut x = deduplicate(
        vec![read("/bank1.csv", BANK), read("/card1.csv", CARD)],
        &[],
    );
    rules::apply(&compiled, &mut x, |p| {
        config.identify(p).unwrap().unwrap().name.clone()
    });
    Ok(print(&x))
}

/// The entry containing `needle`, its runs of spaces squeezed to one (the printer aligns the numbers).
fn entry(out: &str, needle: &str) -> String {
    let squeeze = |t: &str| {
        t.split('\n')
            .map(|l| {
                l.split(' ')
                    .filter(|w| !w.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    out.split("\n\n")
        .map(squeeze)
        .find(|e| e.contains(needle))
        .unwrap_or_else(|| panic!("no entry for {needle} in\n{out}"))
}

const RULES: &str = r#"
[[rule]]
importer = "bank"
when = { narration = "(?i)coffee", max = "0", min = "-10" }
set = { payee = "Corner Cafe", account = "Expenses:Food:Coffee", tags = ["coffee"] }

[[rule]]
when = { narration = "(?i)coffee" }
set = { account = "Expenses:Home", links = ["machine"] }

[[rule]]
when = { payee = "^Northwind$", account = "Assets:Bank", currency = "EUR", min = "0" }
set = { account = "Income:Salary", narration = "Salary", flag = "!" }

[[rule]]
when = { narration = "repayment" }
set = { account = "Liabilities:Card" }
"#;

#[test]
fn the_first_matching_rule_sets_what_it_names() {
    let out = run(RULES).unwrap();
    // inside the bounds, for this importer: the first rule
    assert_eq!(
        entry(&out, "COFFEE SHOP 12\" #coffee"),
        "2024-01-02 * \"Corner Cafe\" \"COFFEE SHOP 12\" #coffee\nAssets:Bank -3.50 EUR\nExpenses:Food:Coffee"
    );
    // outside the first rule's bounds: the second; the payee it doesn't set is kept
    assert_eq!(
        entry(&out, "Coffee machine"),
        "2024-01-03 * \"Acme\" \"Coffee machine\" ^machine\nAssets:Bank -80.00 EUR\nExpenses:Home"
    );
    // another importer's entry skips the first rule though it would match
    assert!(entry(&out, "Liabilities:Card -3.50 EUR").contains("Expenses:Home"));
    assert_eq!(
        entry(&out, "Salary"),
        "2024-01-04 ! \"Northwind\" \"Salary\"\nAssets:Bank 2500.00 EUR\nIncome:Salary"
    );
    // no rule: unchanged, one posting
    assert_eq!(
        entry(&out, "Taxi"),
        "2024-01-05 * \"Kestrel Taxis\" \"Taxi\"\nAssets:Bank -12.00 EUR"
    );
    assert!(entry(&out, "Card repayment").ends_with("Liabilities:Card"));
}

#[test]
fn a_fallback_rule_last_catches_the_rest() {
    let out = run(&format!(
        "{RULES}\n[[rule]]\nset = {{ account = \"Expenses:Uncategorized\" }}\n"
    ))
    .unwrap();
    assert!(entry(&out, "Taxi").ends_with("Expenses:Uncategorized"));
    // earlier rules still win
    assert!(entry(&out, "Salary").ends_with("Income:Salary"));
}

#[test]
fn a_bad_rule_is_refused_before_anything_is_read() {
    let cases = [
        (
            "importer = \"nope\"\nset = { flag = \"!\" }",
            "no importer is named \"nope\"",
        ),
        (
            "when = { narration = \"(\" }\nset = { flag = \"!\" }",
            "rule 1:",
        ),
        (
            "when = { min = \"ten\" }\nset = { flag = \"!\" }",
            "not a number",
        ),
        ("set = { }", "sets nothing"),
        ("set = { account = \"expenses:food\" }", "can't read"),
        ("set = { tags = [\"two words\"] }", "can't read"),
        ("set = { flag = \"x\" }", "can't read"),
    ];
    for (rule, want) in cases {
        let got = run(&format!("[[rule]]\n{rule}\n"));
        assert!(
            got.as_ref().is_err_and(|e| e.contains(want)),
            "{rule}: {got:?}"
        );
    }
    assert!(run("[[rule]]\nset = { payee = \"x\" }\nextra = 1\n").is_err());
}

#[test]
fn rules_run_after_duplicates_are_marked() {
    // the ledger's entry names another account; beangulp marks the statement's as its duplicate, and a rule
    // that adds Expenses:Food:Coffee must not undo that
    let config = Config::parse(&format!("{IMPORTERS}\n{RULES}")).unwrap();
    let names: Vec<String> = config.importers.iter().map(|i| i.name.clone()).collect();
    let compiled = rules::compile(&config.rules, &names).unwrap();
    let ledger: Vec<std::sync::Arc<Directive>> = adzuki_syntax::parse(
        adzuki_core::FileId(0),
        "/main.beancount",
        "2024-01-02 * \"COFFEE SHOP 12\"\n  Assets:Bank  -3.50 EUR\n  Expenses:Other\n",
    )
    .directives
    .into_iter()
    .map(std::sync::Arc::new)
    .collect();
    assert_eq!(ledger.len(), 1);
    let i = config.identify("/bank1.csv").unwrap().unwrap();
    let entries = csv::extract(i, "/bank1.csv", BANK.as_bytes()).unwrap();
    let mut x = deduplicate(
        vec![("/bank1.csv".into(), i.account.clone(), entries)],
        &ledger,
    );
    rules::apply(&compiled, &mut x, |_| "bank".into());
    let coffee: Vec<&(Directive, _)> = x[0]
        .entries
        .iter()
        .filter(|(e, _)| matches!(&e.kind, Kind::Transaction { narration, .. } if narration == "COFFEE SHOP 12"))
        .collect();
    assert_eq!(coffee.len(), 1);
    assert!(coffee[0].1.is_some(), "still a duplicate");
}
