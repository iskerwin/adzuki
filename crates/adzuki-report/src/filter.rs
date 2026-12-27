//! Fava's account and advanced filters (`fava.core.filters`, `fava.core.filter_parser`): which entries a report
//! reads. Differences from Fava are deviation 32.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::fmt;
use std::sync::Arc;

use adzuki_core::Decimal;
use adzuki_core::data::{
    Amount, Cost, Directive, Kind, Maybe, Meta, MetaValue, Posting, PostingCost,
};
use adzuki_core::pystr::{decimal_digit, is_space, strip};
use regex::{Regex, RegexBuilder};

use crate::journal::accounts;
use crate::search::Search;

/// The entries a report reads: those with a matching account, and of them those the advanced filter keeps.
#[derive(Default)]
pub struct Filters {
    account: Option<Match>,
    advanced: Option<Expr>,
    search: Search,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FilterError {
    /// The advanced filter has this where it can't be.
    Unexpected(String),
    /// The advanced filter ends before it is complete.
    End,
    /// An account filter that isn't a regular expression, or either filter's with lookaround or a backreference.
    Pattern(String),
}

impl fmt::Display for FilterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unexpected(t) => write!(f, "unexpected `{t}` in the filter"),
            Self::End => write!(f, "the filter ends too early"),
            Self::Pattern(p) => write!(f, "`{p}` can't be read as a regular expression"),
        }
    }
}

impl std::error::Error for FilterError {}

impl Filters {
    /// Empty or missing text filters nothing.
    pub fn new(account: Option<&str>, advanced: Option<&str>) -> Result<Self, FilterError> {
        let account = match account.filter(|a| !a.is_empty()) {
            None => None,
            Some(a) => Some(match Match::new(a)? {
                // Fava fails on these
                Match::Exactly(_) => return Err(FilterError::Pattern(a.to_owned())),
                m => m,
            }),
        };
        let advanced = match advanced.map(strip).filter(|a| !a.is_empty()) {
            None => None,
            Some(a) => Some(parse(a)?),
        };
        Ok(Self {
            account,
            advanced,
            search: Search::default(),
        })
    }

    /// And of those, the transactions a search finds.
    #[must_use]
    pub fn with_search(mut self, search: Search) -> Self {
        self.search = search;
        self
    }

    pub fn is_empty(&self) -> bool {
        self.account.is_none() && self.advanced.is_none() && self.search.is_empty()
    }

    pub fn apply(&self, entries: &[Arc<Directive>]) -> Vec<Arc<Directive>> {
        entries.iter().filter(|d| self.keeps(d)).cloned().collect()
    }

    fn keeps(&self, d: &Directive) -> bool {
        // Fava also asks whether the value is one of the account's components; the search finds those too
        self.account.as_ref().is_none_or(|m| match &d.kind {
            Kind::Transaction { postings, .. } => postings.iter().any(|p| m.is(&p.account)),
            _ => accounts(d).into_iter().any(|a| m.is(a)),
        }) && self
            .advanced
            .as_ref()
            .is_none_or(|e| e.keeps(&Item::Entry(d)))
            && self.search.keeps(d)
    }
}

/// A search for a regular expression, any case; text that isn't one is compared whole.
enum Match {
    Search(Regex),
    Exactly(String),
}

impl Match {
    fn new(s: &str) -> Result<Self, FilterError> {
        match RegexBuilder::new(s).case_insensitive(true).build() {
            Ok(r) => Ok(Self::Search(r)),
            Err(_) if python_only(s) => Err(FilterError::Pattern(s.to_owned())),
            Err(_) => Ok(Self::Exactly(s.to_owned())),
        }
    }

    fn is(&self, s: &str) -> bool {
        match self {
            Self::Search(r) => r.is_match(s),
            Self::Exactly(e) => e == s,
        }
    }
}

