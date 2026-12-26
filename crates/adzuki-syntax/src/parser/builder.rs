//! Semantic actions: what `beancount.parser.grammar.Builder` and the C
//! actions in its `grammar.y` do when a rule is reduced.
//!
//! The comments name the Python behaviour being matched where it is not
//! obvious. Rules are matched by their text (see [`Act::of`]), so a grammar
//! change that renumbers rules cannot silently mismatch actions.

use std::collections::BTreeSet;

use adzuki_core::data::{
    Amount, Booking, CostSpec, CustomType, Directive, Error, ErrorKind, Kind, Maybe, Meta,
    MetaValue, Posting, PostingCost,
};
use adzuki_core::{Date, Decimal, FileId, Span, path};

use super::tables::RULES;
use crate::options::{OptionOutcome, Options, is_valid_account};

/// A semantic value on the parser stack.
#[derive(Clone, Debug)]
pub enum V {
    /// Python's `None`, and tokens without a value.
    Nil,
    /// A flag character; `'\0'` for an absent posting flag.
    Char(char),
    Str(String),
    Account(String),
    Num(Decimal),
    Date(Date),
    Bool(bool),
    Missing,
    Amount(Amount),
    AmountTol(Amount, Option<Decimal>),
    /// `CompoundAmount(number_per, number_total, currency)`.
    Compound(Maybe<Decimal>, Option<Maybe<Decimal>>, Maybe<String>),
    /// The `*` of a cost spec.
    Merge,
    Cost(Option<CostSpec>),
    TagsLinks(BTreeSet<String>, BTreeSet<String>),
    KeyValue(String, MetaValue),
    Posting(Box<Posting>),
    Custom(MetaValue, CustomType),
    /// A Python list; `Nil` stands for a list that was never started.
    List(Vec<V>),
    /// An entry, or `None` for a transaction the builder dropped.
    Entry(Option<Box<Directive>>),
}

/// Where a reduced rule sits in the source.
#[derive(Clone, Copy, Debug, Default)]
pub struct Loc {
    pub first_line: u32,
    pub last_line: u32,
    pub start: u32,
    pub end: u32,
}

/// What a rule's action does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    /// `$$ = $n`.
    Pass(usize),
    Nil,
    Missing,
    EmptyList,
    /// `handle_list($a or None, $b)`.
    Append(Option<usize>, usize),
    TxnFlag(char),
    OptFlag(char),
    Arith(char),
    Negate,
    CapitalCurrency,
    Pipe,
    TagLinkNew,
    TagLink(bool),
    Transaction,
    Account,
    Posting(u8),
    KeyValue,
    PostingTagsLinks,
    Pushtag,
    Poptag,
    Pushmeta,
    Popmeta,
    Open,
    Close,
    Commodity,
    Pad,
    Balance,
    Amount,
    AmountTol(bool),
    Compound(u8),
    Incomplete,
    CostSpec(bool),
    CostMerge,
    Price,
    Event,
    Query,
    Note,
    Document,
    CustomValue(CustomType),
    Custom,
    Option,
    Include,
    Plugin(bool),
    StoreResult,
}

impl Act {
    /// The action of rule `r`.
    pub fn of(r: usize) -> Act {
        static ACTS: std::sync::LazyLock<Vec<Act>> =
            std::sync::LazyLock::new(|| (0..RULES.len()).map(Act::from_text).collect());
        ACTS[r]
    }

