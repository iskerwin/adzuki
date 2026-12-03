//! What the last load knows by name: accounts, payees, currencies, tags and links for completion, and where each
//! account is opened and each currency declared. Built once per load, so a request only looks it up.

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;

use adzuki_core::data::{Kind, Maybe};
use adzuki_engine::Parsed;

/// A place in a file: its path and bytes.
pub type At = (String, Range<usize>);

#[derive(Default)]
pub struct Index {
    pub accounts: Vec<String>,
    /// Most used first.
    pub payees: Vec<String>,
    pub currencies: Vec<String>,
    pub tags: Vec<String>,
    pub links: Vec<String>,
    /// Each account's `open`.
    pub opens: HashMap<String, At>,
    /// Each currency's `commodity`.
    pub commodities: HashMap<String, At>,
    /// How often each payee, currency, tag and link is written (a declared currency counts twice): one written once
    /// and equal to the text being typed is that text, not a name to offer.
    pub uses: HashMap<String, usize>,
}

impl Index {
    /// Whether `name`, equal to what is typed, is only the text being typed.
    pub fn only_typed(&self, name: &str, typed: &str) -> bool {
        name == typed && self.uses.get(name).copied().unwrap_or(0) <= 1
    }
}

impl Index {
    pub fn new(ledger: &Parsed) -> Self {
        let mut accounts = BTreeMap::new();
        let mut payees: HashMap<&str, usize> = HashMap::new();
        let mut currencies = BTreeMap::new();
        let mut tags = BTreeMap::new();
        let mut links = BTreeMap::new();
        let mut opens = HashMap::new();
        let mut commodities = HashMap::new();
        let mut uses: HashMap<String, usize> = HashMap::new();
        let mut used = |n: &str, by: usize| *uses.entry(n.to_owned()).or_default() += by;
        for d in &ledger.directives {
            let at = || (d.meta.file.to_string(), d.span.range());
            match &d.kind {
                Kind::Open {
                    account,
                    currencies: cs,
                    ..
                } => {
                    accounts.insert(account.clone(), ());
                    opens.entry(account.clone()).or_insert_with(at);
                    for c in cs.iter().flatten() {
                        currencies.insert(c.clone(), ());
                        used(c, 2);
                    }
                }
                Kind::Commodity { currency } => {
                    currencies.insert(currency.clone(), ());
                    used(currency, 2);
                    commodities.entry(currency.clone()).or_insert_with(at);
                }
                Kind::Transaction {
                    payee,
                    tags: ts,
                    links: ls,
                    postings,
                    ..
                } => {
                    if let Some(p) = payee.as_deref().filter(|p| !p.is_empty()) {
                        *payees.entry(p).or_default() += 1;
                        used(p, 1);
                    }
                    for t in ts {
                        tags.insert(t.clone(), ());
                        used(t, 1);
                    }
                    for l in ls {
                        links.insert(l.clone(), ());
                        used(l, 1);
                    }
                    for p in postings {
                        if let Some(u) = &p.units
                            && let Maybe::Some(c) = &u.currency
                        {
                            currencies.insert(c.clone(), ());
                            used(c, 1);
                        }
                    }
                }
                _ => {}
            }
        }
        let mut payees: Vec<(&str, usize)> = payees.into_iter().collect();
        payees.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        Self {
            accounts: accounts.into_keys().collect(),
            payees: payees.into_iter().map(|(p, _)| p.to_owned()).collect(),
            currencies: currencies.into_keys().collect(),
            tags: tags.into_keys().collect(),
            links: links.into_keys().collect(),
            opens,
            commodities,
            uses,
        }
    }
}

/// What the text before the cursor is completing, and the bytes (of the line) it replaces.
#[derive(Debug, PartialEq, Eq)]
pub enum Context {
    Account(String),
    Payee(String),
    Currency(String),
    Tag(String),
    Link(String),
}