/// Whether the pattern has lookaround or a backreference, which Python reads and Rust's `regex` doesn't.
fn python_only(s: &str) -> bool {
    let mut escaped = false;
    for (i, c) in s.char_indices() {
        if escaped {
            if ('1'..='9').contains(&c) {
                return true;
            }
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if ["(?=", "(?!", "(?<=", "(?<!", "(?P="]
            .iter()
            .any(|p| s[i..].starts_with(p))
        {
            return true;
        }
    }
    false
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Lt,
    Le,
    Eq,
    Ge,
    Gt,
}

/// `>= 100`: an amount's number, without its sign.
struct MatchAmount(Op, Decimal);

impl MatchAmount {
    fn is(&self, number: Option<Decimal>) -> bool {
        let Some(n) = number else { return false };
        let o = n.abs().cmp_value(self.1);
        match self.0 {
            Op::Lt => o == Ordering::Less,
            Op::Le => o != Ordering::Greater,
            Op::Eq => o == Ordering::Equal,
            Op::Ge => o != Ordering::Less,
            Op::Gt => o == Ordering::Greater,
        }
    }
}

enum Expr {
    Or(Vec<Expr>),
    And(Vec<Expr>),
    Not(Box<Expr>),
    Tag(String),
    Link(String),
    /// Narration, payee or comment.
    Text(Match),
    /// An attribute's or metadata value's text.
    Key(String, Match),
    KeyAmount(String, MatchAmount),
    /// A posting's units; of an entry, any posting's.
    Units(MatchAmount),
    All(Box<Expr>),
    Any(Box<Expr>),
}

#[derive(Clone, Copy)]
enum Item<'a> {
    Entry(&'a Directive),
    Posting(&'a Posting),
}

/// What a key names.
enum Field<'a> {
    /// Texts, any of which may match; an empty value is the empty text.
    Texts(Vec<Cow<'a, str>>),
    Amount(Option<Decimal>, String),
    Missing,
}

impl Expr {
    fn keeps(&self, item: &Item) -> bool {
        match self {
            Self::Or(v) => v.iter().any(|e| e.keeps(item)),
            Self::And(v) => v.iter().all(|e| e.keeps(item)),
            Self::Not(e) => !e.keeps(item),
            Self::Tag(t) => labels(item).is_some_and(|(tags, _)| tags.contains(t)),
            Self::Link(l) => labels(item).is_some_and(|(_, links)| links.contains(l)),
            Self::Text(m) => {
                let Item::Entry(d) = item else { return false };
                match &d.kind {
                    Kind::Transaction {
                        payee, narration, ..
                    } => [Some(narration), payee.as_ref()]
                        .into_iter()
                        .flatten()
                        .any(|s| !s.is_empty() && m.is(s)),
                    Kind::Note { comment, .. } => !comment.is_empty() && m.is(comment),
                    _ => false,
                }
            }
            Self::Key(k, m) => match field(item, k) {
                Field::Texts(v) => v.iter().any(|s| m.is(s)),
                Field::Amount(_, s) => m.is(&s),
                Field::Missing => false,
            },
            Self::KeyAmount(k, m) => match field(item, k) {
                Field::Amount(n, _) => m.is(n),
                _ => false,
            },
            Self::Units(m) => match item {
                Item::Posting(p) => m.is(p.units.as_ref().and_then(number)),
                Item::Entry(_) => postings(item)
                    .iter()
                    .any(|p| m.is(p.units.as_ref().and_then(number))),
            },
            Self::All(e) => postings(item).iter().all(|p| e.keeps(&Item::Posting(p))),
            Self::Any(e) => postings(item).iter().any(|p| e.keeps(&Item::Posting(p))),
        }
    }
}

type Labels = std::collections::BTreeSet<String>;

fn labels<'a>(item: &Item<'a>) -> Option<(&'a Labels, &'a Labels)> {
    let Item::Entry(d) = item else { return None };
    match &d.kind {
        Kind::Transaction { tags, links, .. }
        | Kind::Note { tags, links, .. }
        | Kind::Document { tags, links, .. } => Some((tags, links)),
        _ => None,
    }
}

fn postings<'a>(item: &Item<'a>) -> &'a [Posting] {
    match item {
        Item::Entry(Directive {
            kind: Kind::Transaction { postings, .. },
            ..
        }) => postings,
        _ => &[],
    }
}