    /// The action of rule `r`, from its text in the generated tables.
    fn from_text(r: usize) -> Act {
        use Act::*;
        match RULES[r] {
            // Rule 0 is a placeholder and `$accept` is never reduced (the
            // parse accepts first).
            "" | "$accept: file $end" => Nil,
            "txn: TXN" | "txn: ASTERISK" => TxnFlag('*'),
            "txn: HASH" => TxnFlag('#'),
            "txn: FLAG" | "txn: CAPITAL" => Pass(0),
            "eol: EOL" | "eol: $end" => Nil,
            "number_expr: NUMBER" => Pass(0),
            "number_expr: number_expr PLUS number_expr" => Arith('+'),
            "number_expr: number_expr MINUS number_expr" => Arith('-'),
            "number_expr: number_expr ASTERISK number_expr" => Arith('*'),
            "number_expr: number_expr SLASH number_expr" => Arith('/'),
            "number_expr: MINUS number_expr" => Negate,
            // Unary plus returns its operand untouched: no context rounding.
            "number_expr: PLUS number_expr" => Pass(1),
            "number_expr: LPAREN number_expr RPAREN" => Pass(1),
            "currency: CURRENCY" => Pass(0),
            "currency: CAPITAL" => CapitalCurrency,
            "txn_strings: ε" => Nil,
            "txn_strings: txn_strings STRING" => Append(Some(0), 1),
            "txn_strings: txn_strings PIPE" => Pipe,
            "tags_links: ε" => TagLinkNew,
            "tags_links: tags_links LINK" => TagLink(false),
            "tags_links: tags_links TAG" => TagLink(true),
            "transaction: DATE txn txn_strings tags_links eol posting_or_kv_list" => Transaction,
            "optflag: ε" => OptFlag('\0'),
            "optflag: ASTERISK" => OptFlag('*'),
            "optflag: HASH" => OptFlag('#'),
            "optflag: FLAG" | "optflag: CAPITAL" => Pass(0),
            "price_annotation: incomplete_amount" => Pass(0),
            "account: ACCOUNT" => Account,
            "posting: INDENT optflag account incomplete_amount cost_spec eol" => Posting(0),
            "posting: INDENT optflag account incomplete_amount cost_spec AT price_annotation eol" => {
                Posting(1)
            }
            "posting: INDENT optflag account incomplete_amount cost_spec ATAT price_annotation eol" => {
                Posting(2)
            }
            "posting: INDENT optflag account eol" => Posting(3),
            "key_value: KEY COLON key_value_value" => KeyValue,
            "key_value_line: INDENT key_value eol" => Pass(1),
            "key_value_value: STRING"
            | "key_value_value: account"
            | "key_value_value: DATE"
            | "key_value_value: currency"
            | "key_value_value: TAG"
            | "key_value_value: BOOL"
            | "key_value_value: NONE"
            | "key_value_value: number_expr"
            | "key_value_value: amount" => Pass(0),
            "key_value_value: ε" => Nil,
            "posting_or_kv_list: ε" | "key_value_list: ε" | "currency_list: ε" => Nil,
            "posting_or_kv_list: posting_or_kv_list INDENT eol"
            | "key_value_list: key_value_list INDENT eol" => Pass(0),
            "posting_or_kv_list: posting_or_kv_list INDENT tags_links eol" => PostingTagsLinks,
            "posting_or_kv_list: posting_or_kv_list key_value_line"
            | "posting_or_kv_list: posting_or_kv_list posting"
            | "key_value_list: key_value_list key_value_line"
            | "custom_value_list: custom_value_list custom_value"
            | "declarations: declarations entry" => Append(Some(0), 1),
            "currency_list: currency" | "cost_comp_list: cost_comp" => Append(None, 0),
            "currency_list: currency_list COMMA currency"
            | "cost_comp_list: cost_comp_list COMMA cost_comp" => Append(Some(0), 2),
            "pushtag: PUSHTAG TAG eol" => Pushtag,
            "poptag: POPTAG TAG eol" => Poptag,
            "pushmeta: PUSHMETA key_value eol" => Pushmeta,
            "popmeta: POPMETA KEY COLON eol" => Popmeta,
            "open: DATE OPEN account currency_list opt_booking eol key_value_list" => Open,
            "opt_booking: STRING" => Pass(0),
            "opt_booking: ε" => Nil,
            "close: DATE CLOSE account eol key_value_list" => Close,
            "commodity: DATE COMMODITY currency eol key_value_list" => Commodity,
            "pad: DATE PAD account account eol key_value_list" => Pad,
            "balance: DATE BALANCE account amount_tolerance eol key_value_list" => Balance,
            "amount: number_expr currency" => Amount,
            "amount_tolerance: number_expr currency" => AmountTol(false),
            "amount_tolerance: number_expr TILDE number_expr currency" => AmountTol(true),
            "maybe_number: number_expr" | "maybe_currency: currency" => Pass(0),
            "maybe_number: ε" | "maybe_currency: ε" => Missing,
            "compound_amount: maybe_number currency"
            | "compound_amount: number_expr maybe_currency" => Compound(0),
            "compound_amount: maybe_number HASH maybe_number currency" => Compound(1),
            "incomplete_amount: maybe_number maybe_currency" => Incomplete,
            "cost_spec: LCURL cost_comp_list RCURL" => CostSpec(false),
            "cost_spec: LCURLCURL cost_comp_list RCURLCURL" => CostSpec(true),
            "cost_spec: ε" => Nil,
            "cost_comp_list: ε" => EmptyList,
            "cost_comp: compound_amount" | "cost_comp: DATE" | "cost_comp: STRING" => Pass(0),
            "cost_comp: ASTERISK" => CostMerge,
            "price: DATE PRICE currency amount eol key_value_list" => Price,
            "event: DATE EVENT STRING STRING eol key_value_list" => Event,
            "query: DATE QUERY STRING STRING eol key_value_list" => Query,
            "note: DATE NOTE account STRING tags_links eol key_value_list" => Note,
            "filename: STRING" => Pass(0),
            "document: DATE DOCUMENT account filename tags_links eol key_value_list" => Document,
            "custom_value: STRING" => CustomValue(CustomType::Str),
            "custom_value: DATE" => CustomValue(CustomType::Date),
            "custom_value: BOOL" => CustomValue(CustomType::Bool),
            "custom_value: amount" => CustomValue(CustomType::Amount),
            "custom_value: number_expr" => CustomValue(CustomType::Decimal),
            "custom_value: account" => CustomValue(CustomType::Account),
            "custom_value_list: ε" => Nil,
            "custom: DATE CUSTOM STRING custom_value_list eol key_value_list" => Custom,
            "entry: transaction" | "entry: balance" | "entry: open" | "entry: close"
            | "entry: pad" | "entry: document" | "entry: note" | "entry: event"
            | "entry: price" | "entry: commodity" | "entry: query" | "entry: custom" => Pass(0),
            "option: OPTION STRING STRING eol" => Option,
            "include: INCLUDE STRING eol" => Include,
            "plugin: PLUGIN STRING eol" => Plugin(false),
            "plugin: PLUGIN STRING STRING eol" => Plugin(true),
            "directive: pushtag"
            | "directive: poptag"
            | "directive: pushmeta"
            | "directive: popmeta"
            | "directive: option"
            | "directive: include"
            | "directive: plugin" => Nil,
            "declarations: declarations EOL"
            | "declarations: declarations directive"
            | "declarations: declarations error" => Pass(0),
            "declarations: ε" => Nil,
            "file: declarations $end" => StoreResult,
            other => panic!("no action for rule {other:?}"),
        }
    }
}

