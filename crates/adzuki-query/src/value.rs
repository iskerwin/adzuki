//! Types and values of the query layer.

use std::cmp::Ordering;
use std::collections::BTreeSet;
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
    /// A Python list: an Open's currencies, a list of literals, a subquery's column.
    List(Vec<Value>),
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
            (V::Position(a), V::Position(b)) => position_order(a, b),
            (V::Inventory(a), V::Inventory(b)) => inventory_order(a, b),
            _ => (self.ty() as u8).cmp(&(other.ty() as u8)),
        }
    }
}

impl Value {
    /// Python's `==`: numbers by value, sets whatever their order, an inventory by its positions.
    pub(crate) fn py_eq(&self, other: &Self) -> bool {
        use Value as V;
        match (self, other) {
            (V::Null, V::Null) => true,
            (V::Null, _) | (_, V::Null) => false,
            (V::Set(a), V::Set(b)) => {
                let (x, y): (BTreeSet<&String>, BTreeSet<&String>) =
                    (a.iter().collect(), b.iter().collect());
                x == y
            }
            (V::List(a), V::List(b)) => {
                a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.py_eq(y))
            }
            (V::Amount(an, ac), V::Amount(bn, bc)) => ac == bc && an.cmp_value(*bn).is_eq(),
            (V::Position(a), V::Position(b)) => position_eq(a, b),
            (V::Inventory(a), V::Inventory(b)) => {
                a.iter().count() == b.iter().count()
                    && a.iter().all(|p| b.iter().any(|q| position_eq(p, q)))
            }
            _ => self.order(other).is_eq(),
        }
    }

    /// Python's `<`, with beanquery's NULL first: a set is less than its proper supersets only, an inventory as
    /// `Inventory.__lt__`.
    pub(crate) fn py_lt(&self, other: &Self) -> bool {
        use Value as V;
        match (self, other) {
            (V::Null, V::Null) => false,
            (V::Null, _) => true,
            (_, V::Null) => false,
            (V::Set(a), V::Set(b)) => {
                let (x, y): (BTreeSet<&String>, BTreeSet<&String>) =
                    (a.iter().collect(), b.iter().collect());
                x.len() < y.len() && x.is_subset(&y)
            }
            // the first pair not equal decides; else the shorter
            (V::List(a), V::List(b)) => match a.iter().zip(b).find(|(x, y)| !x.py_eq(y)) {
                Some((x, y)) => x.py_lt(y),
                None => a.len() < b.len(),
            },
            _ => self.order(other).is_lt(),
        }
    }
}

impl Value {
    /// Python's `>`. Amounts and positions are named tuples that define only `<` (by sort key), so `>` compares their
    /// fields in order: number, currency, then the cost (a position with a cost against one without can't be ordered
    /// in Python; here it is not greater). Anything else is `other < self`.
    pub(crate) fn py_gt(&self, other: &Self) -> bool {
        use Value as V;
        let amount = |(n, c): (Decimal, &str), (m, d): (Decimal, &str)| match n.cmp_value(m) {
            Ordering::Equal => c.cmp(d),
            o => o,
        };
        match (self, other) {
            (V::Amount(n, c), V::Amount(m, d)) => amount((*n, c), (*m, d)).is_gt(),
            (V::Position(a), V::Position(b)) => {
                match amount((a.number, &a.currency), (b.number, &b.currency)) {
                    Ordering::Equal => match (&a.cost, &b.cost) {
                        (Some(x), Some(y)) => {
                            amount((x.number, &x.currency), (y.number, &y.currency))
                                .then_with(|| x.date.cmp(&y.date))
                                .then_with(|| x.label.cmp(&y.label))
                                .is_gt()
                        }
                        _ => false,
                    },
                    o => o.is_gt(),
                }
            }
            _ => other.py_lt(self),
        }
    }
}

/// Beancount's `Position.sortkey()`: the common currencies first (others by the length of their name, not the name),
/// then the cost's number and currency, then the units.
fn sortkey(p: &Position) -> (usize, Decimal, &str, Decimal) {
    const ORDER: [&str; 8] = ["USD", "EUR", "JPY", "CAD", "GBP", "AUD", "NZD", "CHF"];
    let rank = ORDER
        .iter()
        .position(|c| *c == p.currency)
        .unwrap_or(ORDER.len() + p.currency.chars().count());
    let (cn, cc) = p
        .cost
        .as_ref()
        .map_or((Decimal::ZERO, ""), |c| (c.number, c.currency.as_str()));
    (rank, cn, cc, p.number)
}

fn position_order(a: &Position, b: &Position) -> Ordering {
    let (x, y) = (sortkey(a), sortkey(b));
    x.0.cmp(&y.0)
        .then(x.1.cmp_value(y.1))
        .then(x.2.cmp(y.2))
        .then(x.3.cmp_value(y.3))
}

