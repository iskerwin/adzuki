//! Types and values of the query layer.

use std::cmp::Ordering;
use std::fmt;

use std::sync::Arc;

use adzuki_core::data::{Cost, Directive, Kind};
use adzuki_core::inventory::{Inventory, Position};
use adzuki_core::{Date, Decimal};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Type {
    /// The type of `NULL` alone; any column may hold null.
    Null,
    Bool,
    Int,
    Decimal,
    Str,
    Date,
    Amount,
    Position,
    Inventory,
    /// A set of strings: tags, links, accounts.
    Set,
    // The rest of beanquery's types, by its names (see `catalog`); added after the first ones, so `Value::order`
    // keeps ordering values of different types the same way.
    /// `frozenset`: the tags and links of the entries that are not transactions.
    FrozenSet,
    /// `set[str]`: the accounts of an entry.
    StrSet,
    /// An entry's or posting's metadata.
    Dict,
    /// `metadata`: the metadata of the entries that are not transactions.
    Metadata,
    List,
    /// `relativedelta`: a calendar interval (`interval('1 month')`).
    RelativeDelta,
    /// An Open directive (the `accounts` table).
    Open,
    /// A Close directive.
    Close,
    /// A transaction (a posting's `entry`).
    Transaction,
    /// A metadata value: any type, known only when it is read.
    Object,
    /// Any type: what a function that takes anything takes, or an aggregate of anything gives.
    Any,
    /// The `*` of `count(*)`.
    Star,
    /// A position's cost (`position.cost`).
    Cost,
    /// An Open's booking method (`open.booking`).
    Booking,
}

impl Type {
    /// beanquery's name for the type.
    pub fn name(self) -> &'static str {
        match self {
            Self::Null => "NULL",
            Self::Bool => "bool",
            Self::Int => "int",
            Self::Decimal => "decimal",
            Self::Str => "str",
            Self::Date => "date",
            Self::Amount => "amount",
            Self::Position => "position",
            Self::Inventory => "inventory",
            Self::Set => "set",
            Self::FrozenSet => "frozenset",
            Self::StrSet => "set[str]",
            Self::Dict => "dict",
            Self::Metadata => "metadata",
            Self::List => "list",
            Self::RelativeDelta => "relativedelta",
            Self::Open => "open",
            Self::Close => "close",
            Self::Transaction => "transaction",
            Self::Object => "object",
            Self::Any => "any",
            Self::Star => "*",
            Self::Cost => "cost",
            Self::Booking => "booking",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Int(i64),
    Decimal(Decimal),
    Str(String),
    Date(Date),
    Amount(Decimal, String),
    Position(Position),
    Inventory(Inventory),
    /// Sorted, without repeats.
    Set(Vec<String>),
    /// Metadata as beanquery reads it: `filename`, `lineno`, then the entry's own keys in order.
    Dict(Vec<(String, Value)>),
    /// An Open's currencies.
    List(Vec<String>),
    /// A calendar interval.
    Interval(Interval),
    /// An entry: an Open, a Close or a Transaction, read through its attributes.
    Entry(Arc<Directive>),
    Cost(Cost),
    /// An Open's booking method, as Beancount names it (`STRICT`, `FIFO`, …).
    Booking(String),
}

/// `relativedelta`'s fields that BQL intervals use: years and months first, then days.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Interval {
    pub years: i64,
    pub months: i64,
    pub days: i64,
}

impl Interval {
    /// As dateutil writes it: `relativedelta(months=+1, days=+1)`, zero fields left out.
    pub fn text(&self) -> String {
        let mut parts = Vec::new();
        // dateutil folds months into years: 13 months is a year and a month
        let total = self.years * 12 + self.months;
        let (y, m) = (total / 12, total % 12);
        for (name, v) in [("years", y), ("months", m), ("days", self.days)] {
            if v != 0 {
                parts.push(format!("{name}={v:+}"));
            }
        }
        format!("relativedelta({})", parts.join(", "))
    }
}

impl Value {
    pub fn ty(&self) -> Type {
        match self {
            Self::Null => Type::Null,
            Self::Bool(_) => Type::Bool,
            Self::Int(_) => Type::Int,
            Self::Decimal(_) => Type::Decimal,
            Self::Str(_) => Type::Str,
            Self::Date(_) => Type::Date,
            Self::Amount(..) => Type::Amount,
            Self::Position(_) => Type::Position,
            Self::Inventory(_) => Type::Inventory,
            Self::Set(_) => Type::Set,
            Self::Dict(_) => Type::Dict,
            Self::List(_) => Type::List,
            Self::Interval(_) => Type::RelativeDelta,
            Self::Entry(d) => match d.kind {
                Kind::Open { .. } => Type::Open,
                Kind::Close { .. } => Type::Close,
                _ => Type::Transaction,
            },
            Self::Cost(_) => Type::Cost,
            Self::Booking(_) => Type::Booking,
        }
    }