/// The parse state the actions share: Python's `Builder`.
pub struct Builder<'a> {
    pub file: FileId,
    pub filename: &'a str,
    /// `filename`, shared by the metadata of every entry and posting.
    shared_name: std::sync::Arc<str>,
    pub options: Options,
    pub errors: Vec<Error>,
    pub entries: Vec<Directive>,
    /// Every amount's fractional digits, as Python's `_dcupdate` counts them.
    pub display: adzuki_core::display::DisplayPrecision,
    tags: Vec<String>,
    meta: Vec<(String, Vec<MetaValue>)>,
    /// `options.root_names()`, kept current by `option`.
    roots: [String; 5],
}

/// An action that raised: Python reports a `ParserSyntaxError` at the
/// rule's line and starts error recovery (`YYERROR`).
pub struct Raised(pub String);

impl<'a> Builder<'a> {
    /// An amount read: its number's fractional digits count under its currency when it has both.
    fn count(&mut self, number: &Maybe<Decimal>, currency: &Maybe<String>) {
        if let (Maybe::Some(n), Maybe::Some(c)) = (number, currency) {
            self.display.update(*n, c);
        }
    }

    pub fn new(file: FileId, filename: &'a str) -> Self {
        Self {
            file,
            filename,
            shared_name: filename.into(),
            options: Options::default(),
            errors: Vec::new(),
            entries: Vec::new(),
            display: Default::default(),
            tags: Vec::new(),
            meta: Vec::new(),
            roots: Options::default().root_names().map(String::from),
        }
    }

    pub fn error(&mut self, kind: ErrorKind, line: u32, message: String) {
        self.errors.push(Error {
            kind,
            file: self.filename.to_owned(),
            line,
            message,
        });
    }

    fn parser_error(&mut self, line: u32, message: String) {
        self.error(ErrorKind::ParserError, line, message);
    }

    /// `Builder.finalize`: report what is left pushed.
    pub fn finalize(&mut self) {
        for tag in std::mem::take(&mut self.tags) {
            self.parser_error(0, format!("Unbalanced pushed tag: '{tag}'"));
        }
        for (key, values) in std::mem::take(&mut self.meta) {
            let values: Vec<String> = values.iter().map(meta_str).collect();
            self.parser_error(
                0,
                format!(
                    "Unbalanced metadata key '{key}'; leftover metadata '{}'",
                    values.join(", ")
                ),
            );
        }
    }