fn number(a: &Amount) -> Option<Decimal> {
    a.number.as_option().copied()
}

fn amount_text(a: &Amount) -> String {
    let currency = a.currency.as_option().map_or("", String::as_str);
    number(a).map_or(String::new(), |n| format!("{} {currency}", n.to_fixed()))
}

fn text(s: &str) -> Field<'_> {
    Field::Texts(vec![Cow::Borrowed(s)])
}

fn owned<'a>(s: String) -> Field<'a> {
    Field::Texts(vec![Cow::Owned(s)])
}

/// An attribute that is an amount; a missing or zero one is false in Python, so Fava reads it as an empty text.
fn amount<'a>(a: Option<&Amount>) -> Field<'a> {
    match a {
        Some(a) if number(a).is_some_and(|n| !n.is_zero()) => {
            Field::Amount(number(a), amount_text(a))
        }
        _ => text(""),
    }
}

/// A lot's cost as a ledger writes it, without the braces.
fn cost<'a>(c: &Cost) -> Field<'a> {
    let mut s = format!("{} {}", c.number.to_fixed(), c.currency);
    if let Some(d) = c.date {
        s += &format!(", {d}");
    }
    if let Some(l) = &c.label {
        s += &format!(", \"{l}\"");
    }
    Field::Amount(Some(c.number), s)
}

/// Any of several texts; none of them is an empty text.
fn any<'a>(v: impl IntoIterator<Item = &'a String>) -> Field<'a> {
    let mut v: Vec<Cow<str>> = v.into_iter().map(|s| Cow::Borrowed(s.as_str())).collect();
    if v.is_empty() {
        v.push("".into());
    }
    Field::Texts(v)
}

/// The attribute `key` names, else the metadata.
fn field<'a>(item: &Item<'a>, key: &str) -> Field<'a> {
    let (attribute, meta) = match *item {
        Item::Entry(d) => (entry_attribute(d, key), Some(&d.meta)),
        Item::Posting(p) => (posting_attribute(p, key), p.meta.as_ref()),
    };
    attribute
        .or_else(|| meta.and_then(|m| metadata(m, key)))
        .unwrap_or(Field::Missing)
}

fn posting_attribute<'a>(p: &'a Posting, key: &str) -> Option<Field<'a>> {
    Some(match key {
        "account" => text(&p.account),
        "units" => amount(p.units.as_ref()),
        "price" => amount(p.price.as_ref()),
        "cost" => match &p.cost {
            Some(PostingCost::Cost(c)) => cost(c),
            _ => text(""),
        },
        "flag" => owned(p.flag.map(String::from).unwrap_or_default()),
        _ => return None,
    })
}

fn entry_attribute<'a>(d: &'a Directive, key: &str) -> Option<Field<'a>> {
    if key == "date" {
        return Some(owned(d.date.to_string()));
    }
    Some(match (&d.kind, key) {
        (
            Kind::Open { account, .. }
            | Kind::Close { account }
            | Kind::Pad { account, .. }
            | Kind::Balance { account, .. }
            | Kind::Note { account, .. }
            | Kind::Document { account, .. },
            "account",
        ) => text(account),
        (Kind::Open { currencies, .. }, "currencies") => any(currencies.iter().flatten()),
        (Kind::Open { booking, .. }, "booking") => {
            owned(booking.map_or(String::new(), |b| format!("Booking.{}", b.name())))
        }
        (Kind::Commodity { currency } | Kind::Price { currency, .. }, "currency") => text(currency),
        (Kind::Pad { source_account, .. }, "source_account") => text(source_account),
        (Kind::Balance { amount: a, .. } | Kind::Price { amount: a, .. }, "amount") => {
            amount(Some(a))
        }
        (Kind::Balance { tolerance, .. }, "tolerance") => owned(
            tolerance
                .filter(|t| !t.is_zero())
                .map_or(String::new(), |t| t.to_string()),
        ),
        (Kind::Balance { diff_amount, .. }, "diff_amount") => amount(diff_amount.as_ref()),
        (Kind::Transaction { flag, .. }, "flag") => owned(flag.to_string()),
        (Kind::Transaction { payee, .. }, "payee") => text(payee.as_deref().unwrap_or("")),
        (Kind::Transaction { narration, .. }, "narration") => text(narration),
        (
            Kind::Transaction { tags, .. } | Kind::Note { tags, .. } | Kind::Document { tags, .. },
            "tags",
        ) => any(tags),
        (
            Kind::Transaction { links, .. }
            | Kind::Note { links, .. }
            | Kind::Document { links, .. },
            "links",
        ) => any(links),
        (Kind::Note { comment, .. }, "comment") => text(comment),
        (Kind::Event { kind, .. } | Kind::Custom { kind, .. }, "type") => text(kind),
        (Kind::Event { description, .. }, "description") => text(description),
        (Kind::Query { name, .. }, "name") => text(name),
        (Kind::Query { query_string, .. }, "query_string") => text(query_string),
        (Kind::Document { filename, .. }, "filename") => text(filename),
        _ => return None,
    })
}

