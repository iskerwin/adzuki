//! A fully loaded ledger, as Ledger X reads it: every directive after booking,
//! plugins and validation, with where its text is, and every error.
//!
//! Numbers are decimal strings as Python's `str(Decimal)` writes them; dates
//! are `YYYY-MM-DD`. Paths are those the app's `FileSource` was asked for.

use std::collections::HashMap;
use std::sync::Arc;

use adzuki_core::data::{self, Kind};
use adzuki_core::decimal;
use adzuki_core::{FileId, LineIndex, Span};
use adzuki_engine::{EntryId, Loaded, Parsed, SourceFile};
use adzuki_syntax::options::OptValue;

use crate::LedgerError;

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct Ledger {
    /// Every file read, in the order they were parsed (the root first).
    pub files: Vec<String>,
    /// In Beancount's order (`entry_sortkey`).
    pub directives: Vec<Directive>,
    pub errors: Vec<LedgerError>,
    /// Beancount's options after loading, by name.
    pub options: Vec<OptionEntry>,
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct OptionEntry {
    pub name: String,
    pub value: OptionValue,
}

#[derive(Clone, Debug, PartialEq, uniffi::Enum)]
pub enum OptionValue {
    Null,
    Bool {
        value: bool,
    },
    Int {
        value: i64,
    },
    Str {
        value: String,
    },
    Number {
        value: String,
    },
    List {
        items: Vec<OptionValue>,
    },
    /// `(name, value)` pairs in order: `inferred_tolerance_default` and the like.
    Pairs {
        items: Vec<OptionPair>,
    },
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct OptionPair {
    pub key: String,
    pub value: OptionValue,
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct Directive {
    pub date: String,
    /// The `filename` and `lineno` Beancount reports: where the directive
    /// starts, or what a plugin gave a directive it made.
    pub file: String,
    pub line: u32,
    /// The text the directive was parsed from; none for one a plugin made.
    pub source: Option<SourceRange>,
    /// User metadata, in order (no `filename` or `lineno`).
    pub meta: Vec<MetaEntry>,
    pub kind: DirectiveKind,
}

/// Where a directive's text is in its file.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct SourceRange {
    pub file: String,
    /// Byte offsets (UTF-8) of the text: from the date through the end of its
    /// last line, with that line's newline when it has one.
    pub start: u32,
    pub end: u32,
    /// 1-based lines of the first and the last byte.
    pub first_line: u32,
    pub last_line: u32,
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct MetaEntry {
    pub key: String,
    pub value: MetaValue,
}

#[derive(Clone, Debug, PartialEq, uniffi::Enum)]
pub enum MetaValue {
    /// Strings, currencies and tags.
    Str {
        value: String,
    },
    Account {
        value: String,
    },
    Number {
        value: String,
    },
    Date {
        value: String,
    },
    Bool {
        value: bool,
    },
    Null,
    Amount {
        value: Amount,
    },
    /// `__tolerances__`: per currency, then the default.
    Tolerances {
        per_currency: Vec<CurrencyNumber>,
        default: String,
    },
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct CurrencyNumber {
    pub currency: String,
    pub number: String,
}

/// Either part is none where Beancount has `MISSING` (only on directives that
/// failed to book).
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct Amount {
    pub number: Option<String>,
    pub currency: Option<String>,
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct Posting {
    pub account: String,
    pub units: Option<Amount>,
    pub cost: Option<PostingCost>,
    pub price: Option<Amount>,
    pub flag: Option<String>,
    /// None for a posting a plugin made without metadata.
    pub meta: Option<Vec<MetaEntry>>,
    /// 1-based line of the posting; 0 when it has none.
    pub line: u32,
}

#[derive(Clone, Debug, PartialEq, uniffi::Enum)]
pub enum PostingCost {
    /// A booked lot.
    Cost {
        number: String,
        currency: String,
        date: Option<String>,
        label: Option<String>,
    },
    /// As written, on a posting that failed to book.
    Spec {
        number_per: Option<String>,
        /// None when the spec has no total; `has_total` with none is `{# USD}`.
        number_total: Option<String>,
        has_total: bool,
        currency: Option<String>,
        date: Option<String>,
        label: Option<String>,
        merge: bool,
    },
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct CustomValue {
    pub value: MetaValue,
    /// Python's type: `str`, `Decimal`, `date`, `bool`, `Amount` or `account`.
    pub type_name: String,
}

#[derive(Clone, Debug, PartialEq, uniffi::Enum)]
pub enum DirectiveKind {
    Open {
        account: String,
        currencies: Option<Vec<String>>,
        booking: Option<String>,
    },
    Close {
        account: String,
    },
    Commodity {
        currency: String,
    },
    Pad {
        account: String,
        source_account: String,
    },
    Balance {
        account: String,
        amount: Amount,
        tolerance: Option<String>,
        /// How far off it was, when it failed.
        diff_amount: Option<Amount>,
    },
    Transaction {
        flag: String,
        payee: Option<String>,
        narration: String,
        tags: Vec<String>,
        links: Vec<String>,
        postings: Vec<Posting>,
    },
    Note {
        account: String,
        comment: String,
        tags: Vec<String>,
        links: Vec<String>,
    },
    Event {
        kind: String,
        description: String,
    },
    Query {
        name: String,
        query_string: String,
    },
    Price {
        currency: String,
        amount: Amount,
    },
    Document {
        account: String,
        filename: String,
        tags: Vec<String>,
        links: Vec<String>,
    },
    Custom {
        kind: String,
        values: Option<Vec<CustomValue>>,
    },
}

/// What the next load is converted and sent against: the last load's directives as converted and as the engine
/// gave them, the engine's id of each, and where its files' lines are.
pub(crate) struct Last {
    pub(crate) generation: u64,
    pub(crate) directives: Vec<Directive>,
    engine: Vec<Arc<data::Directive>>,
    ids: Vec<Option<EntryId>>,
    files: Files,
}

/// A load as the change from the last one: for each directive, the index of the last load's directive it equals,
/// if any; the directives themselves are in the [`Last`] made with it. The rest whole.
pub(crate) struct Delta {
    pub(crate) files: Vec<String>,
    pub(crate) same: Vec<Option<u32>>,
    pub(crate) errors: Vec<LedgerError>,
    pub(crate) options: Vec<OptionEntry>,
}

/// `loaded` converted, reusing the conversion of `last`'s directives that have not changed, and as a [`Delta`]
/// against it when `send_against` (the app holds it), with what the next load is taken against and the load itself.
///
/// Each directive is matched with the last load's directive with its id (a plugin's, with no id: the one in the
/// same place among those). It has not changed when the two are equal with decimals compared as written
/// ([`decimal::exactly`]: `001` and `1.0` are equal values written differently) and every place the conversion
/// reads (the directive's span and its postings') is in the same file at the same lines: [`directive`] then gives
/// the same result for both.
pub(crate) fn convert_delta(
    loaded: Loaded,
    last: Option<Last>,
    send_against: bool,
    generation: u64,
) -> (Delta, Last, Parsed) {
    let Loaded {
        ledger: parsed,
        ids,
    } = loaded;
    let files = Files::new(&parsed.files);
    let mut same = vec![None; parsed.directives.len()];
    let directives = match last {
        None => parsed
            .directives
            .iter()
            .map(|d| directive(d, &files))
            .collect(),
        Some(l) => {
            let by_id: rustc_hash::FxHashMap<EntryId, usize> = l
                .ids
                .iter()
                .enumerate()
                .filter_map(|(i, id)| id.map(|id| (id, i)))
                .collect();
            let mut made = l
                .ids
                .iter()
                .enumerate()
                .filter(|(_, id)| id.is_none())
                .map(|(i, _)| i);
            let mut old: Vec<Option<Directive>> = l.directives.into_iter().map(Some).collect();
            let unchanged = |j: usize, d: &Arc<data::Directive>| {
                (Arc::ptr_eq(&l.engine[j], d) || decimal::exactly(|| l.engine[j] == *d))
                    && spans(d).all(|s| l.files.place(s) == files.place(s))
            };
            parsed
                .directives
                .iter()
                .zip(&ids)
                .enumerate()
                .map(|(i, (d, id))| {
                    let j = match id {
                        Some(id) => by_id.get(id).copied(),
                        None => made.next(),
                    };
                    match j.filter(|&j| old[j].is_some() && unchanged(j, d)) {
                        Some(j) => {
                            if send_against {
                                same[i] = Some(u32::try_from(j).expect("fewer than 4G directives"));
                            }
                            old[j].take().expect("each directive matched once")
                        }
                        None => directive(d, &files),
                    }
                })
                .collect()
        }
    };
    let delta = Delta {
        files: parsed.files.iter().map(|f| f.path.clone()).collect(),
        same,
        errors: (parsed.errors.iter().cloned())
            .map(LedgerError::from)
            .collect(),
        options: options(&parsed.options),
    };
    let last = Last {
        generation,
        directives,
        // the entries are shared, not copied
        engine: parsed.directives.clone(),
        ids,
        files,
    };
    (delta, last, parsed)
}

/// every span [`directive`] reads a place from
fn spans(d: &data::Directive) -> impl Iterator<Item = Span> + '_ {
    let postings: &[data::Posting] = match &d.kind {
        Kind::Transaction { postings, .. } => postings,
        _ => &[],
    };
    std::iter::once(d.span).chain(postings.iter().map(|p| p.span))
}

pub(crate) fn convert(parsed: Parsed) -> Ledger {
    let files = Files::new(&parsed.files);
    Ledger {
        files: parsed.files.iter().map(|f| f.path.clone()).collect(),
        directives: parsed
            .directives
            .iter()
            .map(|d| directive(d, &files))
            .collect(),
        errors: parsed.errors.into_iter().map(LedgerError::from).collect(),
        options: options(&parsed.options),
    }
}

fn options(all: &adzuki_syntax::options::Options) -> Vec<OptionEntry> {
    all.iter()
        .map(|(name, v)| OptionEntry {
            name: name.to_owned(),
            value: option(v),
        })
        .collect()
}

struct Files {
    by_id: HashMap<FileId, (String, LineIndex)>,
}

impl Files {
    fn new(files: &[SourceFile]) -> Self {
        Self {
            by_id: files
                .iter()
                .map(|f| (f.id, (f.path.clone(), LineIndex::new(&f.text))))
                .collect(),
        }
    }

    /// The file and the first and last lines of a span that covers text; a plugin's directives have an empty one.
    fn place(&self, span: Span) -> Option<(&str, u32, u32)> {
        if span.end <= span.start {
            return None;
        }
        let (path, index) = self.by_id.get(&span.file)?;
        Some((
            path,
            index.line(span.start as usize),
            index.line(span.end as usize - 1),
        ))
    }

    fn range(&self, span: Span) -> Option<SourceRange> {
        let (path, first_line, last_line) = self.place(span)?;
        Some(SourceRange {
            file: path.to_owned(),
            start: span.start,
            end: span.end,
            first_line,
            last_line,
        })
    }

    fn line(&self, span: Span) -> u32 {
        self.place(span).map_or(0, |p| p.1)
    }
}

fn directive(d: &data::Directive, files: &Files) -> Directive {
    Directive {
        date: d.date.to_string(),
        file: d.meta.file.to_string(),
        line: d.meta.line,
        source: files.range(d.span),
        meta: meta(&d.meta),
        kind: kind(&d.kind, files),
    }
}

fn kind(k: &Kind, files: &Files) -> DirectiveKind {
    let set = |s: &std::collections::BTreeSet<String>| s.iter().cloned().collect::<Vec<_>>();
    match k {
        Kind::Open {
            account,
            currencies,
            booking,
        } => DirectiveKind::Open {
            account: account.clone(),
            currencies: currencies.clone(),
            booking: booking.map(|b| b.name().to_owned()),
        },
        Kind::Close { account } => DirectiveKind::Close {
            account: account.clone(),
        },
        Kind::Commodity { currency } => DirectiveKind::Commodity {
            currency: currency.clone(),
        },
        Kind::Pad {
            account,
            source_account,
        } => DirectiveKind::Pad {
            account: account.clone(),
            source_account: source_account.clone(),
        },
        Kind::Balance {
            account,
            amount: a,
            tolerance,
            diff_amount,
        } => DirectiveKind::Balance {
            account: account.clone(),
            amount: amount(a),
            tolerance: tolerance.map(|t| t.to_string()),
            diff_amount: diff_amount.as_ref().map(amount),
        },
        Kind::Transaction {
            flag,
            payee,
            narration,
            tags,
            links,
            postings,
        } => DirectiveKind::Transaction {
            flag: flag.to_string(),
            payee: payee.clone(),
            narration: narration.clone(),
            tags: set(tags),
            links: set(links),
            postings: postings.iter().map(|p| posting(p, files)).collect(),
        },
        Kind::Note {
            account,
            comment,
            tags,
            links,
        } => DirectiveKind::Note {
            account: account.clone(),
            comment: comment.clone(),
            tags: set(tags),
            links: set(links),
        },
        Kind::Event { kind, description } => DirectiveKind::Event {
            kind: kind.clone(),
            description: description.clone(),
        },
        Kind::Query { name, query_string } => DirectiveKind::Query {
            name: name.clone(),
            query_string: query_string.clone(),
        },
        Kind::Price {
            currency,
            amount: a,
        } => DirectiveKind::Price {
            currency: currency.clone(),
            amount: amount(a),
        },
        Kind::Document {
            account,
            filename,
            tags,
            links,
        } => DirectiveKind::Document {
            account: account.clone(),
            filename: filename.clone(),
            tags: set(tags),
            links: set(links),
        },
        Kind::Custom { kind, values } => DirectiveKind::Custom {
            kind: kind.clone(),
            values: values.as_ref().map(|vs| {
                vs.iter()
                    .map(|(v, t)| CustomValue {
                        value: meta_value(v),
                        type_name: custom_type(*t).to_owned(),
                    })
                    .collect()
            }),
        },
    }
}

fn custom_type(t: data::CustomType) -> &'static str {
    match t {
        data::CustomType::Str => "str",
        data::CustomType::Decimal => "Decimal",
        data::CustomType::Date => "date",
        data::CustomType::Bool => "bool",
        data::CustomType::Amount => "Amount",
        data::CustomType::Account => "account",
    }
}

fn posting(p: &data::Posting, files: &Files) -> Posting {
    Posting {
        account: p.account.clone(),
        units: p.units.as_ref().map(amount),
        cost: p.cost.as_ref().map(cost),
        price: p.price.as_ref().map(amount),
        flag: p.flag.map(|f| f.to_string()),
        meta: p.meta.as_ref().map(meta),
        line: files.line(p.span),
    }
}

fn cost(c: &data::PostingCost) -> PostingCost {
    match c {
        data::PostingCost::Cost(c) => PostingCost::Cost {
            number: c.number.to_string(),
            currency: c.currency.clone(),
            date: c.date.map(|d| d.to_string()),
            label: c.label.clone(),
        },
        data::PostingCost::Spec(s) => PostingCost::Spec {
            number_per: number(&s.number_per),
            number_total: s.number_total.as_ref().and_then(number),
            has_total: s.number_total.is_some(),
            currency: s.currency.as_option().cloned(),
            date: s.date.map(|d| d.to_string()),
            label: s.label.clone(),
            merge: s.merge,
        },
    }
}

fn number(n: &data::Maybe<adzuki_core::Decimal>) -> Option<String> {
    n.as_option().map(ToString::to_string)
}

fn amount(a: &data::Amount) -> Amount {
    Amount {
        number: number(&a.number),
        currency: a.currency.as_option().cloned(),
    }
}

fn meta(m: &data::Meta) -> Vec<MetaEntry> {
    m.entries
        .iter()
        .map(|(k, v)| MetaEntry {
            key: k.clone(),
            value: meta_value(v),
        })
        .collect()
}

fn meta_value(v: &data::MetaValue) -> MetaValue {
    match v {
        data::MetaValue::Str(s) => MetaValue::Str { value: s.clone() },
        data::MetaValue::Account(s) => MetaValue::Account { value: s.clone() },
        data::MetaValue::Number(n) => MetaValue::Number {
            value: n.to_string(),
        },
        data::MetaValue::Date(d) => MetaValue::Date {
            value: d.to_string(),
        },
        data::MetaValue::Bool(b) => MetaValue::Bool { value: *b },
        data::MetaValue::Null => MetaValue::Null,
        data::MetaValue::Amount(a) => MetaValue::Amount { value: amount(a) },
        data::MetaValue::Tolerances(t) => MetaValue::Tolerances {
            per_currency: t
                .per_currency
                .iter()
                .map(|(c, n)| CurrencyNumber {
                    currency: c.clone(),
                    number: n.to_string(),
                })
                .collect(),
            default: t.default.to_string(),
        },
    }
}

fn option(v: &OptValue) -> OptionValue {
    match v {
        OptValue::Null => OptionValue::Null,
        OptValue::Bool(b) => OptionValue::Bool { value: *b },
        OptValue::Int(i) => OptionValue::Int { value: *i },
        OptValue::Str(s) => OptionValue::Str { value: s.clone() },
        OptValue::Decimal(d) => OptionValue::Number {
            value: d.to_string(),
        },
        OptValue::Booking(b) => OptionValue::Str {
            value: b.name().to_owned(),
        },
        OptValue::Plugin(name, config) => OptionValue::List {
            items: vec![
                OptionValue::Str {
                    value: name.clone(),
                },
                config
                    .as_ref()
                    .map_or(OptionValue::Null, |c| OptionValue::Str { value: c.clone() }),
            ],
        },
        OptValue::List(items) => OptionValue::List {
            items: items.iter().map(option).collect(),
        },
        OptValue::Dict(items) => OptionValue::Pairs {
            items: items
                .iter()
                .map(|(k, d)| OptionPair {
                    key: k.clone(),
                    value: OptionValue::Number {
                        value: d.to_string(),
                    },
                })
                .collect(),
        },
        OptValue::Set(items) => OptionValue::List {
            items: items
                .iter()
                .map(|s| OptionValue::Str { value: s.clone() })
                .collect(),
        },
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Arc;

    use super::*;
    use crate::{FileSource, SourceError, WalkDir, load};

    struct Mem(HashMap<String, String>);

    impl FileSource for Mem {
        fn read(&self, path: String) -> Result<String, SourceError> {
            self.0.get(&path).cloned().ok_or(SourceError::NotFound)
        }
        fn glob(&self, _: String) -> Result<Vec<String>, SourceError> {
            Ok(Vec::new())
        }
        fn exists(&self, path: String) -> bool {
            self.0.contains_key(&path)
        }
        fn walk(&self, _: String) -> Result<Vec<WalkDir>, SourceError> {
            Ok(Vec::new())
        }
    }

    const MAIN: &str = "\
option \"operating_currency\" \"CNY\"
2025-01-01 open Assets:Cash
2025-01-01 open Assets:Stock
2025-01-01 open Expenses:Food

2025-01-02 * \"Café\" \"lunch\" #food
  note: \"x\"
  Expenses:Food   12.50 CNY
  Assets:Cash
2025-01-03 * \"buy\"
  Assets:Stock  2 HOOL {10 CNY}
  Assets:Cash
2025-01-04 pad Assets:Cash Expenses:Food
2025-01-05 balance Assets:Cash  0 CNY
";

    fn loaded() -> Ledger {
        let files = HashMap::from([("/l/main.bean".to_owned(), MAIN.to_owned())]);
        load("/l/main.bean".into(), Arc::new(Mem(files)))
    }

    #[test]
    fn directives_carry_their_text_and_decimal_strings() {
        let l = loaded();
        assert_eq!(l.files, ["/l/main.bean"]);
        assert!(l.errors.is_empty(), "{:?}", l.errors);
        let lunch = &l.directives[3];
        let src = lunch.source.as_ref().unwrap();
        assert_eq!((src.first_line, src.last_line), (6, 9));
        let text = &MAIN[src.start as usize..src.end as usize];
        assert!(text.starts_with("2025-01-02 * \"Café\"") && text.ends_with("Assets:Cash\n"));
        let DirectiveKind::Transaction {
            payee,
            tags,
            postings,
            ..
        } = &lunch.kind
        else {
            panic!("{:?}", lunch.kind)
        };
        assert_eq!(payee.as_deref(), Some("Café"));
        assert_eq!(tags, &["food"]);
        assert_eq!(postings[0].line, 8);
        // The interpolated posting: Beancount's number, marked `__automatic__`.
        let cash = &postings[1];
        assert_eq!(
            cash.units.as_ref().unwrap().number.as_deref(),
            Some("-12.50")
        );
        assert!(
            cash.meta
                .as_ref()
                .unwrap()
                .iter()
                .any(|m| m.key == "__automatic__")
        );
        assert!(
            matches!(&lunch.meta[0], MetaEntry { key, value: MetaValue::Str { value } } if key == "note" && value == "x")
        );
    }

    #[test]
    fn booked_lots_and_plugin_made_directives() {
        let l = loaded();
        let DirectiveKind::Transaction { postings, .. } = &l.directives[4].kind else {
            panic!()
        };
        assert!(matches!(
            postings[0].cost,
            Some(PostingCost::Cost { ref number, ref date, .. }) if number == "10" && date.as_deref() == Some("2025-01-03")
        ));
        // The pad's transaction: flag P, the pad's own text.
        let padding = l
            .directives
            .iter()
            .find(|d| matches!(&d.kind, DirectiveKind::Transaction { flag, .. } if flag == "P"))
            .unwrap();
        assert_eq!(padding.source.as_ref().unwrap().first_line, 13);
        let op = l
            .options
            .iter()
            .find(|o| o.name == "operating_currency")
            .unwrap();
        assert!(
            matches!(&op.value, OptionValue::List { items } if matches!(&items[..], [OptionValue::Str { value }] if value == "CNY"))
        );
    }
}