    /// Run the action of rule `r` on its right-hand side.
    /// `rhs` is the parser's stack above the rule; its values may be taken.
    pub fn reduce(&mut self, act: Act, rhs: &mut [V], loc: Loc) -> Result<V, Raised> {
        let line = loc.first_line;
        match act {
            Act::Posting(form) => return Ok(self.posting(form, rhs, loc)),
            Act::Transaction => return Ok(self.transaction(rhs, loc)),
            _ => {}
        }
        let mut take = |i: usize| std::mem::replace(&mut rhs[i], V::Nil);
        Ok(match act {
            Act::Pass(i) => take(i),
            Act::Nil => V::Nil,
            Act::Missing => V::Missing,
            Act::EmptyList => V::List(Vec::new()),
            Act::Append(list, item) => {
                let mut items = match list.map(&mut take) {
                    Some(V::List(items)) => items,
                    _ => Vec::new(),
                };
                match take(item) {
                    V::Nil | V::Entry(None) => {}
                    v => items.push(v),
                }
                V::List(items)
            }
            Act::TxnFlag(c) | Act::OptFlag(c) => V::Char(c),
            Act::Arith(op) => {
                let (a, b) = (num(take(0)), num(take(2)));
                match op {
                    '+' => V::Num(a + b),
                    '-' => V::Num(a - b),
                    '*' => V::Num(a * b),
                    // Python Beancount crashes here (it does not check the C call);
                    // adzuki raises instead, as any other failing action would.
                    _ => V::Num(
                        a.checked_div(b)
                            .map_err(|e| Raised(format!("{e:?}: {a} / {b}")))?,
                    ),
                }
            }
            Act::Negate => V::Num(-num(take(1))),
            Act::CapitalCurrency => match take(0) {
                V::Char(c) => V::Str(c.to_string()),
                v => v,
            },
            Act::Pipe => {
                if !self.options.truthy("allow_pipe_separator") {
                    self.error(
                        ErrorKind::ParserSyntaxError,
                        line,
                        "Pipe symbol is deprecated.".into(),
                    );
                }
                take(0)
            }
            Act::TagLinkNew => V::TagsLinks(BTreeSet::new(), BTreeSet::new()),
            Act::TagLink(is_tag) => {
                let V::TagsLinks(mut tags, mut links) = take(0) else {
                    unreachable!()
                };
                let value = string(take(1));
                if is_tag {
                    tags.insert(value)
                } else {
                    links.insert(value)
                };
                V::TagsLinks(tags, links)
            }
            Act::Account => {
                let account = string(take(0));
                if !is_valid_account(&account, &self.roots.each_ref().map(String::as_str)) {
                    self.parser_error(line, format!("Invalid account name: {account}"));
                }
                V::Account(account)
            }
            Act::KeyValue => {
                let key = string(take(0));
                V::KeyValue(key, meta_value(take(2)))
            }
            Act::PostingTagsLinks => {
                let mut items = match take(0) {
                    V::List(items) => items,
                    _ => Vec::new(),
                };
                items.push(take(2));
                V::List(items)
            }
            Act::Posting(_) | Act::Transaction => unreachable!("handled above"),
            Act::Pushtag => {
                self.tags.push(string(take(1)));
                V::Nil
            }
            Act::Poptag => {
                let tag = string(take(1));
                match self.tags.iter().position(|t| *t == tag) {
                    Some(i) => {
                        self.tags.remove(i);
                    }
                    None => {
                        self.parser_error(line, format!("Attempting to pop absent tag: '{tag}'"))
                    }
                }
                V::Nil
            }
            Act::Pushmeta => {
                let V::KeyValue(key, value) = take(1) else {
                    unreachable!()
                };
                match self.meta.iter_mut().find(|(k, _)| *k == key) {
                    Some((_, values)) => values.push(value),
                    None => self.meta.push((key, vec![value])),
                }
                V::Nil
            }
            Act::Popmeta => {
                let key = string(take(1));
                match self.meta.iter().position(|(k, _)| *k == key) {
                    Some(i) => {
                        self.meta[i].1.pop();
                        if self.meta[i].1.is_empty() {
                            self.meta.remove(i);
                        }
                    }
                    None => self.parser_error(
                        line,
                        format!("Attempting to pop absent metadata key: '{key}'"),
                    ),
                }
                V::Nil
            }
            Act::Open => {
                let date = date(take(0));
                let account = string(take(2));
                let currencies = match take(3) {
                    V::List(items) => Some(items.into_iter().map(string).collect()),
                    _ => None,
                };
                let meta = self.meta_of(line, take(6));
                let (booking, error) = match take(4) {
                    V::Str(s) if !s.is_empty() => match Booking::from_name(&s) {
                        Some(b) => (Some(b), None),
                        None => (Some(self.options.booking_method()), Some(s)),
                    },
                    _ => (None, None),
                };
                if let Some(s) = error {
                    self.parser_error(line, format!("Invalid booking method: {s}"));
                }
                self.entry(
                    date,
                    meta,
                    Kind::Open {
                        account,
                        currencies,
                        booking,
                    },
                    loc,
                )
            }
            Act::Close => {
                let (date, account) = (date(take(0)), string(take(2)));
                let meta = self.meta_of(line, take(4));
                self.entry(date, meta, Kind::Close { account }, loc)
            }
            Act::Commodity => {
                let (date, currency) = (date(take(0)), string(take(2)));
                let meta = self.meta_of(line, take(4));
                self.entry(date, meta, Kind::Commodity { currency }, loc)
            }
            Act::Pad => {
                let (date, account, source_account) =
                    (date(take(0)), string(take(2)), string(take(3)));
                let meta = self.meta_of(line, take(5));
                self.entry(
                    date,
                    meta,
                    Kind::Pad {
                        account,
                        source_account,
                    },
                    loc,
                )
            }
            Act::Balance => {
                let date = date(take(0));
                let account = string(take(2));
                let V::AmountTol(amount, tolerance) = take(3) else {
                    unreachable!()
                };
                let meta = self.meta_of(line, take(5));
                self.entry(
                    date,
                    meta,
                    Kind::Balance {
                        account,
                        amount,
                        tolerance,
                        diff_amount: None,
                    },
                    loc,
                )
            }
            Act::Amount => {
                let amount = Amount::new(num(take(0)), string(take(1)));
                self.count(&amount.number, &amount.currency);
                V::Amount(amount)
            }
            Act::AmountTol(with_tolerance) => {
                let (amount, tolerance) = if with_tolerance {
                    let tolerance = num(take(2));
                    (Amount::new(num(take(0)), string(take(3))), Some(tolerance))
                } else {
                    (Amount::new(num(take(0)), string(take(1))), None)
                };
                self.count(&amount.number, &amount.currency);
                V::AmountTol(amount, tolerance)
            }
            Act::Compound(form) => {
                let (per, total, currency) = if form == 0 {
                    (maybe_num(take(0)), None, maybe_str(take(1)))
                } else {
                    (
                        maybe_num(take(0)),
                        Some(maybe_num(take(2))),
                        maybe_str(take(3)),
                    )
                };
                self.count(&per, &currency);
                if let Some(total) = &total {
                    self.count(total, &currency);
                }
                V::Compound(per, total, currency)
            }
            Act::Incomplete => {
                let amount = Amount {
                    number: maybe_num(take(0)),
                    currency: maybe_str(take(1)),
                };
                self.count(&amount.number, &amount.currency);
                V::Amount(amount)
            }
            Act::CostSpec(is_total) => {
                let comps = match take(1) {
                    V::List(items) => items,
                    _ => Vec::new(),
                };
                V::Cost(Some(self.cost_spec(comps, is_total, line)))
            }
            Act::CostMerge => V::Merge,
            Act::Price => {
                let (date, currency) = (date(take(0)), string(take(2)));
                let V::Amount(amount) = take(3) else {
                    unreachable!()
                };
                let meta = self.meta_of(line, take(5));
                self.entry(date, meta, Kind::Price { currency, amount }, loc)
            }
            Act::Event | Act::Query => {
                let (date, a, b) = (date(take(0)), string(take(2)), string(take(3)));
                let meta = self.meta_of(line, take(5));
                let kind = if act == Act::Event {
                    Kind::Event {
                        kind: a,
                        description: b,
                    }
                } else {
                    Kind::Query {
                        name: a,
                        query_string: b,
                    }
                };
                self.entry(date, meta, kind, loc)
            }
            Act::Note | Act::Document => {
                let (date, account, text) = (date(take(0)), string(take(2)), string(take(3)));
                let V::TagsLinks(tags, links) = take(4) else {
                    unreachable!()
                };
                let tags = self.with_pushed_tags(tags);
                let meta = self.meta_of(line, take(6));
                let kind = if act == Act::Note {
                    Kind::Note {
                        account,
                        comment: text,
                        tags,
                        links,
                    }
                } else {
                    // Absolute names are kept as written; relative ones are
                    // made absolute against the file's directory.
                    let filename = if path::is_absolute(&text) {
                        text
                    } else {
                        path::join(path::dirname(self.filename), &text)
                    };
                    Kind::Document {
                        account,
                        filename,
                        tags,
                        links,
                    }
                };
                self.entry(date, meta, kind, loc)
            }
            Act::CustomValue(dtype) => V::Custom(meta_value(take(0)), dtype),
            Act::Custom => {
                let (date, kind) = (date(take(0)), string(take(2)));
                let values = match take(3) {
                    V::List(items) => Some(
                        items
                            .into_iter()
                            .map(|v| match v {
                                V::Custom(value, dtype) => (value, dtype),
                                _ => unreachable!(),
                            })
                            .collect(),
                    ),
                    _ => None,
                };
                let meta = self.meta_of(line, take(5));
                self.entry(date, meta, Kind::Custom { kind, values }, loc)
            }
            Act::Option => {
                let (key, value) = (string(take(1)), string(take(2)));
                self.option(line, &key, &value);
                V::Nil
            }
            Act::Include => {
                self.options.push_include(&string(take(1)));
                V::Nil
            }
            Act::Plugin(with_config) => {
                let name = string(take(1));
                let config = with_config.then(|| string(take(2)));
                self.options.push_plugin(&name, config.as_deref());
                V::Nil
            }
            Act::StoreResult => {
                if let V::List(items) = take(0) {
                    self.entries = items
                        .into_iter()
                        .filter_map(|v| match v {
                            V::Entry(Some(d)) => Some(*d),
                            _ => None,
                        })
                        .collect();
                }
                V::Nil
            }
        })
    }

