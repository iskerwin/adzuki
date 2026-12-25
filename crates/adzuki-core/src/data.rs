//! The ledger data model, field for field the namedtuples of
//! `beancount.core.data`, so dumps compare one to one.
//!
//! Before booking, numbers and currencies may be missing (Python's
//! `MISSING`); [`Maybe`] carries that. After booking they never are.

use std::collections::BTreeSet;
use std::fmt;

use crate::{Decimal, Span};

/// A calendar date in 1..=9999.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Date {
    pub year: u16,
    pub month: u8,
    pub day: u8,
}

impl Date {
    /// `date + timedelta(days=1)`; `None` past 9999-12-31 (Python's `OverflowError`).
    pub fn next_day(self) -> Option<Self> {
        let (y, m, d) = (
            i64::from(self.year),
            i64::from(self.month),
            i64::from(self.day),
        );
        Date::new(y, m, d + 1)
            .or_else(|| Date::new(y, m + 1, 1))
            .or_else(|| Date::new(y + 1, 1, 1))
    }

    /// Days since 0001-01-01 (Python's `date.toordinal() - 1`).
    pub fn ordinal(self) -> i64 {
        let (y, m, day) = (
            i64::from(self.year),
            i64::from(self.month),
            i64::from(self.day),
        );
        let (y2, m2) = if m <= 2 { (y - 1, m + 12) } else { (y, m) };
        365 * y2 + y2 / 4 - y2 / 100 + y2 / 400 + (153 * (m2 - 3) + 2) / 5 + day - 307
    }

    /// The date `n` days after 0001-01-01; `None` outside 1..=9999.
    pub fn from_ordinal(n: i64) -> Option<Self> {
        // civil-from-days, with day 0 at 0000-03-01
        let z = n + 306;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let y = yoe + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        Self::new(if m <= 2 { y + 1 } else { y }, m, d)
    }

    /// `date + timedelta(days=n)`; `None` outside 1..=9999.
    pub fn add_days(self, n: i64) -> Option<Self> {
        Self::from_ordinal(self.ordinal() + n)
    }

    /// Today's date in UTC: local midnight isn't known without a time zone library.
    pub fn today_utc() -> Self {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        let epoch = Self {
            year: 1970,
            month: 1,
            day: 1,
        };
        epoch.add_days(secs.div_euclid(86_400)).unwrap_or(epoch)
    }

    /// Python's `date.weekday()`: Monday 0 … Sunday 6.
    pub fn weekday(self) -> i64 {
        self.ordinal().rem_euclid(7)
    }

    /// A valid date, or `None` (Python's `datetime.date` rules).
    pub fn new(year: i64, month: i64, day: i64) -> Option<Self> {
        if !(1..=9999).contains(&year) || !(1..=12).contains(&month) {
            return None;
        }
        let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
        let days = match month {
            4 | 6 | 9 | 11 => 30,
            2 if leap => 29,
            2 => 28,
            _ => 31,
        };
        (1..=days).contains(&day).then_some(Self {
            year: year as u16,
            month: month as u8,
            day: day as u8,
        })
    }
}

impl fmt::Display for Date {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

impl fmt::Debug for Date {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self}")
    }
}

/// A value that may be Python's `MISSING` before booking.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Maybe<T> {
    Missing,
    Some(T),
}

impl<T> Maybe<T> {
    pub fn as_option(&self) -> Option<&T> {
        match self {
            Self::Missing => None,
            Self::Some(v) => Some(v),
        }
    }
}

/// `Amount(number, currency)`. Both parts may be missing before booking.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Amount {
    pub number: Maybe<Decimal>,
    pub currency: Maybe<String>,
}

impl Amount {
    pub fn new(number: Decimal, currency: impl Into<String>) -> Self {
        Self {
            number: Maybe::Some(number),
            currency: Maybe::Some(currency.into()),
        }
    }
}

/// `CostSpec`: the `{...}` of a posting as written.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct CostSpec {
    pub number_per: Maybe<Decimal>,
    /// `None` when no `#` part was written.
    pub number_total: Option<Maybe<Decimal>>,
    pub currency: Maybe<String>,
    pub date: Option<Date>,
    pub label: Option<String>,
    pub merge: bool,
}

