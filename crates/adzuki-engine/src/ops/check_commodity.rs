//! `beancount.plugins.check_commodity`: every currency used needs a
//! `commodity` directive.
//!
//! The optional configuration is a Python dict of regular expressions,
//! context to currency, for uses to ignore. Python `eval`s it; adzuki reads
//! only a dict literal of strings, and its regular expressions are Rust's
//! (docs/deviations.md).

use std::collections::{BTreeSet, HashSet};

use adzuki_core::data::{Directive, Error, ErrorKind, Kind, Meta, PostingCost};
use regex::Regex;

use super::{Context, Outcome};

const PRICE_CONTEXT: &str = "Price Directive Context";
const METADATA_CONTEXT: &str = "Metadata Value Context";

/// How Python's `eval` of the configuration ends.
#[derive(Debug, PartialEq, Eq)]
enum Config {
    Dict(Vec<(String, String)>),
    /// A value that isn't a dict.
    Other,
}

pub(super) fn validate_commodity_directives(
    entries: Vec<Directive>,
    _: &Context,
    config: Option<&str>,
) -> Outcome {
    let mut errors = Vec::new();
    let pairs = match config.filter(|c| !c.is_empty()) {
        None => Vec::new(),
        Some(text) => match parse_config(text) {
            Ok(Config::Dict(pairs)) => pairs,
            Ok(Config::Other) => {
                errors.push(Error {
                    kind: ErrorKind::ConfigError,
                    file: "<commodity_attr>".into(),
                    line: 0,
                    message: "Invalid configuration for check_commodity plugin; skipping.".into(),
                });
                return Ok((entries, errors));
            }
            Err(why) => return Err((entries, why)),
        },
    };
    let report = |errors: &mut Vec<Error>, message: String| {
        let meta = Meta::new("<check_commodity>", 0);
        errors.push(Error {
            kind: ErrorKind::CheckCommodityError,
            file: meta.file,
            line: meta.line,
            message,
        });
    };
    let mut ignore: Vec<(Regex, Regex)> = Vec::new();
    for (key, value) in &pairs {
        let mut kv = Vec::new();
        for pattern in [key, value] {
            // `re.match` anchors at the start only.
            match Regex::new(&format!("^(?:{pattern})")) {
                Ok(r) => kv.push(r),
                Err(_) => report(&mut errors, format!("Invalid regexp: '{value}' for {key}")),
            }
        }
        if let (Some(v), Some(k), None) = (kv.pop(), kv.pop(), kv.pop()) {
            ignore.push((k, v));
        }
    }

    let mut commodities: HashSet<&str> = HashSet::new();
    let mut occurrences: BTreeSet<(&str, &str)> = BTreeSet::new();
    for e in &entries {
        match &e.kind {
            Kind::Commodity { currency } => {
                commodities.insert(currency);
            }
            Kind::Open {
                account,
                currencies: Some(cs),
                ..
            } => {
                for c in cs {
                    occurrences.insert((account, c));
                }
            }
            Kind::Transaction { postings, .. } => {
                for p in postings {
                    if let Some(c) = p.units.as_ref().and_then(|u| u.currency.as_option()) {
                        occurrences.insert((&p.account, c));
                    }
                    let cost = match &p.cost {
                        Some(PostingCost::Cost(c)) => Some(c.currency.as_str()),
                        Some(PostingCost::Spec(c)) => c.currency.as_option().map(String::as_str),
                        None => None,
                    };
                    if let Some(c) = cost {
                        occurrences.insert((&p.account, c));
                    }
                    // `if price:` — a zero price is false.
                    if let Some(price) = &p.price
                        && !price.number.as_option().is_some_and(|n| n.is_zero())
                        && let Some(c) = price.currency.as_option()
                    {
                        occurrences.insert((&p.account, c));
                    }
                }
            }
            Kind::Balance {
                account, amount, ..
            } => {
                if let Some(c) = amount.currency.as_option() {
                    occurrences.insert((account, c));
                }
            }
            Kind::Price { currency, amount } => {
                occurrences.insert((PRICE_CONTEXT, currency));
                if let Some(c) = amount.currency.as_option() {
                    occurrences.insert((PRICE_CONTEXT, c));
                }
            }
            _ => {}
        }
    }

    let mut issued: HashSet<&str> = HashSet::new();
    let mut ignored: HashSet<&str> = HashSet::new();
    let mut anonymous: Vec<(&str, &str)> = Vec::new();
    for &(context, currency) in &occurrences {
        if context == PRICE_CONTEXT || context == METADATA_CONTEXT {
            anonymous.push((context, currency));
            continue;
        }
        if commodities.contains(currency) || issued.contains(currency) {
            continue;
        }
        if ignore
            .iter()
            .any(|(k, v)| k.is_match(context) && v.is_match(currency))
        {
            ignored.insert(currency);
            continue;
        }
        report(
            &mut errors,
            format!("Missing Commodity directive for '{currency}' in '{context}'"),
        );
        issued.insert(currency);
    }
    for (context, currency) in anonymous {
        if commodities.contains(currency) || issued.contains(currency) || ignored.contains(currency)
        {
            continue;
        }
        report(
            &mut errors,
            format!("Missing Commodity directive for '{currency}' in '{context}'"),
        );
    }
    Ok((entries, errors))
}

