use std::path::PathBuf;

use adzuki_convert::{Converted, Dialect, Names, Refusal, convert};

fn with(name: &str, text: &str, dialect: Dialect, names: &Names) -> Result<Converted, Refusal> {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("main.journal");
    std::fs::write(&p, text).unwrap();
    convert(p.to_str().unwrap(), dialect, names)
}

/// From the first transaction on.
fn body(c: Converted) -> String {
    let i = c.text.find(" * ").expect("a transaction");
    c.text[c.text[..i].rfind('\n').unwrap() + 1..].to_owned()
}

fn hledger(name: &str, text: &str) -> Result<Converted, Refusal> {
    with(name, text, Dialect::Hledger, &Names::default())
}

fn ledger(name: &str, text: &str) -> Result<Converted, Refusal> {
    with(name, text, Dialect::Ledger, &Names::default())
}

#[test]
fn the_same_number_is_two() {
    let j = "2026-01-01 a\n  assets:cash  1,000 EUR\n  equity:open\n";
    assert!(body(hledger("n1", j).unwrap()).contains("Assets:Cash  1.000 EUR"));
    assert!(body(ledger("n2", j).unwrap()).contains("Assets:Cash  1000 EUR"));
}

#[test]
fn balances_are_set_by_date_or_by_place() {
    let j = "2026-01-05 later\n  assets:a  = $5\n  equity:e\n2026-01-01 earlier\n  assets:a  = $10\n  equity:e\n";
    let h = body(hledger("o1", j).unwrap());
    assert!(
        h.contains("Assets:A  -5 USD") && h.contains("Assets:A  10 USD"),
        "{h}"
    );
    let l = body(ledger("o2", j).unwrap());
    assert_eq!(l.matches("Assets:A  5 USD").count(), 2, "{l}");
}

#[test]
fn a_wrong_balance_is_refused_where_it_is() {
    let e = hledger("w", "2026-01-01 a\n  assets:a  $5 = $6\n  equity:e\n").unwrap_err();
    assert_eq!(e.at.unwrap().line, 2);
}

#[test]
fn everything_is_written_out() {
    let j = "\
2026-01-03=2026-01-04 ! (c1) Shop | bread  ; trip:, who: Ann
  assets:银行  $-7.50 = $-7.50  ; xy:1
  expenses:food \t $5
  (budget:food)  $-5
  expenses:drink
";
    let j = &j.replace("\\t", "");
    let c = hledger("all", j).unwrap();
    assert!(
        c.text.contains("open Assets:A银行\n  was: \"assets:银行\""),
        "{}",
        c.text
    );
    let i = c.text.find("2026-01-03 !").unwrap();
    assert_eq!(
        &c.text[i..],
        "\
2026-01-03 ! \"Shop\" \"bread\" #trip
  code: \"c1\"
  date2: 2026-01-04
  who: \"Ann\"
  Assets:A银行  -7.50 USD
    xy: \"1\"
  Expenses:Food  5 USD
  ; (budget:food)  -5 $
  Expenses:Drink  2.50 USD
2026-01-04 balance Assets:A银行  -7.50 USD
"
    );
}

#[test]
fn two_accounts_stay_two() {
    let j = "2026-01-01 a\n  assets:a b  $1\n  assets:a-b  $2\n  equity:e\n";
    let c = hledger("two", j).unwrap();
    assert!(c.text.contains("Assets:A-b  1 USD") && c.text.contains("Assets:A-b-2  2 USD"));
    assert_eq!(c.told.len(), 1);
}

#[test]
fn what_cannot_be_known_is_asked() {
    let yen = "2026-01-01 a\n  assets:a  ¥1\n  equity:e\n";
    assert!(hledger("y1", yen).unwrap_err().why.contains("CNY or JPY"));
    let names = Names {
        accounts: vec![("mine".into(), "Assets:Mine".into())],
        commodities: vec![("¥".into(), "CNY".into())],
    };
    let c = with("y2", yen, Dialect::Hledger, &names).unwrap();
    assert!(c.text.contains("Assets:A  1 CNY"));
    let top = "2026-01-01 a\n  mine:x  ¥1\n  equity:e\n";
    assert!(
        hledger("y3", top)
            .unwrap_err()
            .why
            .contains("--account mine=")
    );
    let c = with("y4", top, Dialect::Hledger, &names).unwrap();
    assert!(c.text.contains("Assets:Mine:X  1 CNY"));
    let both =
        "2026-01-01 a\n  assets:a  $1\n  equity:e\n2026-01-01 b\n  assets:a  1 USD\n  equity:e\n";
    assert!(
        hledger("y5", both)
            .unwrap_err()
            .why
            .contains("would both be USD")
    );
}

