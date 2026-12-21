//! Rules: what the statement doesn't say, set from what it does. Each `[[rule]]` in the import configuration has a
//! `when` (all of its conditions must hold) and a `set`; an entry takes the first rule whose `when` it meets, in the
//! order the file gives them, and no other. A rule with an empty `when` meets every entry, so one placed last is the
//! fallback.
//!
//! ```toml
//! [[rule]]
//! importer = "bank"                      # only this importer's entries; unset, every importer's
//! when = { narration = "(?i)coffee|cafe", min = "-50", max = "0" }
//! set = { payee = "Corner Cafe", account = "Expenses:Food:Coffee", tags = ["coffee"] }
//! ```
//!
//! `when`: `narration` and `payee` are regular expressions found anywhere in the text (an entry with no payee is
//! matched as an empty one); `account` and `currency` equal the statement's posting's; `min` and `max` bound its
//! number, both included. `set`: `payee`, `narration` and `flag` replace the entry's; `account` adds the other
//! posting, its amount left for Beancount to fill in, so the entry balances (unless the entry has its other posting
//! already: a transfer joined, a QIF category); `tags` and `links` are added.
//!
//! beangulp has no rules; they run after duplicates are marked, as a beangulp hook would, so the marking stays the
//! one beangulp makes (an entry's other account would otherwise change which ledger entries it is like).

use adzuki_core::Decimal;
use adzuki_core::data::{Directive, Kind, Posting};
use serde::Deserialize;

use crate::Extracted;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub importer: Option<String>,
    #[serde(default)]
    pub when: When,
    pub set: Set,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct When {
    pub narration: Option<String>,
    pub payee: Option<String>,
    pub account: Option<String>,
    pub currency: Option<String>,
    pub min: Option<String>,
    pub max: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Set {
    pub payee: Option<String>,
    pub narration: Option<String>,
    pub flag: Option<char>,
    pub account: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub links: Vec<String>,
}

/// A rule ready to match: its expressions compiled, its bounds read.
pub struct Compiled<'a> {
    rule: &'a Rule,
    narration: Option<regex::Regex>,
    payee: Option<regex::Regex>,
    min: Option<Decimal>,
    max: Option<Decimal>,
}

/// The rules compiled, in order; an error names the rule (counted from 1) and what is wrong with it.
pub fn compile<'a>(rules: &'a [Rule], importers: &[String]) -> Result<Vec<Compiled<'a>>, String> {
    rules
        .iter()
        .enumerate()
        .map(|(n, rule)| {
            let at = |e: String| format!("rule {}: {e}", n + 1);
            if let Some(i) = &rule.importer
                && !importers.contains(i)
            {
                return Err(at(format!("no importer is named {i:?}")));
            }
            let re = |p: &Option<String>| {
                p.as_deref()
                    .map(regex::Regex::new)
                    .transpose()
                    .map_err(|e| at(e.to_string()))
            };
            let number = |s: &Option<String>| {
                s.as_deref()
                    .map(|s| {
                        Decimal::from_python_str(s).ok_or_else(|| at(format!("not a number: {s:?}")))
                    })
                    .transpose()
            };
            let s = &rule.set;
            if s.payee.is_none()
                && s.narration.is_none()
                && s.flag.is_none()
                && s.account.is_none()
                && s.tags.is_empty()
                && s.links.is_empty()
            {
                return Err(at("`set` sets nothing".into()));
            }
            let compiled = Compiled {
                rule,
                narration: re(&rule.when.narration)?,
                payee: re(&rule.when.payee)?,
                min: number(&rule.when.min)?,
                max: number(&rule.when.max)?,
            };
            // what `set` writes must be text Beancount reads: tried on a sample entry
            let mut sample = sample();
            compiled.apply(&mut sample);
            crate::csv::readable(sample).map_err(|_| {
                at("`set` makes an entry Beancount can't read (an account, tag, link or flag isn't valid)".into())
            })?;
            Ok(compiled)
        })
        .collect()
}

fn sample() -> Directive {
    use adzuki_core::data::{Amount, Meta};
    use adzuki_core::{Date, FileId, Span};
    let nowhere = Span::new(FileId(u32::MAX), 0, 0);
    Directive {
        date: Date::new(2000, 1, 1).expect("a date"),
        meta: Meta::new(std::sync::Arc::from(""), 1),
        kind: Kind::Transaction {
            flag: '*',
            payee: None,
            narration: String::new(),
            tags: Default::default(),
            links: Default::default(),
            postings: vec![Posting {
                account: "Assets:Sample".into(),
                units: Some(Amount::new(Decimal::new(false, 1, 0), "EUR")),
                cost: None,
                price: None,
                flag: None,
                meta: None,
                span: nowhere,
            }],
        },
        span: nowhere,
    }
}

impl Compiled<'_> {
    /// Whether the entry, read by `importer`, meets this rule's `when`. Only a transaction can.
    pub fn matches(&self, importer: &str, d: &Directive) -> bool {
        let Kind::Transaction {
            payee,
            narration,
            postings,
            ..
        } = &d.kind
        else {
            return false;
        };
        let w = &self.rule.when;
        if self.rule.importer.as_deref().is_some_and(|i| i != importer) {
            return false;
        }
        if self
            .narration
            .as_ref()
            .is_some_and(|r| !r.is_match(narration))
        {
            return false;
        }
        if self
            .payee
            .as_ref()
            .is_some_and(|r| !r.is_match(payee.as_deref().unwrap_or("")))
        {
            return false;
        }
        // the statement's own posting: the first
        let Some(p) = postings.first() else {
            return false;
        };
        if w.account.as_ref().is_some_and(|a| *a != p.account) {
            return false;
        }
        let units = p.units.as_ref();
        let currency = units.and_then(|u| u.currency.as_option());
        if w.currency.as_ref().is_some_and(|c| Some(c) != currency) {
            return false;
        }
        if self.min.is_some() || self.max.is_some() {
            let Some(n) = units.and_then(|u| u.number.as_option()) else {
                return false;
            };
            if self.min.is_some_and(|m| n.cmp_value(m).is_lt())
                || self.max.is_some_and(|m| n.cmp_value(m).is_gt())
            {
                return false;
            }
        }
        true
    }

    /// The entry with this rule's `set` applied.
    pub fn apply(&self, d: &mut Directive) {
        let Kind::Transaction {
            flag,
            payee,
            narration,
            tags,
            links,
            postings,
        } = &mut d.kind
        else {
            return;
        };
        let s = &self.rule.set;
        if let Some(p) = &s.payee {
            *payee = Some(p.clone());
        }
        if let Some(n) = &s.narration {
            narration.clone_from(n);
        }
        if let Some(f) = s.flag {
            *flag = f;
        }
        tags.extend(s.tags.iter().cloned());
        links.extend(s.links.iter().cloned());
        // an entry that already has its other posting (a transfer joined, a QIF category) keeps it
        if let Some(account) = &s.account
            && postings.len() == 1
            && let Some(first) = postings.first()
        {
            let span = first.span;
            postings.push(Posting {
                account: account.clone(),
                units: None,
                cost: None,
                price: None,
                flag: None,
                meta: None,
                span,
            });
        }
    }
}

/// Each transaction given its first matching rule; `importer_of` names the importer that read a statement's path.
pub fn apply(
    rules: &[Compiled],
    extracted: &mut [Extracted],
    importer_of: impl Fn(&str) -> String,
) {
    for x in extracted {
        let importer = importer_of(&x.path);
        for (e, _) in &mut x.entries {
            if let Some(r) = rules.iter().find(|r| r.matches(&importer, e)) {
                r.apply(e);
            }
        }
    }
}