    fn option(&mut self, line: u32, key: &str, value: &str) {
        let mut outcome = self.options.set(key, value);
        self.roots = self.options.root_names().map(String::from);
        loop {
            match outcome {
                OptionOutcome::Ok => return,
                OptionOutcome::Error(msg) => return self.parser_error(line, msg),
                OptionOutcome::Deprecated(msg, then) => {
                    self.error(ErrorKind::DeprecatedError, line, msg);
                    outcome = *then;
                }
            }
        }
    }

    fn entry(&self, date: Date, meta: Meta, kind: Kind, loc: Loc) -> V {
        let span = Span {
            file: self.file,
            start: loc.start,
            end: loc.end,
        };
        V::Entry(Some(Box::new(Directive {
            date,
            meta,
            kind,
            span,
        })))
    }

    /// `new_metadata(filename, lineno, kvlist)`: later keys win, silently.
    fn meta_of(&self, line: u32, kvlist: V) -> Meta {
        let mut meta = Meta::new(self.shared_name.clone(), line);
        if let V::List(items) = kvlist {
            for item in items {
                if let V::KeyValue(k, v) = item {
                    meta.insert(k, v);
                }
            }
        }
        meta
    }

    /// `_finalize_tags_links`: pushed tags join the entry's own.
    fn with_pushed_tags(&self, mut tags: BTreeSet<String>) -> BTreeSet<String> {
        tags.extend(self.tags.iter().cloned());
        tags
    }