/// Python's `==` on positions: units and cost, numbers by value.
fn position_eq(a: &Position, b: &Position) -> bool {
    a.currency == b.currency
        && a.number.cmp_value(b.number).is_eq()
        && match (&a.cost, &b.cost) {
            (None, None) => true,
            (Some(x), Some(y)) => {
                x.number.cmp_value(y.number).is_eq()
                    && x.currency == y.currency
                    && x.date == y.date
                    && x.label == y.label
            }
            _ => false,
        }
}

/// An inventory's positions as Python's `sorted()` gives them: by sort key, ties in the inventory's order.
pub(crate) fn sorted_positions(i: &Inventory) -> Vec<&Position> {
    let mut ps: Vec<&Position> = i.iter().collect();
    ps.sort_by(|a, b| position_order(a, b));
    ps
}

/// Beancount's `Inventory.__lt__`, `sorted(a) < sorted(b)`: the first pair of positions that aren't equal decides,
/// by sort key (unequal positions with the same key leave the inventories unordered); else the shorter is first.
fn inventory_order(a: &Inventory, b: &Inventory) -> Ordering {
    let (x, y) = (sorted_positions(a), sorted_positions(b));
    for (p, q) in x.iter().zip(&y) {
        if !position_eq(p, q) {
            return position_order(p, q);
        }
    }
    x.len().cmp(&y.len())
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
    let mut s = format!("{} {}", c.number.to_fixed(), c.currency);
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
        Some(c) => format!(
            "{} {} {{{}}}",
            p.number.to_fixed(),
            p.currency,
            cost_text(c)
        ),
        None => format!("{} {}", p.number.to_fixed(), p.currency),
    }
}

/// Python's `str()` of a value.
pub(crate) fn py_str(v: &Value) -> String {
    v.to_string()
}

/// Python's `repr()` of a value.
pub(crate) fn py_repr(v: &Value) -> String {
    match v {
        Value::Str(s) => quote(s),
        Value::Decimal(d) => format!("Decimal('{d}')"),
        Value::Date(d) => format!("datetime.date({}, {}, {})", d.year, d.month, d.day),
        Value::Booking(b) => format!("<Booking.{b}: '{b}'>"),
        other => other.to_string(),
    }
}

/// Python's `repr()` of a set of strings, sorted (deviation 16): a `frozenset`, or a `set`.
pub(crate) fn set_repr(items: &[String], frozen: bool) -> String {
    let mut items: Vec<String> = items.iter().map(|s| quote(s)).collect();
    items.sort();
    match (items.is_empty(), frozen) {
        (true, true) => "frozenset()".into(),
        (true, false) => "set()".into(),
        (false, true) => format!("frozenset({{{}}})", items.join(", ")),
        (false, false) => format!("{{{}}}", items.join(", ")),
    }
}

/// Python's `repr()` of a string: in single quotes unless it has one and no double quote; backslashes, the quote,
/// and characters that don't print escaped.
pub(crate) fn quote(s: &str) -> String {
    let q = if s.contains('\'') && !s.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::with_capacity(s.len() + 2);
    out.push(q);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c if c == q => {
                out.push('\\');
                out.push(c);
            }
            c if printable(c) => out.push(c),
            c if (c as u32) <= 0xff => out.push_str(&format!("\\x{:02x}", c as u32)),
            c if (c as u32) <= 0xffff => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push_str(&format!("\\U{:08x}", c as u32)),
        }
    }
    out.push(q);
    out
}

/// Python's `str.isprintable()` for one character: not a control or format character, and no space but ' '.
fn printable(c: char) -> bool {
    !(c.is_control()
        || (c.is_whitespace() && c != ' ')
        || matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2064}' | '\u{feff}'))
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
            // Beancount writes an amount's number in fixed point
            Self::Amount(n, c) => write!(f, "{} {c}", n.to_fixed()),
            Self::Position(p) => f.write_str(&position_text(p)),
            // as Python's `str(Inventory)`: the positions sorted
            Self::Inventory(i) => write!(
                f,
                "({})",
                sorted_positions(i)
                    .into_iter()
                    .map(position_text)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            // a set of strings is an entry's tags or links, a frozenset in Python
            Self::Set(s) => f.write_str(&set_repr(s, true)),
            Self::List(s) => {
                let items: Vec<String> = s.iter().map(py_repr).collect();
                write!(f, "[{}]", items.join(", "))
            }
            Self::Dict(d) => write!(
                f,
                "{{{}}}",
                d.iter()
                    .map(|(k, v)| format!("{}: {}", quote(k), py_repr(v)))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Self::Interval(i) => f.write_str(&i.text()),
            Self::Entry(d) => f.write_str(&crate::exec::entry_repr(d)),
            Self::Cost(c) => write!(
                f,
                "Cost(number={}, currency={}, date={}, label={})",
                py_repr(&Self::Decimal(c.number)),
                quote(&c.currency),
                c.date
                    .map_or_else(|| "None".to_owned(), |d| py_repr(&Self::Date(d))),
                c.label.as_deref().map_or_else(|| "None".to_owned(), quote)
            ),
            Self::Booking(b) => write!(f, "Booking.{b}"),
        }
    }
}