/// `Cost`: a lot's cost after booking. Equality is numeric on `number`, as
/// Python's namedtuple equality is.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Cost {
    pub number: Decimal,
    pub currency: String,
    /// `None` only for a lot whose units were interpolated (Python leaves it so).
    pub date: Option<Date>,
    pub label: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PostingCost {
    Spec(CostSpec),
    Cost(Cost),
}

/// The tolerances booking infers for a transaction (`meta["__tolerances__"]`):
/// per currency, and the `*` default for any other.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tolerances {
    pub per_currency: Vec<(String, Decimal)>,
    pub default: Decimal,
}

impl Tolerances {
    /// `ImmutableDictWithDefault.get`.
    pub fn get(&self, currency: &str) -> Decimal {
        self.per_currency
            .iter()
            .find(|(c, _)| c == currency)
            .map_or(self.default, |(_, t)| *t)
    }
}

/// A metadata value. Python keeps the object; adzuki keeps the kind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MetaValue {
    /// Strings, currencies and tags: all `str` in Python.
    Str(String),
    /// Also a `str` in Python, but interned: equal accounts are one object,
    /// which matters for duplicate-key detection.
    Account(String),
    Number(Decimal),
    Date(Date),
    Bool(bool),
    Null,
    Amount(Amount),
    /// `__tolerances__`, set by booking.
    Tolerances(Tolerances),
}

/// User metadata in insertion order. `filename` and `lineno` are not
/// stored here: they come from [`Meta::file`] and [`Meta::line`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Meta {
    /// Shared by every entry of a file.
    pub file: std::sync::Arc<str>,
    pub line: u32,
    pub entries: Vec<(String, MetaValue)>,
}

impl Meta {
    pub fn new(file: impl Into<std::sync::Arc<str>>, line: u32) -> Self {
        Self {
            file: file.into(),
            line,
            entries: Vec::new(),
        }
    }