    fn cost_spec(&mut self, comps: Vec<V>, is_total: bool, line: u32) -> CostSpec {
        let empty = CostSpec {
            number_per: Maybe::Missing,
            number_total: None,
            currency: Maybe::Missing,
            date: None,
            label: None,
            merge: false,
        };
        if comps.is_empty() {
            return empty;
        }
        let (mut compound, mut date, mut label, mut merge) = (None, None, None, false);
        for comp in comps {
            match comp {
                V::Compound(per, total, currency) => {
                    if compound.is_none() {
                        compound = Some((per, total, currency));
                    } else {
                        self.parser_error(
                            line,
                            format!(
                                "Duplicate cost: '{}'.",
                                compound_str(&per, &total, &currency)
                            ),
                        );
                    }
                }
                V::Date(d) => {
                    if date.is_none() {
                        date = Some(d);
                    } else {
                        self.parser_error(line, format!("Duplicate date: '{d}'."));
                    }
                }
                V::Merge => {
                    if !merge {
                        merge = true;
                        self.parser_error(line, "Cost merging is not supported yet".into());
                    } else {
                        self.parser_error(line, "Duplicate merge-cost spec".into());
                    }
                }
                other => {
                    let s = string(other);
                    if label.is_none() {
                        label = Some(s);
                    } else {
                        self.parser_error(line, format!("Duplicate label: '{s}'."));
                    }
                }
            }
        }
        let Some((mut per, mut total, currency)) = compound else {
            return CostSpec {
                date,
                label,
                merge,
                ..empty
            };
        };
        if is_total {
            match total {
                Some(_) => {
                    self.parser_error(
                        line,
                        format!(
                            "Per-unit cost may not be specified using total cost syntax: '{}'; ignoring per-unit cost",
                            compound_str(&per, &total, &currency)
                        ),
                    );
                }
                None => total = Some(per),
            }
            per = Maybe::Some(Decimal::ZERO);
        }
        CostSpec {
            number_per: per,
            number_total: total,
            currency,
            date,
            label,
            merge,
        }
    }