    pub fn truthy(&self) -> bool {
        match self {
            Self::Null => false,
            Self::Bool(b) => *b,
            Self::Int(i) => *i != 0,
            Self::Decimal(d) => !d.is_zero(),
            Self::Str(s) => !s.is_empty(),
            Self::Set(s) => !s.is_empty(),
            Self::Inventory(i) => !i.is_empty(),
            _ => true,
        }
    }

    /// Ordering for `ORDER BY`, `min` and `max`: nulls first; values of different types by type.
    pub fn order(&self, other: &Self) -> Ordering {
        use Value as V;
        match (self, other) {
            (V::Null, V::Null) => Ordering::Equal,
            (V::Null, _) => Ordering::Less,
            (_, V::Null) => Ordering::Greater,
            (V::Bool(a), V::Bool(b)) => a.cmp(b),
            (V::Int(a), V::Int(b)) => a.cmp(b),
            (V::Decimal(a), V::Decimal(b)) => a.cmp_value(*b),
            (V::Int(a), V::Decimal(b)) => int_dec(*a).cmp_value(*b),
            (V::Decimal(a), V::Int(b)) => a.cmp_value(int_dec(*b)),
            (V::Str(a), V::Str(b)) => a.cmp(b),
            (V::Date(a), V::Date(b)) => a.cmp(b),
            (V::Amount(an, ac), V::Amount(bn, bc)) => ac.cmp(bc).then(an.cmp_value(*bn)),
            (V::Set(a), V::Set(b)) => a.cmp(b),
            _ => (self.ty() as u8).cmp(&(other.ty() as u8)),
        }
    }
}

/// The line Beancount gives an entry made by the conversions step: `<conversions>` line -1.
pub(crate) const MINUS_ONE: u32 = u32::MAX;

/// An entry's line as Python has it (`MINUS_ONE` is -1).
pub(crate) fn lineno(m: &adzuki_core::data::Meta) -> i64 {
    if m.line == MINUS_ONE {
        -1
    } else {
        i64::from(m.line)
    }
}

/// An integer as a decimal.
pub(crate) fn int_dec(i: i64) -> Decimal {
    Decimal::new(i < 0, u128::from(i.unsigned_abs()), 0)
}

fn cost_text(c: &Cost) -> String {
    let mut s = format!("{} {}", c.number, c.currency);
    if let Some(d) = c.date {
        s.push_str(&format!(", {d}"));
    }
    if let Some(l) = &c.label {
        s.push_str(&format!(", \"{l}\""));
    }
    s
}

pub(crate) fn position_text(p: &Position) -> String {
    match &p.cost {
        Some(c) => format!("{} {} {{{}}}", p.number, p.currency, cost_text(c)),
        None => format!("{} {}", p.number, p.currency),
    }
}

/// As beanquery prints values with `str()`: an inventory is its positions in parentheses.
impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Null => f.write_str("None"),
            Self::Bool(b) => f.write_str(if *b { "True" } else { "False" }),
            Self::Int(i) => write!(f, "{i}"),
            Self::Decimal(d) => write!(f, "{d}"),
            Self::Str(s) => f.write_str(s),
            Self::Date(d) => write!(f, "{d}"),
            Self::Amount(n, c) => write!(f, "{n} {c}"),
            Self::Position(p) => f.write_str(&position_text(p)),
            Self::Inventory(i) => write!(
                f,
                "({})",
                i.iter().map(position_text).collect::<Vec<_>>().join(", ")
            ),
            Self::Set(s) | Self::List(s) => write!(f, "{}", s.join(", ")),
            Self::Dict(d) => write!(
                f,
                "{{{}}}",
                d.iter()
                    .map(|(k, v)| format!("{k}: {v}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Self::Interval(i) => f.write_str(&i.text()),
            Self::Entry(d) => write!(f, "{} {}:{}", d.type_name(), d.meta.file, lineno(&d.meta)),
            Self::Cost(c) => f.write_str(&cost_text(c)),
            Self::Booking(b) => write!(f, "Booking.{b}"),
        }
    }
}