    pub fn get(&self, key: &str) -> Option<&MetaValue> {
        self.entries.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    /// Set `key`, replacing an earlier value in place (Python dict semantics).
    pub fn insert(&mut self, key: String, value: MetaValue) {
        match self.entries.iter_mut().find(|(k, _)| *k == key) {
            Some(slot) => slot.1 = value,
            None => self.entries.push((key, value)),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Booking {
    Strict,
    StrictWithSize,
    None,
    Average,
    Fifo,
    Lifo,
    Hifo,
}

impl Booking {
    pub const ALL: [Booking; 7] = [
        Booking::Strict,
        Booking::StrictWithSize,
        Booking::None,
        Booking::Average,
        Booking::Fifo,
        Booking::Lifo,
        Booking::Hifo,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Strict => "STRICT",
            Self::StrictWithSize => "STRICT_WITH_SIZE",
            Self::None => "NONE",
            Self::Average => "AVERAGE",
            Self::Fifo => "FIFO",
            Self::Lifo => "LIFO",
            Self::Hifo => "HIFO",
        }
    }

    /// `Booking[name]`: exact, case-sensitive.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|b| b.name() == name)
    }
}

/// The type of a custom directive value, as Python records it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CustomType {
    Str,
    Decimal,
    Date,
    Bool,
    Amount,
    /// `beancount.core.account.TYPE`.
    Account,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Posting {
    pub account: String,
    /// `None` is Python's `MISSING` for the whole amount.
    pub units: Option<Amount>,
    pub cost: Option<PostingCost>,
    pub price: Option<Amount>,
    pub flag: Option<char>,
    /// `None` only for a posting a plugin made without metadata.
    pub meta: Option<Meta>,
    pub span: Span,
}

impl Posting {
    /// Where errors about this posting point: its metadata, or nowhere.
    pub fn source(&self) -> &Meta {
        static NOWHERE: std::sync::LazyLock<Meta> = std::sync::LazyLock::new(|| Meta::new("", 0));
        self.meta.as_ref().unwrap_or(&NOWHERE)
    }

    pub fn meta_get(&self, key: &str) -> Option<&MetaValue> {
        self.meta.as_ref().and_then(|m| m.get(key))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Open {
        account: String,
        currencies: Option<Vec<String>>,
        booking: Option<Booking>,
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
        tolerance: Option<Decimal>,
        diff_amount: Option<Amount>,
    },
    Transaction {
        flag: char,
        payee: Option<String>,
        narration: String,
        tags: BTreeSet<String>,
        links: BTreeSet<String>,
        postings: Vec<Posting>,
    },
    Note {
        account: String,
        comment: String,
        tags: BTreeSet<String>,
        links: BTreeSet<String>,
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
        tags: BTreeSet<String>,
        links: BTreeSet<String>,
    },
    /// `values` is `None` when the directive has none (Python keeps `None`, not `[]`).
    Custom {
        kind: String,
        values: Option<Vec<(MetaValue, CustomType)>>,
    },
}

/// One dated directive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Directive {
    pub date: Date,
    pub meta: Meta,
    pub kind: Kind,
    /// Source range, from the date to the end of the last line that belongs to it.
    pub span: Span,
}

impl Directive {
    /// Python's class name.
    pub fn type_name(&self) -> &'static str {
        match self.kind {
            Kind::Open { .. } => "Open",
            Kind::Close { .. } => "Close",
            Kind::Commodity { .. } => "Commodity",
            Kind::Pad { .. } => "Pad",
            Kind::Balance { .. } => "Balance",
            Kind::Transaction { .. } => "Transaction",
            Kind::Note { .. } => "Note",
            Kind::Event { .. } => "Event",
            Kind::Query { .. } => "Query",
            Kind::Price { .. } => "Price",
            Kind::Document { .. } => "Document",
            Kind::Custom { .. } => "Custom",
        }
    }

    /// `data.entry_sortkey`: date, then Open, Balance, others, Document, Close,
    /// then line. Sorting with this must be stable, as Python's is.
    pub fn sort_key(&self) -> (Date, i8, u32) {
        let order = match self.kind {
            Kind::Open { .. } => -2,
            Kind::Balance { .. } => -1,
            Kind::Document { .. } => 1,
            Kind::Close { .. } => 2,
            _ => 0,
        };
        (self.date, order, self.meta.line)
    }
}

/// The error classes Beancount reports, by Python class name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ErrorKind {
    LexerError,
    ParserError,
    ParserSyntaxError,
    DeprecatedError,
    LoadError,
    BookingError,
    CategorizationError,
    ReductionError,
    AmbiguousMatchError,
    InterpolationError,
    DocumentError,
    PadError,
    BalanceError,
    ValidationError,
    CheckCommodityError,
    ConfigError,
    CompareError,
    UnusedAccountError,
    OneCommodityError,
    SellGainsError,
    UniquePricesError,
    LeafOnlyError,
    CoherentCostError,
    CommodityError,
    MatchBasisError,
    /// A WASM plugin's own (docs/extensions.md).
    PluginError,
}

impl ErrorKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::LexerError => "LexerError",
            Self::ParserError => "ParserError",
            Self::ParserSyntaxError => "ParserSyntaxError",
            Self::DeprecatedError => "DeprecatedError",
            Self::LoadError => "LoadError",
            Self::BookingError => "BookingError",
            Self::CategorizationError => "CategorizationError",
            Self::ReductionError => "ReductionError",
            Self::AmbiguousMatchError => "AmbiguousMatchError",
            Self::InterpolationError => "InterpolationError",
            Self::DocumentError => "DocumentError",
            Self::PadError => "PadError",
            Self::BalanceError => "BalanceError",
            Self::ValidationError => "ValidationError",
            Self::CheckCommodityError => "CheckCommodityError",
            Self::ConfigError => "ConfigError",
            Self::CompareError => "CompareError",
            Self::UnusedAccountError => "UnusedAccountError",
            Self::OneCommodityError => "OneCommodityError",
            Self::SellGainsError => "SellGainsError",
            Self::UniquePricesError => "UniquePricesError",
            Self::LeafOnlyError => "LeafOnlyError",
            Self::CoherentCostError => "CoherentCostError",
            Self::CommodityError => "CommodityError",
            Self::MatchBasisError => "MatchBasisError",
            Self::PluginError => "PluginError",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub kind: ErrorKind,
    /// The file it is reported against, or `<load>` for load errors.
    pub file: String,
    pub line: u32,
    pub message: String,
}
