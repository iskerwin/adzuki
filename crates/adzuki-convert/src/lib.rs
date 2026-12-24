//! hledger and ledger journals as Beancount (docs/convert.md).
//!
//! A journal is read as its own tool reads it ([`read`]), its amounts are worked out as that tool works them out
//! ([`book`]), and only then is it written, with nothing left to infer ([`write`]).

mod book;
mod number;
mod read;
mod write;

use std::fmt;
use std::rc::Rc;

use adzuki_core::Decimal;
use adzuki_core::data::Date;

pub use write::{Converted, Names};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialect {
    Hledger,
    Ledger,
}

impl Dialect {
    pub fn name(self) -> &'static str {
        match self {
            Self::Hledger => "hledger",
            Self::Ledger => "ledger",
        }
    }
}

/// Where something is written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct At {
    pub file: Rc<str>,
    pub line: usize,
}

impl fmt::Display for At {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.file, self.line)
    }
}

/// Why a journal isn't converted.
#[derive(Clone, Debug)]
pub struct Refusal {
    pub at: Option<At>,
    pub why: String,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.at {
            Some(at) => write!(f, "{at}: {}", self.why),
            None => f.write_str(&self.why),
        }
    }
}

pub(crate) type Res<T> = Result<T, Refusal>;

pub(crate) fn refuse<T>(at: &At, why: impl Into<String>) -> Res<T> {
    Err(Refusal {
        at: Some(at.clone()),
        why: why.into(),
    })
}

/// The journal at `path` as one Beancount file, checked to load with the same postings.
pub fn convert(path: &str, dialect: Dialect, names: &Names) -> Result<Converted, Refusal> {
    let mut journal = read::read(path, dialect)?;
    book::book(&mut journal)?;
    write::write(&journal, names)
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Amount {
    pub q: Decimal,
    /// As the journal calls it; empty when it has none.
    pub c: String,
}

/// A price or a cost, for one or for all.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Cost {
    Unit(Amount),
    Total(Amount),
}

impl Cost {
    pub fn commodity(&self) -> &str {
        match self {
            Self::Unit(a) | Self::Total(a) => &a.c,
        }
    }

    /// What `q` costs, with `q`'s sign.
    pub fn of(&self, q: Decimal) -> Amount {
        match self {
            Self::Unit(a) => Amount {
                q: a.q * q,
                c: a.c.clone(),
            },
            Self::Total(a) => Amount {
                q: if q.is_sign_negative() { -a.q } else { a.q },
                c: a.c.clone(),
            },
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Lot {
    pub price: Option<Cost>,
    pub date: Option<Date>,
    pub label: Option<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct Assertion {
    pub amount: Amount,
    pub price: Option<Cost>,
    /// `==`: nothing else is there.
    pub sole: bool,
    /// `=*`: with subaccounts.
    pub deep: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Real {
    Yes,
    /// `[account]`
    Balanced,
    /// `(account)`
    Free,
}

#[derive(Clone, Debug)]
pub(crate) struct Posting {
    pub at: At,
    pub flag: Option<char>,
    pub account: String,
    pub real: Real,
    pub amount: Option<Amount>,
    /// The amount was multiplied or divided, so hledger rounds it.
    pub rounded: bool,
    pub price: Option<Cost>,
    pub lot: Option<Lot>,
    pub assertion: Option<Assertion>,
    pub notes: Vec<String>,
    pub date: Option<Date>,
    /// Made by a rule, or for a second commodity of an empty amount.
    pub made: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Transaction {
    pub at: At,
    pub date: Date,
    pub date2: Option<Date>,
    pub flag: Option<char>,
    pub code: String,
    pub payee: Option<String>,
    pub text: String,
    pub notes: Vec<String>,
    pub postings: Vec<Posting>,
    /// The decimal places that decide whether it balances, by commodity.
    pub places: Vec<(String, u32)>,
}

/// `= account-pattern` with its postings, which ledger applies to what follows.
#[derive(Clone, Debug)]
pub(crate) struct Rule {
    pub at: At,
    pub patterns: Vec<regex::Regex>,
    pub postings: Vec<Posting>,
}

#[derive(Clone, Debug)]
pub(crate) enum Item {
    Comment(String),
    Transaction(Transaction),
    Price {
        date: Date,
        commodity: String,
        amount: Amount,
    },
    Rule(Rule),
    /// Something with no place in Beancount: what it is, and its lines.
    Left(&'static str, Vec<String>),
}

#[derive(Clone, Debug)]
pub(crate) struct Account {
    pub name: String,
    /// `type:A` and so on, or `A` by hledger's names.
    pub kind: Option<char>,
    pub notes: Vec<String>,
}

#[derive(Debug)]
pub(crate) struct Journal {
    pub dialect: Dialect,
    pub items: Vec<Item>,
    pub accounts: Vec<Account>,
    pub commodities: Vec<(String, Vec<String>)>,
    /// What was passed over without a place in the output, and where.
    pub told: Vec<(At, String)>,
}