fn metadata<'a>(m: &'a Meta, key: &str) -> Option<Field<'a>> {
    Some(match (m.get(key), key) {
        (Some(MetaValue::Str(s) | MetaValue::Account(s)), _) => text(s),
        (Some(MetaValue::Number(n)), _) => owned(n.to_string()),
        (Some(MetaValue::Date(d)), _) => owned(d.to_string()),
        (Some(MetaValue::Bool(b)), _) => text(if *b { "True" } else { "False" }),
        (Some(MetaValue::Null), _) => text("None"),
        (Some(MetaValue::Amount(a)), _) => match a.number {
            Maybe::Some(n) => Field::Amount(Some(n), amount_text(a)),
            Maybe::Missing => return None,
        },
        (Some(MetaValue::Tolerances(_)), _) => return None,
        (None, "filename") => text(&m.file),
        (None, "lineno") => owned(m.line.to_string()),
        (None, _) => return None,
    })
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Link(String),
    Tag(String),
    All,
    Any,
    /// An attribute or metadata key: only before one of the operators.
    Key(String),
    Colon,
    Cmp(Op),
    Number(Decimal),
    Str(String),
    Dash,
    Comma,
    Open,
    Close,
}

/// Python's `\w`: a letter, digit or underscore.
fn word(c: char) -> bool {
    c == '_' || c.is_alphanumeric()
}

/// The text up to the first character `f` refuses.
fn take(s: &str, f: impl Fn(char) -> bool) -> &str {
    s.find(|c| !f(c)).map_or(s, |i| &s[..i])
}

