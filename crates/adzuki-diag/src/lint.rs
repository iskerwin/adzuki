//! `adzuki lint`: rules beyond Beancount's validation, each on or off by `custom "adzuki-lint"` entries in the ledger
//! (docs/lint.md).

use std::collections::{HashMap, HashSet};

use adzuki_core::Decimal;
use adzuki_core::data::{Date, Directive, Kind, Meta, MetaValue};
use adzuki_engine::Parsed;
use adzuki_syntax::options::OptValue;
use regex::Regex;

/// One rule broken, at one entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub file: String,
    pub line: u32,
    pub code: &'static str,
    pub rule: &'static str,
    pub message: String,
}

/// The rules, by name: code, name.
const RULES: [(&str, &str); 4] = [
    ("L001", "account-names"),
    ("L002", "balance-assertions"),
    ("L003", "stale-prices"),
    ("L004", "unused-accounts"),
];

/// The rules as the ledger configures them: `None` is off.
#[derive(Clone, Debug)]
pub struct Config {
    /// The pattern as written, and as compiled (anchored at both ends).
    pub account_names: Option<(String, Regex)>,
    /// `Some(None)`: at least one assertion; `Some(Some(n))`: the newest within `n` days of the newest posting.
    pub balance_assertions: Option<Option<i64>>,
    pub stale_prices: Option<i64>,
    pub unused_accounts: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            account_names: None,
            balance_assertions: Some(None),
            stale_prices: Some(30),
            unused_accounts: true,
        }
    }
}

fn text(v: &MetaValue) -> Option<&str> {
    match v {
        MetaValue::Str(s) | MetaValue::Account(s) => Some(s),
        _ => None,
    }
}

fn days(value: &str, default: i64) -> Result<Option<i64>, ()> {
    match value {
        "off" => Ok(None),
        "on" => Ok(Some(default)),
        v => match v.parse::<i64>() {
            Ok(n) if n >= 0 => Ok(Some(n)),
            _ => Err(()),
        },
    }
}

fn at(meta: &Meta, code: &'static str, rule: &'static str, message: String) -> Finding {
    Finding {
        file: meta.file.to_string(),
        line: meta.line,
        code,
        rule,
        message,
    }
}

impl Config {
    /// From the ledger's `custom "adzuki-lint" "RULE" "VALUE"` entries, in order, the last one for a rule winning; an
    /// entry naming no rule, or a value its rule can't read, is a finding (`L000`) and leaves the rule as it was.
    pub fn new<'a>(entries: impl IntoIterator<Item = &'a Directive>) -> (Self, Vec<Finding>) {
        let mut c = Self::default();
        let mut bad = Vec::new();
        for d in entries {
            let Kind::Custom { kind, values } = &d.kind else {
                continue;
            };
            if kind != "adzuki-lint" {
                continue;
            }
            let v = values.as_deref().unwrap_or_default();
            let (rule, value) = match (
                v.first().and_then(|(x, _)| text(x)),
                v.get(1).and_then(|(x, _)| text(x)),
            ) {
                (Some(r), Some(x)) if v.len() == 2 => (r, x),
                _ => {
                    bad.push(at(
                        &d.meta,
                        "L000",
                        "lint-option",
                        "expected a rule name and a value, both strings".into(),
                    ));
                    continue;
                }
            };
            let ok = match rule {
                "account-names" => match value {
                    "off" => {
                        c.account_names = None;
                        true
                    }
                    "on" => false,
                    p => match Regex::new(&format!("^(?:{p})$")) {
                        Ok(r) => {
                            c.account_names = Some((p.to_owned(), r));
                            true
                        }
                        Err(_) => false,
                    },
                },
                "balance-assertions" => match value {
                    "off" => {
                        c.balance_assertions = None;
                        true
                    }
                    "on" => {
                        c.balance_assertions = Some(None);
                        true
                    }
                    v => days(v, 0).map(|n| c.balance_assertions = Some(n)).is_ok(),
                },
                "stale-prices" => days(value, 30).map(|n| c.stale_prices = n).is_ok(),
                "unused-accounts" => match value {
                    "on" | "off" => {
                        c.unused_accounts = value == "on";
                        true
                    }
                    _ => false,
                },
                _ => {
                    let names: Vec<&str> = RULES.iter().map(|(_, n)| *n).collect();
                    bad.push(at(
                        &d.meta,
                        "L000",
                        "lint-option",
                        format!("no rule {rule:?}; the rules are {}", names.join(", ")),
                    ));
                    continue;
                }
            };
            if !ok {
                bad.push(at(
                    &d.meta,
                    "L000",
                    "lint-option",
                    format!("{rule}: can't read the value {value:?}"),
                ));
            }
        }
        (c, bad)
    }
}

