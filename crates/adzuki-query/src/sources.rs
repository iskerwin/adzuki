//! What queries read: rows and their typed columns.

use adzuki_core::Decimal;
use adzuki_core::data::{Directive, Kind, Maybe, Posting, PostingCost};
use adzuki_core::inventory::Position;
use adzuki_engine::Parsed;

use crate::value::{Type, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// One row per posting of every transaction, in date order (beanquery's `postings`).
    Postings,
    /// One row per entry (beanquery's `entries`).
    Entries,
}

const POSTINGS: &[(&str, Type)] = &[
    ("type", Type::Str),
    ("date", Type::Date),
    ("year", Type::Int),
    ("month", Type::Int),
    ("day", Type::Int),
    ("filename", Type::Str),
    ("lineno", Type::Int),
    ("location", Type::Str),
    ("flag", Type::Str),
    ("payee", Type::Str),
    ("narration", Type::Str),
    ("description", Type::Str),
    ("tags", Type::Set),
    ("links", Type::Set),
    ("posting_flag", Type::Str),
    ("account", Type::Str),
    ("other_accounts", Type::Set),
    ("number", Type::Decimal),
    ("currency", Type::Str),
    ("cost_number", Type::Decimal),
    ("cost_currency", Type::Str),
    ("cost_date", Type::Date),
    ("cost_label", Type::Str),
    ("position", Type::Position),
    ("price", Type::Amount),
    ("weight", Type::Amount),
    ("balance", Type::Inventory),
    ("accounts", Type::Set),
];

const ENTRIES: &[(&str, Type)] = &[
    ("type", Type::Str),
    ("filename", Type::Str),
    ("lineno", Type::Int),
    ("date", Type::Date),
    ("year", Type::Int),
    ("month", Type::Int),
    ("day", Type::Int),
    ("flag", Type::Str),
    ("payee", Type::Str),
    ("narration", Type::Str),
    ("description", Type::Str),
    ("tags", Type::Set),
    ("links", Type::Set),
    ("accounts", Type::Set),
];

impl Source {
    pub fn columns(self) -> &'static [(&'static str, Type)] {
        match self {
            Self::Postings => POSTINGS,
            Self::Entries => ENTRIES,
        }
    }

    pub(crate) fn rows(self, ledger: &Parsed) -> Vec<Row<'_>> {
        let ds = &ledger.directives;
        match self {
            Self::Postings => ds
                .iter()
                .filter_map(|d| match &d.kind {
                    Kind::Transaction { postings, .. } => Some(postings.iter().map(move |p| Row {
                        entry: d,
                        posting: Some(p),
                    })),
                    _ => None,
                })
                .flatten()
                .collect(),
            Self::Entries => ds
                .iter()
                .map(|d| Row {
                    entry: d,
                    posting: None,
                })
                .collect(),
        }
    }
}

pub(crate) struct Row<'a> {
    pub entry: &'a Directive,
    pub posting: Option<&'a Posting>,
}

fn some_str(m: &Maybe<String>) -> Option<&str> {
    match m {
        Maybe::Some(s) => Some(s),
        _ => None,
    }
}

fn some_num(m: &Maybe<Decimal>) -> Option<Decimal> {
    match m {
        Maybe::Some(n) => Some(*n),
        _ => None,
    }
}

fn set(v: impl IntoIterator<Item = String>) -> Value {
    let mut v: Vec<String> = v.into_iter().collect();
    v.sort();
    v.dedup();
    Value::Set(v)
}

fn opt<T>(o: Option<T>, f: impl FnOnce(T) -> Value) -> Value {
    o.map_or(Value::Null, f)
}

/// The posting's units and cost as a position, when its amount is complete.
pub(crate) fn position(p: &Posting) -> Option<Position> {
    let u = p.units.as_ref()?;
    let cost = match &p.cost {
        Some(PostingCost::Cost(c)) => Some(c.clone()),
        _ => None,
    };
    Some(Position {
        number: some_num(&u.number)?,
        currency: some_str(&u.currency)?.to_owned(),
        cost,
    })
}

/// `convert.get_weight`: at cost, else at price, else the units.
fn weight(p: &Posting) -> Option<(Decimal, String)> {
    let pos = position(p)?;
    if let Some(c) = &pos.cost {
        return Some((pos.number * c.number, c.currency.clone()));
    }
    if let Some(pr) = &p.price
        && let (Some(n), Some(c)) = (some_num(&pr.number), some_str(&pr.currency))
    {
        return Some((pos.number * n, c.to_owned()));
    }
    Some((pos.number, pos.currency))
}