/// The completion context of `before`, the line up to the cursor; `None` where nothing is completed. Returns it
/// with the byte where the replaced text starts.
pub fn context(before: &str) -> Option<(Context, usize)> {
    // inside a string: the payee when it is a transaction's first one
    let quotes: Vec<usize> = before
        .char_indices()
        .filter(|&(i, c)| c == '"' && !before[..i].ends_with('\\'))
        .map(|(i, _)| i)
        .collect();
    if quotes.len() % 2 == 1 {
        let open = *quotes.last().expect("odd");
        let head: Vec<&str> = before[..open].split_whitespace().collect();
        let dated = head
            .first()
            .is_some_and(|w| adzuki_syntax::leading_date(w).is_some());
        let flag = head
            .get(1)
            .is_some_and(|w| *w == "txn" || (w.chars().count() == 1 && !w.starts_with('"')));
        return (dated && flag && quotes.len() == 1 && head.len() == 2)
            .then(|| (Context::Payee(before[open + 1..].to_owned()), open));
    }
    let start = before
        .char_indices()
        .rev()
        .find(|&(_, c)| c.is_whitespace() || c == '"' || c == '{' || c == '@' || c == ',')
        .map_or(0, |(i, c)| i + c.len_utf8());
    let word = &before[start..];
    let rest = &before[..start];
    if let Some(t) = word.strip_prefix('#') {
        return Some((Context::Tag(t.to_owned()), start));
    }
    if let Some(l) = word.strip_prefix('^') {
        return Some((Context::Link(l.to_owned()), start));
    }
    if !word.chars().next().is_some_and(char::is_alphabetic) && !word.is_empty() {
        return None;
    }
    let previous = rest
        .split_whitespace()
        .last()
        .unwrap_or("")
        .trim_start_matches(['{', '@']);
    let numeric = |w: &str| {
        !w.is_empty()
            && w.trim_start_matches(['-', '+'])
                .chars()
                .all(|c| c.is_ascii_digit() || c == '.' || c == ',')
            && w.chars().any(|c| c.is_ascii_digit())
    };
    let words: Vec<&str> = rest.split_whitespace().collect();
    let directive = words.get(1).copied().unwrap_or("");
    if numeric(previous)
        || rest.ends_with('{')
        || rest.ends_with('@')
        || matches!(directive, "commodity" | "price") && words.len() <= 2
    {
        return (!word.is_empty() || numeric(previous))
            .then(|| (Context::Currency(word.to_owned()), start));
    }
    // a posting's account, or a directive's
    let posting = rest.starts_with([' ', '\t']) && words.is_empty();
    let takes_account = matches!(
        directive,
        "open" | "close" | "balance" | "pad" | "note" | "document"
    ) && words.len() == 2
        || directive == "pad" && words.len() == 3;
    (posting || takes_account).then(|| (Context::Account(word.to_owned()), start))
}

/// Whether `name` is what `typed` abbreviates: a prefix of it, ignoring case, or (with colons) each component's
/// prefix in turn (`Ex:Fo` for `Expenses:Food`).
pub fn abbreviates(typed: &str, name: &str) -> bool {
    let lower = |s: &str| s.to_lowercase();
    if lower(name).starts_with(&lower(typed)) {
        return true;
    }
    let (t, n): (Vec<&str>, Vec<&str>) = (typed.split(':').collect(), name.split(':').collect());
    t.len() <= n.len()
        && t.iter()
            .zip(&n)
            .all(|(a, b)| lower(b).starts_with(&lower(a)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contexts() {
        use Context::*;
        let c = |s: &str| context(s).map(|(c, _)| c);
        assert_eq!(c("  Expenses:Fo"), Some(Account("Expenses:Fo".into())));
        assert_eq!(c("  "), Some(Account(String::new())));
        assert_eq!(c("2024-01-01 open Ass"), Some(Account("Ass".into())));
        assert_eq!(
            c("2024-01-01 pad Assets:Cash Equ"),
            Some(Account("Equ".into()))
        );
        assert_eq!(c("  Expenses:Food  12.50 CN"), Some(Currency("CN".into())));
        assert_eq!(c("  Expenses:Food  12.50 "), Some(Currency(String::new())));
        assert_eq!(
            c("  Assets:Broker  1 KITE {10 C"),
            Some(Currency("C".into()))
        );
        assert_eq!(c("2024-01-01 price KI"), Some(Currency("KI".into())));
        assert_eq!(c("2024-01-02 * \"Caf"), Some(Payee("Caf".into())));
        assert_eq!(c("2024-01-02 ! \""), Some(Payee(String::new())));
        assert_eq!(c("2024-01-02 * \"午"), Some(Payee("午".into())));
        assert_eq!(c("2024-01-02 * \"Cafe\" \"Lun"), None, "the narration");
        assert_eq!(c("2024-01-02 * \"Cafe\" #tr"), Some(Tag("tr".into())));
        assert_eq!(c("2024-01-02 * \"Cafe\" ^inv"), Some(Link("inv".into())));
        assert_eq!(c("; a comment Ass"), None);
        assert_eq!(c("2024-01-02 * \"Cafe\" Ass"), None);
        let (_, at) = context("  Expenses:Food  12.50 CN").unwrap();
        assert_eq!(at, "  Expenses:Food  12.50 ".len());
    }

    #[test]
    fn abbreviations() {
        assert!(abbreviates("exp", "Expenses:Food"));
        assert!(abbreviates("Ex:Fo", "Expenses:Food"));
        assert!(abbreviates("", "Assets"));
        assert!(!abbreviates("Ex:Fo:Lu", "Expenses:Food"));
        assert!(!abbreviates("Food", "Expenses:Food"));
    }
}
