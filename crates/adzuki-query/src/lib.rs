//! The typed query layer: what BQL (M4), the reports, Rava and the apps all run on.
//!
//! A [`Query`] reads rows from a [`Source`] (postings, entries), keeps those its `filter` passes, and projects them
//! through typed [`Expr`]essions, grouping when any of them aggregates. [`Query::columns`] gives the result's types
//! before anything runs; [`run`] gives a [`Table`]. BQL is a parser to this; nothing else evaluates queries.
//!
//! Semantics follow beanquery 0.2.0 where it defines them (checked by `oracle/query_check.py`).

pub mod bql;
pub mod catalog;
mod eval;
mod sources;
mod value;

pub use eval::run;
pub use sources::Source;
pub use value::{Type, Value};

#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    /// A column of the source, by name.
    Column(String),
    Literal(Value),
    /// A scalar function, by name (see [`functions`]).
    Call(String, Vec<Expr>),
    Unary(UnOp, Box<Expr>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
    /// An aggregate over the rows of a group; `None` is `count(*)`.
    Agg(Agg, Option<Box<Expr>>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnOp {
    Not,
    Neg,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    /// Regular expression search (`~`).
    Match,
    /// Membership of a value in a set (`IN`).
    In,
    And,
    Or,
    Add,
    Sub,
    Mul,
    Div,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Agg {
    Count,
    Sum,
    First,
    Last,
    Min,
    Max,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub expr: Expr,
    /// The column's name; the expression's text when `None`.
    pub name: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Query {
    pub source: Source,
    pub select: Vec<Target>,
    pub filter: Option<Expr>,
    /// Indexes into `select`. Empty with an aggregate in `select`: one group of every row.
    pub group_by: Vec<usize>,
    /// Expressions over the same rows as `select` (aggregates allowed when grouping), and whether descending.
    pub order_by: Vec<(Expr, bool)>,
    pub limit: Option<usize>,
}

impl Query {
    pub fn new(source: Source, select: Vec<Target>) -> Self {
        Self {
            source,
            select,
            filter: None,
            group_by: Vec::new(),
            order_by: Vec::new(),
            limit: None,
        }
    }

    /// The result's columns, or why the query can't run.
    pub fn columns(&self) -> Result<Vec<Column>, QueryError> {
        eval::check(self)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Column {
    pub name: String,
    pub ty: Type,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    pub columns: Vec<Column>,
    pub rows: Vec<Vec<Value>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QueryError {
    UnknownColumn(String),
    UnknownFunction(String),
    /// A function or operator given arguments of types it doesn't take.
    Types(String),
    /// A selected column neither aggregated nor grouped by.
    NotGrouped(String),
    Regex(String),
}

impl std::fmt::Display for QueryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownColumn(c) => write!(f, "unknown column {c}"),
            Self::UnknownFunction(c) => write!(f, "unknown function {c}"),
            Self::Types(m) => f.write_str(m),
            Self::NotGrouped(c) => write!(f, "{c} must be aggregated or in GROUP BY"),
            Self::Regex(m) => write!(f, "invalid regular expression: {m}"),
        }
    }
}

impl std::error::Error for QueryError {}

/// The scalar functions, with the argument types each takes and the type it returns.
pub fn functions() -> &'static [(&'static str, &'static [Type], Type)] {
    eval::FUNCTIONS
}