impl Row<'_> {
    /// The value of the source's column `name`; `None` for a column it doesn't have. `balance` is filled in by the
    /// evaluator.
    pub(crate) fn get(&self, name: &str) -> Option<Value> {
        let d = self.entry;
        let txn = match &d.kind {
            Kind::Transaction {
                flag,
                payee,
                narration,
                tags,
                links,
                postings,
            } => Some((flag, payee, narration, tags, links, postings)),
            _ => None,
        };
        let entry_accounts = || -> Vec<String> {
            match &d.kind {
                Kind::Transaction { postings, .. } => {
                    postings.iter().map(|p| p.account.clone()).collect()
                }
                Kind::Open { account, .. }
                | Kind::Close { account }
                | Kind::Balance { account, .. }
                | Kind::Note { account, .. }
                | Kind::Document { account, .. } => vec![account.clone()],
                Kind::Pad {
                    account,
                    source_account,
                } => vec![account.clone(), source_account.clone()],
                _ => Vec::new(),
            }
        };
        let meta = self
            .posting
            .and_then(|p| p.meta.as_ref())
            .unwrap_or(&d.meta);
        Some(match name {
            "type" => Value::Str(d.type_name().to_lowercase()),
            "date" => Value::Date(d.date),
            "year" => Value::Int(i64::from(d.date.year)),
            "month" => Value::Int(i64::from(d.date.month)),
            "day" => Value::Int(i64::from(d.date.day)),
            "filename" => Value::Str(meta.file.to_string()),
            "lineno" => Value::Int(i64::from(meta.line)),
            "location" => Value::Str(format!("{}:{}:", meta.file, meta.line)),
            "flag" => opt(txn, |t| Value::Str(t.0.to_string())),
            "payee" => opt(txn.and_then(|t| t.1.clone()), Value::Str),
            "narration" => opt(txn, |t| Value::Str(t.2.clone())),
            "description" => opt(txn, |t| {
                Value::Str(match t.1 {
                    Some(p) if !p.is_empty() => format!("{p} | {}", t.2),
                    _ => t.2.clone(),
                })
            }),
            "tags" => txn.map_or_else(
                || match &d.kind {
                    Kind::Note { tags, .. } | Kind::Document { tags, .. } => {
                        set(tags.iter().cloned())
                    }
                    _ => Value::Null,
                },
                |t| set(t.3.iter().cloned()),
            ),
            "links" => txn.map_or_else(
                || match &d.kind {
                    Kind::Note { links, .. } | Kind::Document { links, .. } => {
                        set(links.iter().cloned())
                    }
                    _ => Value::Null,
                },
                |t| set(t.4.iter().cloned()),
            ),
            "accounts" => set(entry_accounts()),
            _ => {
                let p = self.posting?;
                let pos = position(p);
                let cost = pos.as_ref().and_then(|p| p.cost.clone());
                match name {
                    "posting_flag" => opt(p.flag, |f| Value::Str(f.to_string())),
                    "account" => Value::Str(p.account.clone()),
                    "other_accounts" => {
                        let all = txn.map_or(&[][..], |t| t.5.as_slice());
                        // every other posting's account: this one's too when another posting uses it
                        set(all
                            .iter()
                            .filter(|q| !std::ptr::eq(*q, p))
                            .map(|q| q.account.clone()))
                    }
                    "number" => opt(pos.as_ref(), |p| Value::Decimal(p.number)),
                    "currency" => opt(pos.as_ref(), |p| Value::Str(p.currency.clone())),
                    "cost_number" => opt(cost.as_ref(), |c| Value::Decimal(c.number)),
                    "cost_currency" => opt(cost.as_ref(), |c| Value::Str(c.currency.clone())),
                    "cost_date" => opt(cost.as_ref().and_then(|c| c.date), Value::Date),
                    // as beanquery: empty without a cost, null for a cost without a label
                    "cost_label" => match &cost {
                        None => Value::Str(String::new()),
                        Some(c) => opt(c.label.clone(), Value::Str),
                    },
                    "position" => opt(pos, Value::Position),
                    "price" => opt(
                        p.price.as_ref().and_then(|a| {
                            Some((some_num(&a.number)?, some_str(&a.currency)?.to_owned()))
                        }),
                        |(n, c)| Value::Amount(n, c),
                    ),
                    "weight" => opt(weight(p), |(n, c)| Value::Amount(n, c)),
                    _ => return None,
                }
            }
        })
    }
}