/// The first token of `s` and its length; the kinds are tried in Fava's order.
fn token(s: &str) -> Option<(Token, usize)> {
    let label = |c: char| c.is_ascii_alphanumeric() || "-_/.".contains(c);
    let digit = |c: char| decimal_digit(c).is_some();
    let first = s.chars().next()?;
    if first == '^' || first == '#' {
        let t = take(&s[1..], label);
        if t.is_empty() {
            return None;
        }
        let token = if first == '^' {
            Token::Link
        } else {
            Token::Tag
        };
        return Some((token(t.to_owned()), 1 + t.len()));
    }
    for (text, token) in [("all(", Token::All), ("any(", Token::Any)] {
        if s.starts_with(text) {
            return Some((token, text.len()));
        }
    }
    if first.is_ascii_lowercase() {
        let key = take(s, |c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        let after = s[key.len()..].trim_start_matches(is_space);
        if key.len() >= 2 && after.starts_with([':', '=', '<', '>']) {
            return Some((Token::Key(key.to_owned()), key.len()));
        }
    }
    for (text, token) in [
        (":", Token::Colon),
        (">=", Token::Cmp(Op::Ge)),
        ("<=", Token::Cmp(Op::Le)),
        ("=", Token::Cmp(Op::Eq)),
        ("<", Token::Cmp(Op::Lt)),
        (">", Token::Cmp(Op::Gt)),
    ] {
        if s.starts_with(text) {
            return Some((token, text.len()));
        }
    }
    let whole = take(s, digit).len();
    let part = s[whole..]
        .strip_prefix('.')
        .map_or(0, |f| take(f, digit).len());
    let len = if part > 0 { whole + 1 + part } else { whole };
    if len > 0 {
        return Decimal::from_python_str(&s[..len]).map(|n| (Token::Number(n), len));
    }
    if word(first) {
        let t = take(s, |c| word(c) || c == '-');
        return Some((Token::Str(t.to_owned()), t.len()));
    }
    if first == '"' || first == '\'' {
        let end = s[1..].find(first)?;
        return Some((Token::Str(s[1..=end].to_owned()), end + 2));
    }
    let t = take(s, |c| !is_space(c) && !"-(),#^:=\"'".contains(c));
    if !t.is_empty() {
        return Some((Token::Str(t.to_owned()), t.len()));
    }
    let token = match first {
        '-' => Token::Dash,
        ',' => Token::Comma,
        '(' => Token::Open,
        ')' => Token::Close,
        _ => return None,
    };
    Some((token, 1))
}

/// The tokens with their text.
fn tokens(s: &str) -> Result<Vec<(Token, &str)>, FilterError> {
    let mut out = Vec::new();
    let mut rest = s.trim_start_matches(is_space);
    while let Some(first) = rest.chars().next() {
        let (t, len) = token(rest).ok_or_else(|| FilterError::Unexpected(first.to_string()))?;
        out.push((t, &rest[..len]));
        rest = rest[len..].trim_start_matches(is_space);
    }
    Ok(out)
}

struct Parser<'a> {
    tokens: Vec<(Token, &'a str)>,
    at: usize,
}

fn parse(s: &str) -> Result<Expr, FilterError> {
    let mut p = Parser {
        tokens: tokens(s)?,
        at: 0,
    };
    let e = p.or(false)?;
    match p.tokens.get(p.at) {
        Some((_, text)) => Err(FilterError::Unexpected((*text).to_owned())),
        None => Ok(e),
    }
}

fn one_or(mut v: Vec<Expr>, many: fn(Vec<Expr>) -> Expr) -> Expr {
    match v.pop() {
        Some(e) if v.is_empty() => e,
        last => {
            v.extend(last);
            many(v)
        }
    }
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at).map(|(t, _)| t)
    }

    /// The next token, and the error that it can't be here.
    fn next(&mut self) -> Result<(Token, FilterError), FilterError> {
        let (t, text) = self.tokens.get(self.at).ok_or(FilterError::End)?;
        self.at += 1;
        Ok((t.clone(), FilterError::Unexpected((*text).to_owned())))
    }

    fn or(&mut self, in_postings: bool) -> Result<Expr, FilterError> {
        let mut v = vec![self.and(in_postings)?];
        while self.peek() == Some(&Token::Comma) {
            self.at += 1;
            v.push(self.and(in_postings)?);
        }
        Ok(one_or(v, Expr::Or))
    }

    fn and(&mut self, in_postings: bool) -> Result<Expr, FilterError> {
        let mut v = vec![self.unary(in_postings)?];
        while let Some(t) = self.peek()
            && !matches!(
                t,
                Token::Colon | Token::Number(_) | Token::Comma | Token::Close
            )
        {
            v.push(self.unary(in_postings)?);
        }
        Ok(one_or(v, Expr::And))
    }

    fn unary(&mut self, in_postings: bool) -> Result<Expr, FilterError> {
        let mut not = false;
        while self.peek() == Some(&Token::Dash) {
            self.at += 1;
            not = !not;
        }
        let e = self.atom(in_postings)?;
        Ok(if not { Expr::Not(Box::new(e)) } else { e })
    }

    fn close(&mut self) -> Result<(), FilterError> {
        match self.next()? {
            (Token::Close, _) => Ok(()),
            (_, e) => Err(e),
        }
    }

    fn number(&mut self) -> Result<Decimal, FilterError> {
        match self.next()? {
            (Token::Number(n), _) => Ok(n),
            (_, e) => Err(e),
        }
    }

    fn atom(&mut self, in_postings: bool) -> Result<Expr, FilterError> {
        let (t, unexpected) = self.next()?;
        Ok(match t {
            Token::Open => {
                let e = self.or(in_postings)?;
                self.close()?;
                e
            }
            Token::Key(k) => match self.next()? {
                (Token::Colon, _) => match self.next()? {
                    (Token::Str(s), _) => Expr::Key(k, Match::new(&s)?),
                    (_, e) => return Err(e),
                },
                (Token::Cmp(op), _) => Expr::KeyAmount(k, MatchAmount(op, self.number()?)),
                (_, e) => return Err(e),
            },
            Token::Cmp(op) => Expr::Units(MatchAmount(op, self.number()?)),
            Token::All | Token::Any if !in_postings => {
                let e = Box::new(self.or(true)?);
                self.close()?;
                if t == Token::All {
                    Expr::All(e)
                } else {
                    Expr::Any(e)
                }
            }
            Token::Tag(s) if !in_postings => Expr::Tag(s),
            Token::Link(s) if !in_postings => Expr::Link(s),
            Token::Str(s) if !in_postings => Expr::Text(Match::new(&s)?),
            _ => return Err(unexpected),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::ledger;

    /// The narrations of the transactions the filters keep.
    fn kept(account: &str, advanced: &str) -> Result<Vec<String>, FilterError> {
        let l = ledger(
            "2020-01-01 open Assets:Bank\n2020-01-01 open Expenses:Food:Lunch\n2020-01-01 open Expenses:Rent\n\
             2020-02-01 * \"Cafe\" \"soup\" #work ^trip\n  project: \"alpha\"\n  Expenses:Food:Lunch  12 EUR\n  Assets:Bank\n\
             2020-03-01 ! \"rent\"\n  fee: 3 EUR\n  Expenses:Rent  900 EUR\n  Assets:Bank\n\
             2020-04-01 * \"Cafe\" \"tea\"\n  Expenses:Food:Lunch  4 EUR\n  Assets:Bank\n",
        );
        let f = Filters::new(Some(account), Some(advanced))?;
        Ok(f.apply(&l.directives)
            .iter()
            .filter_map(|d| match &d.kind {
                Kind::Transaction { narration, .. } => Some(narration.clone()),
                _ => None,
            })
            .collect())
    }

    #[test]
    fn each_kind_of_filter() {
        for (account, advanced, want) in [
            ("", "", &["soup", "rent", "tea"][..]),
            ("food", "", &["soup", "tea"]),
            ("^Expenses:Rent$", "", &["rent"]),
            ("", "#work", &["soup"]),
            ("", "^trip", &["soup"]),
            ("", "cafe", &["soup", "tea"]),
            ("", "cafe -#work", &["tea"]),
            ("", "#work, rent", &["soup", "rent"]),
            ("", "project:alpha", &["soup"]),
            ("", "flag:\"!\"", &["rent"]),
            ("", "fee = 3", &["rent"]),
            ("", "> 12", &["rent"]),
            ("", "all(account:\"Lunch|Bank\")", &["soup", "tea"]),
            ("", "any(account:Lunch < 10)", &["tea"]),
            ("food", "-(tea)", &["soup"]),
        ] {
            assert_eq!(
                kept(account, advanced).unwrap(),
                want,
                "{account} {advanced}"
            );
        }
    }

    #[test]
    fn what_cannot_be_read() {
        let bad = |t: &str| Err(FilterError::Unexpected(t.to_owned()));
        assert_eq!(kept("", "any(#work)"), bad("#work"));
        assert_eq!(kept("", "tea)"), bad(")"));
        assert_eq!(kept("", "12"), bad("12"));
        assert_eq!(kept("", "\"tea"), bad("\""));
        assert_eq!(kept("", "any(account:Bank"), Err(FilterError::End));
        for p in ["(", "(?=Food)"] {
            assert_eq!(kept(p, ""), Err(FilterError::Pattern(p.to_owned())));
        }
        // text that isn't a regular expression is compared whole, but lookaround isn't guessed at
        assert_eq!(kept("", "payee:\"Cafe(\"").unwrap(), [""; 0]);
        assert!(kept("", "payee:\"(?!Cafe)\"").is_err());
    }
}