    fn posting(&mut self, form: u8, rhs: &mut [V], loc: Loc) -> V {
        let line = loc.first_line;
        let mut rhs = rhs.iter_mut().map(|v| std::mem::replace(v, V::Nil));
        let _indent = rhs.next();
        let flag = match rhs.next() {
            Some(V::Char('\0')) | None => None,
            Some(V::Char(c)) => Some(c),
            Some(_) => None,
        };
        let account = string(rhs.next().unwrap_or(V::Nil));
        let (units, cost, price, is_total) = if form == 3 {
            (None, None, None, false)
        } else {
            let units = match rhs.next() {
                Some(V::Amount(a)) => a,
                _ => unreachable!(),
            };
            let cost = match rhs.next() {
                Some(V::Cost(c)) => c,
                _ => None,
            };
            let price = if form == 0 {
                None
            } else {
                let _at = rhs.next();
                match rhs.next() {
                    Some(V::Amount(a)) => Some(a),
                    _ => None,
                }
            };
            (Some(units), cost, price, form == 2)
        };
        let mut price = price;
        if let Some(p) = &mut price
            && let Maybe::Some(n) = p.number
            && n.cmp_value(Decimal::ZERO).is_lt()
        {
            self.parser_error(
                line,
                format!(
                    "Negative prices are not allowed: {} (see http://furius.ca/beancount/doc/bug-negative-prices for workaround)",
                    amount_str(p)
                ),
            );
            p.number = Maybe::Some(n.abs());
        }
        if is_total {
            let units_number = units
                .as_ref()
                .map(|u| u.number.clone())
                .unwrap_or(Maybe::Missing);
            match units_number {
                Maybe::Missing => {
                    let shown = price
                        .as_ref()
                        .map(amount_str)
                        .unwrap_or_else(|| "None".into());
                    self.parser_error(
                        line,
                        format!("Total price on a posting without units: {shown}."),
                    );
                    price = None;
                }
                Maybe::Some(u) => {
                    if let Some(p) = &mut price
                        && let Maybe::Some(n) = p.number
                    {
                        p.number = Maybe::Some(if u.is_zero() {
                            Decimal::ZERO
                        } else {
                            // `u` is not zero, so the division cannot fail.
                            n.checked_div(u.abs()).unwrap_or(n)
                        });
                    }
                }
            }
        }
        if let (Some(c), Some(p)) = (&cost, &price)
            && let (Maybe::Some(cc), Maybe::Some(pc)) = (&c.currency, &p.currency)
            && cc != pc
        {
            self.parser_error(
                line,
                format!("Cost and price currencies must match: {cc} != {pc}"),
            );
        }
        V::Posting(Box::new(Posting {
            account,
            units,
            cost: cost.map(PostingCost::Spec),
            price,
            flag,
            meta: Some(Meta::new(self.shared_name.clone(), line)),
            span: Span {
                file: self.file,
                start: loc.start,
                end: loc.end,
            },
        }))
    }

    fn transaction(&mut self, rhs: &mut [V], loc: Loc) -> V {
        let line = loc.first_line;
        let mut rhs = rhs.iter_mut().map(|v| std::mem::replace(v, V::Nil));
        let date = date(rhs.next().unwrap_or(V::Nil));
        let flag = match rhs.next() {
            Some(V::Char(c)) => c,
            _ => '*',
        };
        let strings: Vec<String> = match rhs.next() {
            Some(V::List(items)) => items.into_iter().map(string).collect(),
            _ => Vec::new(),
        };
        let Some(V::TagsLinks(mut tags, mut links)) = rhs.next() else {
            unreachable!()
        };
        let _eol = rhs.next();
        let items = match rhs.next() {
            Some(V::List(items)) => items,
            _ => Vec::new(),
        };

        let mut explicit: Vec<(String, MetaValue)> = Vec::new();
        let mut postings: Vec<Posting> = Vec::new();
        for item in items {
            match item {
                V::Posting(p) => postings.push(*p),
                V::TagsLinks(t, l) => {
                    if postings.is_empty() {
                        tags.extend(t);
                        links.extend(l);
                    } else {
                        self.parser_error(
                            line,
                            "Tags or links not allowed after first Posting".into(),
                        );
                    }
                }
                V::KeyValue(key, value) => match postings.last_mut() {
                    None => match explicit.iter().find(|(k, _)| *k == key) {
                        Some((_, first)) => {
                            if !same_object(first, &value) {
                                self.parser_error(
                                    line,
                                    format!("Duplicate metadata field on entry: {key}"),
                                );
                            }
                        }
                        None => explicit.push((key, value)),
                    },
                    Some(last) => {
                        // The posting's dict already holds filename and lineno, so
                        // those keys always collide.
                        let meta = last
                            .meta
                            .get_or_insert_with(|| Meta::new(self.shared_name.clone(), line));
                        let clash = match meta.get(&key) {
                            _ if key == "filename" || key == "lineno" => true,
                            Some(first) => !same_object(first, &value),
                            None => {
                                meta.insert(key.clone(), value);
                                false
                            }
                        };
                        if clash {
                            self.parser_error(
                                line,
                                format!("Duplicate posting metadata field: {key}"),
                            );
                        }
                    }
                },
                _ => {}
            }
        }
        let tags = self.with_pushed_tags(tags);
        let mut meta = Meta::new(self.shared_name.clone(), line);
        for (key, values) in &self.meta {
            if let Some(v) = values.last() {
                meta.insert(key.clone(), v.clone());
            }
        }
        for (k, v) in explicit {
            meta.insert(k, v);
        }
        let (payee, narration) = match strings.len() {
            0 => (None, String::new()),
            1 => (None, strings.into_iter().next().unwrap_or_default()),
            2 => {
                let mut it = strings.into_iter();
                (it.next(), it.next().unwrap_or_default())
            }
            _ => {
                self.parser_error(
                    line,
                    format!("Too many strings on transaction description: {strings:?}"),
                );
                return V::Entry(None);
            }
        };
        self.entry(
            date,
            meta,
            Kind::Transaction {
                flag,
                payee,
                narration,
                tags,
                links,
                postings,
            },
            loc,
        )
    }
}