/// `eval(text, {}, {})` for the literals a configuration can be: a dict of
/// strings, or a string or number (not a dict). Anything else is reported
/// as Python reports an exception.
fn parse_config(text: &str) -> Result<Config, String> {
    let mut p = Lit {
        s: text.trim().as_bytes(),
        i: 0,
    };
    let v = p.value()?;
    p.ws();
    if p.i != p.s.len() {
        return Err(format!("adzuki reads only literal configurations: {text}"));
    }
    Ok(v)
}

struct Lit<'a> {
    s: &'a [u8],
    i: usize,
}

impl Lit<'_> {
    fn ws(&mut self) {
        while self.s.get(self.i).is_some_and(u8::is_ascii_whitespace) {
            self.i += 1;
        }
    }

    fn eat(&mut self, c: u8) -> bool {
        self.ws();
        if self.s.get(self.i) == Some(&c) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn value(&mut self) -> Result<Config, String> {
        self.ws();
        match self.s.get(self.i) {
            Some(b'{') => {
                self.i += 1;
                let mut pairs = Vec::new();
                loop {
                    if self.eat(b'}') {
                        return Ok(Config::Dict(pairs));
                    }
                    let k = self.string()?;
                    if !self.eat(b':') {
                        return Err("invalid dict literal".into());
                    }
                    let v = self.string()?;
                    pairs.push((k, v));
                    if !self.eat(b',') {
                        return if self.eat(b'}') {
                            Ok(Config::Dict(pairs))
                        } else {
                            Err("invalid dict literal".into())
                        };
                    }
                }
            }
            Some(b'\'' | b'"') => self.string().map(|_| Config::Other),
            Some(c) if c.is_ascii_digit() || *c == b'-' => {
                self.i += 1;
                while self
                    .s
                    .get(self.i)
                    .is_some_and(|c| c.is_ascii_digit() || *c == b'.')
                {
                    self.i += 1;
                }
                Ok(Config::Other)
            }
            _ => Err("adzuki reads only literal configurations".into()),
        }
    }

    /// A quoted string with the common escapes.
    fn string(&mut self) -> Result<String, String> {
        self.ws();
        let Some(&q) = self.s.get(self.i).filter(|c| **c == b'\'' || **c == b'"') else {
            return Err("expected a string".into());
        };
        self.i += 1;
        let mut out = Vec::new();
        loop {
            match self.s.get(self.i) {
                None | Some(b'\n') => return Err("unterminated string".into()),
                Some(&c) if c == q => {
                    self.i += 1;
                    return String::from_utf8(out).map_err(|e| e.to_string());
                }
                Some(b'\\') => {
                    let c = *self.s.get(self.i + 1).ok_or("unterminated string")?;
                    match c {
                        b'n' => out.push(b'\n'),
                        b't' => out.push(b'\t'),
                        b'\\' | b'\'' | b'"' => out.push(c),
                        // Python keeps unknown escapes, backslash included (`\.` in a regex).
                        _ => out.extend([b'\\', c]),
                    }
                    self.i += 2;
                }
                Some(&c) => {
                    out.push(c);
                    self.i += 1;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configurations() {
        assert_eq!(
            parse_config(r#"{'Assets:.*': 'USD', "Income\.x": "E.*",}"#),
            Ok(Config::Dict(vec![
                ("Assets:.*".into(), "USD".into()),
                (r"Income\.x".into(), "E.*".into())
            ]))
        );
        assert_eq!(parse_config("'x'"), Ok(Config::Other));
        assert_eq!(parse_config("42"), Ok(Config::Other));
        assert!(parse_config("{'a': 1}").is_err());
        assert!(parse_config("dict(a='b')").is_err());
    }
}
