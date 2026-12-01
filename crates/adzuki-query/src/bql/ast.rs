//! BQL's syntax tree.

/// Bytes `start..end` of the query text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Statement {
    Select(Box<Select>),
    /// `BALANCES [AT f] [FROM …] [WHERE …]`
    Balances {
        at: Option<String>,
        from: Option<From>,
        filter: Option<Expr>,
    },
    /// `JOURNAL ["account regex"] [AT f] [FROM …]`
    Journal {
        account: Option<String>,
        at: Option<String>,
        from: Option<From>,
    },
    /// `PRINT [FROM …]`
    Print {
        from: Option<From>,
    },
    /// `CREATE TABLE name (column type, …)`
    CreateTable {
        name: String,
        columns: Vec<(String, String)>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Select {
    pub distinct: bool,
    pub targets: Targets,
    pub from: Option<From>,
    pub filter: Option<Expr>,
    pub group_by: Option<Vec<Expr>>,
    pub having: Option<Expr>,
    pub order_by: Vec<OrderBy>,
    pub limit: Option<u64>,
    pub pivot_by: Option<Vec<Expr>>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Targets {
    /// `*`
    All,
    List(Vec<Target>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub expr: Expr,
    pub alias: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OrderBy {
    pub expr: Expr,
    pub descending: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum From {
    /// `#name`
    Table(String, Span),
    /// `(SELECT …)`
    Subquery(Box<Select>),
    /// An expression over entries, then `OPEN ON`, `CLOSE [ON]`, `CLEAR`.
    Entries {
        filter: Option<Expr>,
        open: Option<Expr>,
        /// `CLOSE` alone is `Some(None)`.
        close: Option<Option<Expr>>,
        clear: bool,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ExprKind {
    /// A column or a name, as written (case kept; names are compared without case).
    Name(String),
    Literal(Literal),
    /// `f(args)`; `f(*)` has `star`.
    Call {
        name: String,
        args: Vec<Expr>,
        star: bool,
    },
    Unary(UnaryOp, Box<Expr>),
    Binary(BinaryOp, Box<Expr>, Box<Expr>),
    /// `a.name`
    Attribute(Box<Expr>, String),
    /// `a[b]`
    Subscript(Box<Expr>, Box<Expr>),
    /// `a [NOT] BETWEEN b AND c`
    Between {
        value: Box<Expr>,
        low: Box<Expr>,
        high: Box<Expr>,
        not: bool,
    },
    /// `a IS [NOT] NULL`
    IsNull(Box<Expr>, bool),
    /// `(a, b, …)`: the right side of `IN`
    Tuple(Vec<Expr>),
    /// `(a)`: kept so the name is the inner text
    Paren(Box<Expr>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Literal {
    Null,
    Bool(bool),
    /// As written.
    Int(String),
    Decimal(String),
    Str(String),
    /// `YYYY-MM-DD`
    Date(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnaryOp {
    Not,
    Neg,
    Plus,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinaryOp {
    Or,
    And,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    /// `~`
    Match,
    /// `!~`
    NotMatch,
    /// `?~`
    Matches,
    In,
    NotIn,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
}