/// Whether two metadata values would be one Python object, which is how
/// Beancount decides that a repeated key is a duplicate (`is not`). CPython
/// shares `None`, the booleans, the empty string and one-character Latin-1
/// strings, and Beancount interns account names.
fn same_object(a: &MetaValue, b: &MetaValue) -> bool {
    match (a, b) {
        (MetaValue::Null, MetaValue::Null) => true,
        (MetaValue::Bool(x), MetaValue::Bool(y)) => x == y,
        (MetaValue::Account(x), MetaValue::Account(y)) => x == y,
        (MetaValue::Str(x), MetaValue::Str(y)) => {
            x == y && {
                let mut chars = x.chars();
                match (chars.next(), chars.next()) {
                    (None, _) => true,
                    (Some(c), None) => (c as u32) < 256,
                    _ => false,
                }
            }
        }
        _ => false,
    }
}

fn num(v: V) -> Decimal {
    match v {
        V::Num(d) => d,
        _ => unreachable!("number_expr is always a number"),
    }
}

fn maybe_num(v: V) -> Maybe<Decimal> {
    match v {
        V::Num(d) => Maybe::Some(d),
        _ => Maybe::Missing,
    }
}

fn maybe_str(v: V) -> Maybe<String> {
    match v {
        V::Str(s) => Maybe::Some(s),
        _ => Maybe::Missing,
    }
}

fn string(v: V) -> String {
    match v {
        V::Str(s) | V::Account(s) => s,
        V::Char(c) => c.to_string(),
        _ => String::new(),
    }
}

fn date(v: V) -> Date {
    match v {
        V::Date(d) => d,
        _ => unreachable!("a DATE token"),
    }
}

fn meta_value(v: V) -> MetaValue {
    match v {
        V::Str(s) => MetaValue::Str(s),
        V::Account(s) => MetaValue::Account(s),
        V::Num(d) => MetaValue::Number(d),
        V::Date(d) => MetaValue::Date(d),
        V::Bool(b) => MetaValue::Bool(b),
        V::Amount(a) => MetaValue::Amount(a),
        _ => MetaValue::Null,
    }
}

fn meta_str(v: &MetaValue) -> String {
    match v {
        MetaValue::Str(s) | MetaValue::Account(s) => s.clone(),
        MetaValue::Number(d) => d.to_string(),
        MetaValue::Date(d) => d.to_string(),
        MetaValue::Bool(b) => if *b { "True" } else { "False" }.into(),
        MetaValue::Null => "None".into(),
        MetaValue::Amount(a) => amount_str(a),
        MetaValue::Tolerances(_) => "{...}".into(),
    }
}

fn amount_str(a: &Amount) -> String {
    let n = a
        .number
        .as_option()
        .map(|d| d.to_string())
        .unwrap_or_default();
    let c = a.currency.as_option().cloned().unwrap_or_default();
    format!("{n} {c}").trim().to_owned()
}

fn compound_str(
    per: &Maybe<Decimal>,
    total: &Option<Maybe<Decimal>>,
    currency: &Maybe<String>,
) -> String {
    let m = |x: &Maybe<Decimal>| {
        x.as_option()
            .map(|d| d.to_string())
            .unwrap_or_else(|| "MISSING".into())
    };
    let t = total.as_ref().map(m).unwrap_or_else(|| "None".into());
    let c = currency
        .as_option()
        .cloned()
        .unwrap_or_else(|| "MISSING".into());
    format!(
        "CompoundAmount(number_per={}, number_total={t}, currency={c})",
        m(per)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_rule_has_an_action() {
        for r in 0..RULES.len() {
            let _ = Act::from_text(r);
        }
    }
}