#[test]
fn what_was_rounded_away_has_its_own_account() {
    let j = "2026-01-02 b\n  assets:x  3 AAPL @ $33.4\n  assets:b  $-100\n";
    let c = hledger("r", j).unwrap();
    assert!(c.text.contains("Equity:Rounding  -0.2 USD"), "{}", c.text);
    let j = "2026-01-02 b\n  assets:x  $10.00\n  assets:b  $-9.996\n";
    assert!(hledger("r2", j).is_err());
}

#[test]
fn lots_are_sold_by_their_cost() {
    let j = "\
2026-01-01 buy
  assets:x  10 AAPL @ $50
  assets:c
2026-01-02 sell
  assets:x  -5 AAPL {$50} @ $70
  assets:c  $350
  income:gain
";
    let c = ledger("lots", j).unwrap();
    assert!(c.text.contains("10 AAPL {50 USD} @ 50 USD"), "{}", c.text);
    assert!(c.text.contains("Income:Gain  -100 USD"), "{}", c.text);
}

#[test]
fn rules_apply_only_in_ledger() {
    let j = "= food\n  liabilities:tax  0.1\n  expenses:tax  -0.1\n\n2026-01-01 a\n  expenses:food  $10\n  assets:c\n";
    assert!(body(ledger("rule1", j).unwrap()).contains("Liabilities:Tax  1.0 USD"));
    let h = hledger("rule2", j).unwrap();
    assert!(!body(h.clone()).contains("Tax"));
    assert!(h.text.contains("; = food"));
}

#[test]
fn includes_and_loops() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("inc");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("a.journal"),
        "2026-01-01 a\n  assets:a  $1\n  equity:e\n",
    )
    .unwrap();
    let c = hledger(
        "inc",
        "apply account me\ninclude a.journal\nend apply account\n",
    );
    assert!(c.unwrap_err().why.contains("\"me\""));
    std::fs::write(dir.join("b.journal"), "include main.journal\n").unwrap();
    let e = hledger("inc", "include b.journal\n").unwrap_err();
    assert!(e.why.contains("includes itself"), "{e}");
}

const BOUGHT: &str =
    "2026-01-01 buy\n  assets:x  10 AAPL {$50} @ $50\n  assets:c\n2026-01-02 sell\n";

#[test]
fn hledger_posts_the_gain_itself() {
    let gain = |name: &str, sale: &str| hledger(name, &format!("{BOUGHT}{sale}"));
    // the empty posting gets what was received, not the cost
    let c = gain("g1", "  assets:x  -5 AAPL {$50} @ $70\n  assets:c\n").unwrap();
    assert!(
        c.text
            .contains("Assets:C  350 USD\n  Income:Gain  -100 USD"),
        "{}",
        c.text
    );
    let c = gain("g2", "  assets:x  -5 AAPL {$50}\n  assets:c  $350\n").unwrap();
    assert!(
        c.text
            .contains("{50 USD} @@ 350 USD\n  Assets:C  350 USD\n  Income:Gain  -100 USD"),
        "{}",
        c.text
    );
    let c = gain(
        "g3",
        "  assets:x  -5 AAPL {$50} @ $70\n  assets:c  $350\n  income:other  $-100\n",
    )
    .unwrap();
    assert!(!c.text.contains("Income:Gain"), "{}", c.text);
    assert!(
        gain(
            "g4",
            "  assets:x  -5 AAPL {$50} @ $70\n  assets:c  $350\n  equity:o  $-100\n"
        )
        .is_err()
    );
    assert!(gain("g5", "  assets:x  5 AAPL {$50} @ $70\n  assets:c\n").is_err());
}

#[test]
fn a_tag_is_kept_beside_what_has_its_name() {
    let c = hledger(
        "t",
        "2026-01-01 (7) a  ; Code: 8\n  assets:a  $1  ; date: soon\n  equity:e\n",
    );
    assert!(c.is_err(), "not a date");
    let c = hledger(
        "t",
        "2026-01-01 (7) a  ; Code: 8\n  assets:a  $1\n  equity:e\n",
    )
    .unwrap();
    assert!(c.text.contains("code: \"7\"\n  ; Code: 8"), "{}", c.text);
}

#[test]
fn an_included_year_stays_in_ledger() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("year");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("y.inc"), "Y2024\n").unwrap();
    let j = "Y2025\ninclude y.*\n1/2 a\n  assets:a  $1\n  equity:e\n";
    assert!(ledger("year", j).unwrap().text.contains("2024-01-02 * "));
    assert!(hledger("year", j).unwrap().text.contains("2025-01-02 * "));
}