fn under(account: &str, root: &str) -> bool {
    account
        .strip_prefix(root)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(':'))
}

/// Every finding for the ledger, `today` being the day prices are judged on, in the ledger's order.
pub fn lint(ledger: &Parsed, today: Date) -> Vec<Finding> {
    let entries: Vec<&Directive> = ledger.directives.iter().map(|d| &**d).collect();
    let (config, mut out) = Config::new(entries.iter().copied());
    let [assets, liabilities, ..] = ledger.options.root_names();
    let held_root = |a: &str| under(a, assets) || under(a, liabilities);

    let mut opens: Vec<(&str, &Meta)> = Vec::new();
    let mut closed: HashSet<&str> = HashSet::new();
    let mut named: HashSet<&str> = HashSet::new();
    let mut last_posting: HashMap<&str, (Date, &Meta)> = HashMap::new();
    let mut last_balance: HashMap<&str, Date> = HashMap::new();
    let mut units: HashMap<&str, Decimal> = HashMap::new();
    let mut first_posting: HashMap<&str, &Meta> = HashMap::new();
    let mut last_price: HashMap<&str, (Date, &Meta)> = HashMap::new();
    let mut commodity: HashMap<&str, &Meta> = HashMap::new();
    for d in &entries {
        match &d.kind {
            Kind::Open { account, .. } => opens.push((account, &d.meta)),
            Kind::Close { account } => {
                closed.insert(account);
            }
            Kind::Commodity { currency } => {
                commodity.entry(currency).or_insert(&d.meta);
            }
            Kind::Pad {
                account,
                source_account,
            } => {
                named.insert(account);
                named.insert(source_account);
            }
            Kind::Balance { account, .. } => {
                named.insert(account);
                last_balance.insert(account, d.date);
            }
            Kind::Note { account, .. } | Kind::Document { account, .. } => {
                named.insert(account);
            }
            Kind::Price { currency, .. } if d.date <= today => {
                last_price.insert(currency, (d.date, &d.meta));
            }
            Kind::Transaction { postings, .. } => {
                for p in postings {
                    let meta = p.meta.as_ref().unwrap_or(&d.meta);
                    named.insert(&p.account);
                    last_posting.insert(&p.account, (d.date, meta));
                    if !held_root(&p.account) || d.date > today {
                        continue;
                    }
                    if let Some(a) = &p.units
                        && let (Some(n), Some(c)) = (a.number.as_option(), a.currency.as_option())
                    {
                        let sum = units.entry(c).or_insert(Decimal::ZERO);
                        *sum = *sum + *n;
                        first_posting.entry(c).or_insert(meta);
                    }
                }
            }
            _ => {}
        }
    }

    for (account, meta) in &opens {
        if let Some((pattern, r)) = &config.account_names
            && !r.is_match(account)
        {
            out.push(at(
                meta,
                "L001",
                "account-names",
                format!("{account} doesn't match {pattern}"),
            ));
        }
        if let Some(n) = config.balance_assertions
            && held_root(account)
            && let Some((posted, _)) = last_posting.get(account)
        {
            match last_balance.get(account) {
                None => out.push(at(meta, "L002", "balance-assertions", format!("{account} has postings but no balance assertion"))),
                Some(b) if n.is_some_and(|n| posted.ordinal() - b.ordinal() > n) => out.push(at(
                    meta,
                    "L002",
                    "balance-assertions",
                    format!(
                        "{account}'s last balance assertion ({b}) is more than {} days before its last posting ({posted})",
                        n.unwrap_or_default()
                    ),
                )),
                Some(_) => {}
            }
        }
        if config.unused_accounts && !closed.contains(account) && !named.contains(account) {
            out.push(at(
                meta,
                "L004",
                "unused-accounts",
                format!("{account} is open but no entry uses it"),
            ));
        }
    }

    if let Some(n) = config.stale_prices {
        let operating: HashSet<&str> = match ledger.options.get("operating_currency") {
            Some(OptValue::List(l)) => l
                .iter()
                .filter_map(|v| match v {
                    OptValue::Str(s) => Some(s.as_str()),
                    _ => None,
                })
                .collect(),
            _ => HashSet::new(),
        };
        let mut held: Vec<&str> = units
            .iter()
            .filter(|(c, sum)| !sum.is_zero() && !operating.contains(**c))
            .map(|(c, _)| *c)
            .collect();
        held.sort_unstable();
        for c in held {
            match last_price.get(c) {
                Some((d, _)) if today.ordinal() - d.ordinal() <= n => {}
                Some((d, meta)) => out.push(at(
                    meta,
                    "L003",
                    "stale-prices",
                    format!("{c} is held on {today} but its last price is from {d}, more than {n} days before"),
                )),
                None => {
                    let meta = commodity.get(c).or_else(|| first_posting.get(c)).expect("a held commodity has a posting");
                    out.push(at(meta, "L003", "stale-prices", format!("{c} is held on {today} but has no price")));
                }
            }
        }
    }

    out.sort_by(|a, b| (&a.file, a.line, a.code).cmp(&(&b.file, b.line, b.code)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::ledger;

    const TODAY: &str = "2024-06-30";

    /// The codes lint finds in the ledger, with their lines.
    fn found(text: &str) -> Vec<(u32, &'static str)> {
        let today = Date::new(2024, 6, 30).unwrap();
        assert_eq!(today.to_string(), TODAY);
        lint(&ledger(text), today)
            .into_iter()
            .map(|f| (f.line, f.code))
            .collect()
    }

    fn with(option: &str, text: &str) -> String {
        format!("2024-01-01 custom \"adzuki-lint\" {option}\n{text}")
    }

    // A used, asserted account and a cash account; nothing fires.
    const CLEAN: &str = "option \"operating_currency\" \"EUR\"\n\
        2024-01-01 open Assets:Cash\n\
        2024-01-01 open Equity:Opening\n\
        2024-02-01 * \"in\"\n  Assets:Cash  5 EUR\n  Equity:Opening\n\
        2024-03-01 balance Assets:Cash  5 EUR\n";

    #[test]
    fn a_clean_ledger_has_no_findings() {
        assert_eq!(found(CLEAN), []);
    }

    #[test]
    fn account_names_is_off_until_given_a_pattern() {
        let text = "2024-01-01 open Assets:CashBox\n2024-01-01 open Equity:E\n\
            2024-02-01 * \"in\"\n  Assets:CashBox  5 EUR\n  Equity:E\n2024-03-01 balance Assets:CashBox  5 EUR\n\
            option \"operating_currency\" \"EUR\"\n";
        assert_eq!(found(text), []);
        let pattern = "\"account-names\" \"[A-Z][a-z]*(:[A-Z][a-z]*)*\"";
        assert_eq!(found(&with(pattern, text)), [(2, "L001")]);
        assert_eq!(found(&with("\"account-names\" \"[A-Za-z:-]+\"", text)), []);
        let off = format!(
            "{}\n2024-01-02 custom \"adzuki-lint\" \"account-names\" \"off\"\n",
            with(pattern, text)
        );
        assert_eq!(found(&off), []);
    }

    #[test]
    fn balance_assertions_once_or_within_days() {
        let text = "option \"operating_currency\" \"EUR\"\n\
            2024-01-01 open Assets:Cash\n2024-01-01 open Assets:Card\n2024-01-01 open Equity:E\n\
            2024-02-01 * \"in\"\n  Assets:Cash  5 EUR\n  Assets:Card  1 EUR\n  Equity:E\n\
            2024-02-02 balance Assets:Cash  5 EUR\n\
            2024-05-01 * \"more\"\n  Assets:Cash  1 EUR\n  Equity:E\n";
        // Card has none; Cash has one, 89 days before its last posting
        assert_eq!(found(text), [(3, "L002")]);
        assert_eq!(
            found(&with("\"balance-assertions\" \"90\"", text)),
            [(4, "L002")]
        );
        assert_eq!(
            found(&with("\"balance-assertions\" \"89\"", text)),
            [(4, "L002")]
        );
        assert_eq!(
            found(&with("\"balance-assertions\" \"88\"", text)),
            [(3, "L002"), (4, "L002")]
        );
        assert_eq!(found(&with("\"balance-assertions\" \"off\"", text)), []); // an account without an Open is validation's error, not lint's
        let unopened = "option \"operating_currency\" \"EUR\"\n2024-01-01 open Equity:E\n\
            2024-02-01 * \"in\"\n  Assets:Nowhere  5 EUR\n  Equity:E\n";
        assert_eq!(found(unopened), []);
    }

    #[test]
    fn stale_prices_of_what_is_held() {
        let text = "option \"operating_currency\" \"EUR\"\n\
            2024-01-01 open Assets:Broker\n2024-01-01 open Equity:E\n\
            2024-01-01 commodity KITE\n2024-01-01 commodity GONE\n\
            2024-02-01 * \"buy\"\n  Assets:Broker  2 KITE {10 EUR}\n  Assets:Broker  1 GONE {1 EUR}\n  Equity:E\n\
            2024-03-01 * \"sell\"\n  Assets:Broker  -1 GONE {1 EUR}\n  Equity:E\n\
            2024-03-02 balance Assets:Broker  2 KITE\n\
            2024-05-31 price KITE 11 EUR\n";
        // KITE's price is 30 days old: fresh; GONE isn't held any more
        assert_eq!(found(text), []);
        assert_eq!(
            found(&with("\"stale-prices\" \"29\"", text)),
            [(15, "L003")]
        );
        let unpriced = text.replace("2024-05-31 price KITE 11 EUR\n", "");
        assert_eq!(found(&unpriced), [(4, "L003")]);
        assert_eq!(found(&with("\"stale-prices\" \"off\"", &unpriced)), []);
        // a price after today doesn't count
        let later = text.replace("2024-05-31", "2024-07-01");
        assert_eq!(found(&later), [(4, "L003")]);
    }

    #[test]
    fn unused_accounts_are_open_and_named_nowhere() {
        let text = format!(
            "{CLEAN}2024-01-01 open Assets:Spare\n2024-01-01 open Assets:Closed\n2024-04-01 close Assets:Closed\n\
            2024-01-01 open Assets:Noted\n2024-04-01 note Assets:Noted \"kept\"\n"
        );
        assert_eq!(found(&text), [(8, "L004")]);
        assert_eq!(found(&with("\"unused-accounts\" \"off\"", &text)), []);
    }

    #[test]
    fn options_it_cannot_read_are_findings() {
        let bad = with("\"no-such-rule\" \"on\"", CLEAN);
        assert_eq!(found(&bad), [(1, "L000")]);
        assert_eq!(
            found(&with("\"stale-prices\" \"soon\"", CLEAN)),
            [(1, "L000")]
        );
        assert_eq!(
            found(&with("\"account-names\" \"(\"", CLEAN)),
            [(1, "L000")]
        );
        assert_eq!(found(&with("\"unused-accounts\"", CLEAN)), [(1, "L000")]);
        // a value it can't read leaves the rule as it was: still on
        let spare = format!("{CLEAN}2024-01-01 open Assets:Spare\n");
        assert_eq!(
            found(&with("\"unused-accounts\" \"maybe\"", &spare)),
            [(1, "L000"), (9, "L004")]
        );
    }
}
