//! BQL's syntax tree to a typed [`Plan`]: names resolved against the catalog, every function and operator matched to
//! one of its signatures, aggregates and grouping checked, each target named. The rules are beanquery 0.2.0's, as its
//! answers show them (`oracle/query_dump.py`):
//!
//! - A function argument matches a parameter of its own type, of a type it is a kind of (`metadata` is a `dict`),
//!   or `any`; an `object` argument (a metadata value) only an `object` or `any` parameter. Signatures are tried in
//!   the catalog's order.
//! - An operator with one `object` operand reads it as the other operand's type, as `decimal` when that is `int`.
//! - `NULL` matches only `any`.
//! - A column is named by the text it was written with, outer parentheses and unary `+` left out; a bare column by
//!   its own name.
//! - Without `GROUP BY`, a query with aggregates groups by its other targets.

use crate::bql::{self, BinaryOp, ExprKind, Literal, Span, Statement, UnaryOp};
use crate::catalog::{self, FUNCTIONS, OPERATORS, Op};
use crate::value::{Type, Value};
use adzuki_core::{Date, Decimal};

/// Why a query can't run, as beanquery reports it: a syntax error or a compilation error, and where.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub kind: ErrorKind,
    /// Bytes of the query text; beanquery gives none for some compilation errors.
    pub span: Option<Span>,
    pub message: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    Parse,
    Compile,
}

impl ErrorKind {
    /// beanquery's class name for it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Parse => "ParseError",
            Self::Compile => "CompilationError",
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

fn err(span: Option<Span>, message: impl Into<String>) -> Error {
    Error {
        kind: ErrorKind::Compile,
        span,
        message: message.into(),
    }
}

/// A typed expression.
#[derive(Clone, Debug, PartialEq)]
pub struct Typed {
    pub node: Node,
    pub ty: Type,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    /// A column of the table read, by its index.
    Column(usize),
    Const(Value),
    /// A function, by its index in [`FUNCTIONS`]; not an aggregate.
    Func(usize, Vec<Typed>),
    /// An operator, by its index in [`OPERATORS`].
    Op(usize, Vec<Typed>),
    /// A metadata value read as `ty` (an operator's `object` operand).
    Cast(Box<Typed>),
    And(Box<Typed>, Box<Typed>),
    Or(Box<Typed>, Box<Typed>),
    /// `(a, b, …)`, the right side of `IN`.
    List(Vec<Typed>),
    /// An attribute of a structured value, by its index in the type's attributes.
    Attr(Box<Typed>, usize),
    /// `dict[key]`.
    Subscript(Box<Typed>, Box<Typed>),
    /// The value of an aggregate of the group, by its index in [`Plan::aggregates`].
    Aggregate(usize),
    /// The row's entry itself (`PRINT`'s `ROW(*)`).
    Row,
}

/// An aggregate: its function (an index in [`FUNCTIONS`]) and argument; `count(*)` has none.
#[derive(Clone, Debug, PartialEq)]
pub struct Aggregate {
    pub func: usize,
    pub arg: Option<Typed>,
}

/// What a query reads.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    Table(&'static str),
    /// The rows of another query.
    Subquery(Box<Plan>),
}

/// `FROM`'s clauses on the entries a table reads: which entries, and the period's summarization.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entries {
    /// An expression over the `entries` table's columns.
    pub filter: Option<Typed>,
    pub open: Option<Date>,
    /// `CLOSE` alone is `Some(None)`.
    pub close: Option<Option<Date>>,
    pub clear: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub source: Source,
    /// The columns of the source.
    pub columns: Vec<(String, Type)>,
    pub entries: Entries,
    pub filter: Option<Typed>,
    /// The targets, the first `visible` of them shown; the others are only sorted by.
    pub targets: Vec<(String, Typed)>,
    pub visible: usize,
    pub aggregates: Vec<Aggregate>,
    /// Indexes into `targets`; `Some` with none is one group of every row.
    pub group_by: Option<Vec<usize>>,
    pub having: Option<Typed>,
    /// An index into `targets`, and whether descending.
    pub order_by: Vec<(usize, bool)>,
    pub distinct: bool,
    pub limit: Option<u64>,
    /// The two targets pivoted by: rows by the first, columns by the second's values.
    pub pivot_by: Option<(usize, usize)>,
}

impl Plan {
    /// The result's columns before any pivot.
    pub fn result(&self) -> Vec<(String, Type)> {
        self.targets[..self.visible]
            .iter()
            .map(|(n, t)| (n.clone(), t.ty))
            .collect()
    }
}

/// What a SELECT reads: its source, the source's columns, and FROM's clauses on entries.
type Read = (Source, Vec<(String, Type)>, Entries);

/// Parses and compiles a query.
pub fn compile(text: &str) -> Result<Plan, Error> {
    let statement = bql::parse(text).map_err(|e| Error {
        kind: ErrorKind::Parse,
        span: Some(Span {
            start: e.at,
            end: e.at + 1,
        }),
        message: "syntax error".into(),
    })?;
    match statement {
        Statement::Select(s) => Compiler { text }.select(&s),
        Statement::Balances { at, from, filter } => {
            Compiler { text }.balances(at.as_deref(), from.as_ref(), filter.as_ref())
        }
        Statement::Journal { account, at, from } => {
            Compiler { text }.journal(account.as_deref(), at.as_deref(), from.as_ref())
        }
        Statement::Print { from } => Compiler { text }.print(from.as_ref()),
        Statement::CreateTable { .. } => Err(err(None, "not supported yet")),
    }
}

/// beanquery's type name in a "no function matches" message: Python's class name, lowercased.
fn class_name(t: Type) -> &'static str {
    match t {
        Type::Null => "nonetype",
        t => t.name(),
    }
}

/// Whether an argument of type `arg` matches a parameter of type `param`.
fn matches(param: Type, arg: Type) -> bool {
    param == Type::Any || param == arg || (param == Type::Dict && arg == Type::Metadata)
}

/// The first of `name`'s signatures whose parameters `args` match.
fn function(name: &str, args: &[Type], aggregate: Option<bool>) -> Option<usize> {
    FUNCTIONS.iter().position(|f| {
        f.name == name
            && aggregate.is_none_or(|a| a == f.aggregate)
            && f.args.len() == args.len()
            && f.args.iter().zip(args).all(|(p, a)| matches(*p, *a))
    })
}

/// The first of `op`'s signatures that `args` match: an `object` operand read as the other one's type.
fn operator(op: Op, args: &[Type]) -> Option<(usize, Vec<Option<Type>>)> {
    let object = args.iter().filter(|t| **t == Type::Object).count();
    let casts: Vec<Option<Type>> = if object == 1 && args.len() == 2 {
        let other = args[if args[0] == Type::Object { 1 } else { 0 }];
        let as_type = if other == Type::Int {
            Type::Decimal
        } else {
            other
        };
        args.iter()
            .map(|t| (*t == Type::Object).then_some(as_type))
            .collect()
    } else {
        vec![None; args.len()]
    };
    let effective: Vec<Type> = args
        .iter()
        .zip(&casts)
        .map(|(t, c)| c.unwrap_or(*t))
        .collect();
    OPERATORS
        .iter()
        .position(|o| {
            o.op == op
                && o.args.len() == effective.len()
                && o.args.iter().zip(&effective).all(|(p, a)| matches(*p, *a))
        })
        .map(|i| (i, casts))
}

/// The name an operator has in beanquery's messages.
fn op_message_name(op: Op) -> &'static str {
    match op {
        Op::Eq => "equal",
        Op::Ne => "notequal",
        Op::Lt => "less",
        Op::Le => "lessequal",
        Op::Gt => "greater",
        Op::Ge => "greaterequal",
        Op::Match => "match",
        Op::NotMatch => "notmatch",
        Op::Matches => "matches",
        Op::In => "in",
        Op::NotIn => "notin",
        Op::Add => "add",
        Op::Sub => "sub",
        Op::Mul => "mul",
        Op::Div => "div",
        Op::Mod => "mod",
        Op::Neg => "neg",
        Op::Not => "not",
        Op::Between => "between",
        Op::IsNull => "isnull",
        Op::IsNotNull => "isnotnull",
    }
}

fn op_of(b: BinaryOp) -> Op {
    match b {
        BinaryOp::Eq => Op::Eq,
        BinaryOp::Ne => Op::Ne,
        BinaryOp::Lt => Op::Lt,
        BinaryOp::Le => Op::Le,
        BinaryOp::Gt => Op::Gt,
        BinaryOp::Ge => Op::Ge,
        BinaryOp::Match => Op::Match,
        BinaryOp::NotMatch => Op::NotMatch,
        BinaryOp::Matches => Op::Matches,
        BinaryOp::In => Op::In,
        BinaryOp::NotIn => Op::NotIn,
        BinaryOp::Add => Op::Add,
        BinaryOp::Sub => Op::Sub,
        BinaryOp::Mul => Op::Mul,
        BinaryOp::Div => Op::Div,
        BinaryOp::Mod => Op::Mod,
        BinaryOp::And | BinaryOp::Or => unreachable!("AND and OR are not catalog operators"),
    }
}

/// The expression without outer parentheses and unary `+`, which a column's name leaves out.
fn bare(e: &bql::Expr) -> &bql::Expr {
    match &e.kind {
        ExprKind::Paren(x) | ExprKind::Unary(UnaryOp::Plus, x) => bare(x),
        _ => e,
    }
}

fn literal(l: &Literal) -> Option<Value> {
    Some(match l {
        Literal::Null => Value::Null,
        Literal::Bool(b) => Value::Bool(*b),
        Literal::Int(s) => Value::Int(s.parse().ok()?),
        Literal::Decimal(s) => Value::Decimal(Decimal::from_literal(s)?),
        Literal::Str(s) => Value::Str(s.clone()),
        Literal::Date(s) => Value::Date(date(s)?),
    })
}

fn date(s: &str) -> Option<Date> {
    let mut it = s.split('-').map(|p| p.parse::<i64>());
    let (y, m, d) = (it.next()?.ok()?, it.next()?.ok()?, it.next()?.ok()?);
    Date::new(y, m, d)
}

/// Where an expression is: in a row, or over a group (its aggregates allowed).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    Where,
    Target,
    Having,
}

struct Scope<'a> {
    table: &'a str,
    columns: &'a [(String, Type)],
}

struct Compiler<'t> {
    text: &'t str,
}

impl Compiler<'_> {
    fn text_of(&self, e: &bql::Expr) -> String {
        self.text[e.span.start..e.span.end].to_owned()
    }

    /// The name of a target written `e`.
    fn name(&self, e: &bql::Expr, scope: &Scope) -> String {
        let b = bare(e);
        if let ExprKind::Name(n) = &b.kind {
            let lower = n.to_lowercase();
            if scope.columns.iter().any(|(c, _)| *c == lower) {
                return lower;
            }
        }
        self.text_of(b)
    }

    fn select(&self, s: &bql::Select) -> Result<Plan, Error> {
        let (source, columns, entries) = self.source(s.from.as_ref())?;
        let table = match &source {
            Source::Table(t) => *t,
            Source::Subquery(_) => "",
        };
        let scope = Scope {
            table,
            columns: &columns,
        };
        let mut aggregates = Vec::new();
        let filter = s
            .filter
            .as_ref()
            .map(|e| self.expr(e, &scope, Place::Where, &mut aggregates))
            .transpose()?;

        // the targets, then any ORDER BY expression not among them, hidden
        let mut targets: Vec<(Option<String>, Typed, Option<String>)> = Vec::new();
        let mut written: Vec<bql::Expr> = Vec::new();
        match &s.targets {
            bql::Targets::All => {
                for c in catalog::wildcard(table) {
                    let i = columns
                        .iter()
                        .position(|(n, _)| n == c)
                        .expect("wildcard column");
                    let t = Typed {
                        node: Node::Column(i),
                        ty: columns[i].1,
                    };
                    targets.push((Some((*c).to_owned()), t, None));
                }
                if table.is_empty() {
                    for (i, (c, ty)) in columns.iter().enumerate() {
                        targets.push((
                            Some(c.clone()),
                            Typed {
                                node: Node::Column(i),
                                ty: *ty,
                            },
                            None,
                        ));
                    }
                }
            }
            bql::Targets::List(list) => {
                for t in list {
                    let typed = self.expr(&t.expr, &scope, Place::Target, &mut aggregates)?;
                    let name = t
                        .alias
                        .clone()
                        .unwrap_or_else(|| self.name(&t.expr, &scope));
                    targets.push((Some(name), typed, t.alias.clone()));
                    written.push(t.expr.clone());
                }
            }
        }
        let visible = targets.len();

        // a target by its 1-based index, its alias, or the same expression; else a new hidden one
        let find = |e: &bql::Expr,
                    what: &str,
                    targets: &mut Vec<(Option<String>, Typed, Option<String>)>,
                    aggregates: &mut Vec<Aggregate>|
         -> Result<usize, Error> {
            if let ExprKind::Literal(Literal::Int(n)) = &e.kind {
                let n: usize = n.parse().unwrap_or(0);
                if n == 0 || n > visible {
                    return Err(err(None, format!("invalid {what} column index {n}")));
                }
                return Ok(n - 1);
            }
            if let ExprKind::Name(n) = &bare(e).kind
                && let Some(i) = targets[..visible]
                    .iter()
                    .position(|t| t.2.as_deref().is_some_and(|a| a.eq_ignore_ascii_case(n)))
            {
                return Ok(i);
            }
            let typed = self.expr(e, &scope, Place::Target, aggregates)?;
            if let Some(i) = targets
                .iter()
                .position(|t| same(&t.1.node, &typed.node, aggregates))
            {
                return Ok(i);
            }
            targets.push((None, typed, None));
            Ok(targets.len() - 1)
        };

        let mut group_by = match &s.group_by {
            Some(list) => Some(
                list.iter()
                    .map(|e| find(e, "GROUP-BY", &mut targets, &mut aggregates))
                    .collect::<Result<Vec<_>, _>>()?,
            ),
            None => None,
        };
        let order_by = s
            .order_by
            .iter()
            .map(|o| {
                Ok((
                    find(&o.expr, "ORDER-BY", &mut targets, &mut aggregates)?,
                    o.descending,
                ))
            })
            .collect::<Result<Vec<_>, Error>>()?;
        let having = s
            .having
            .as_ref()
            .map(|e| self.expr(e, &scope, Place::Having, &mut aggregates))
            .transpose()?;

        let aggregated = |t: &Typed| uses_aggregate(&t.node);
        let any_aggregate = targets.iter().any(|t| aggregated(&t.1)) || having.is_some();
        if any_aggregate || group_by.is_some() {
            let plain: Vec<usize> = (0..targets.len())
                .filter(|&i| !aggregated(&targets[i].1))
                .collect();
            match &mut group_by {
                None => group_by = Some(plain),
                Some(g) => {
                    let missing: Vec<String> = plain
                        .iter()
                        .filter(|i| !g.contains(i))
                        .map(|&i| targets[i].0.clone().unwrap_or_else(|| "None".into()))
                        .collect();
                    if !missing.is_empty() {
                        return Err(err(
                            None,
                            format!(
                                "all non-aggregates must be covered by GROUP-BY clause in aggregate query: the \
                                 following targets are missing: {}",
                                missing
                                    .iter()
                                    .map(|m| format!("\"{m}\""))
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            ),
                        ));
                    }
                }
            }
        }

        let pivot_by = match &s.pivot_by {
            None => None,
            Some(list) => {
                let mut at = Vec::new();
                for e in list {
                    let i = match &e.kind {
                        ExprKind::Literal(Literal::Int(n)) => n
                            .parse::<usize>()
                            .ok()
                            .filter(|n| (1..=visible).contains(n))
                            .map(|n| n - 1),
                        _ => {
                            let name = self.name(e, &scope);
                            targets[..visible]
                                .iter()
                                .position(|t| t.0.as_deref() == Some(name.as_str()))
                        }
                    };
                    match i {
                        Some(i) => at.push(i),
                        None => {
                            return Err(err(
                                None,
                                format!(
                                    "PIVOT BY column {} is not in the targets list",
                                    self.text_of(e)
                                ),
                            ));
                        }
                    }
                }
                if at.len() != 2 {
                    return Err(err(None, "PIVOT BY requires exactly 2 columns"));
                }
                Some((at[0], at[1]))
            }
        };

        Ok(Plan {
            source,
            columns: columns.clone(),
            entries,
            filter,
            targets: targets
                .into_iter()
                .map(|(n, t, _)| (n.unwrap_or_default(), t))
                .collect(),
            visible,
            aggregates,
            group_by,
            having,
            order_by,
            distinct: s.distinct,
            limit: s.limit,
            pivot_by,
        })
    }

    /// A function of one argument applied as `AT f` applies it, or beanquery's error.
    fn at(&self, f: &str, arg: Typed) -> Result<Typed, Error> {
        let name = f.to_lowercase();
        let Some(i) = function(&name, &[arg.ty], Some(false)) else {
            return Err(err(
                None,
                format!(
                    "no function matches \"{name}({})\" name and argument types",
                    class_name(arg.ty)
                ),
            ));
        };
        Ok(Typed {
            ty: FUNCTIONS[i].result,
            node: Node::Func(i, vec![arg]),
        })
    }

    fn column(columns: &[(String, Type)], name: &str) -> Typed {
        let i = columns
            .iter()
            .position(|(c, _)| c == name)
            .expect("a postings column");
        Typed {
            node: Node::Column(i),
            ty: columns[i].1,
        }
    }

    /// `BALANCES [AT f] [FROM …] [WHERE …]`: `SELECT account, SUM(f(position)) … GROUP BY account ORDER BY account`.
    fn balances(
        &self,
        at: Option<&str>,
        from: Option<&bql::From>,
        filter: Option<&bql::Expr>,
    ) -> Result<Plan, Error> {
        let (source, columns, entries) = self.source(from)?;
        let scope = Scope {
            table: "postings",
            columns: &columns,
        };
        let mut aggregates = Vec::new();
        let filter = filter
            .map(|e| self.expr(e, &scope, Place::Where, &mut aggregates))
            .transpose()?;
        let position = Self::column(&columns, "position");
        let (arg, name) = match at {
            Some(f) => (
                self.at(f, position)?,
                format!("SUM({}(position))", f.to_lowercase()),
            ),
            None => (position, "SUM((position))".to_owned()),
        };
        let Some(sum) = function("sum", &[arg.ty], Some(true)) else {
            return Err(err(
                None,
                format!(
                    "no function matches \"sum({})\" name and argument types",
                    class_name(arg.ty)
                ),
            ));
        };
        aggregates.push(Aggregate {
            func: sum,
            arg: Some(arg),
        });
        let targets = vec![
            ("account".to_owned(), Self::column(&columns, "account")),
            (
                name,
                Typed {
                    node: Node::Aggregate(aggregates.len() - 1),
                    ty: FUNCTIONS[sum].result,
                },
            ),
        ];
        // ordered by account_sortkey(account): assets, liabilities, equity, income, expenses
        let sortkey =
            function("account_sortkey", &[Type::Str], Some(false)).expect("account_sortkey");
        let mut targets = targets;
        targets.push((
            String::new(),
            Typed {
                node: Node::Func(sortkey, vec![Self::column(&columns, "account")]),
                ty: Type::Str,
            },
        ));
        Ok(Plan {
            source,
            columns,
            entries,
            filter,
            targets,
            visible: 2,
            aggregates,
            group_by: Some(vec![0]),
            having: None,
            order_by: vec![(2, false)],
            distinct: false,
            limit: None,
            pivot_by: None,
        })
    }

    /// `JOURNAL ['account regex'] [AT f] [FROM …]`: each posting with the running balance.
    fn journal(
        &self,
        account: Option<&str>,
        at: Option<&str>,
        from: Option<&bql::From>,
    ) -> Result<Plan, Error> {
        let (source, columns, entries) = self.source(from)?;
        let col = |n: &str| Self::column(&columns, n);
        let maxwidth = |c: &str, n: i64| -> Typed {
            let i = function("maxwidth", &[Type::Str, Type::Int], Some(false)).expect("maxwidth");
            Typed {
                node: Node::Func(
                    i,
                    vec![
                        col(c),
                        Typed {
                            node: Node::Const(Value::Int(n)),
                            ty: Type::Int,
                        },
                    ],
                ),
                ty: Type::Str,
            }
        };
        let (position, balance) = match at {
            Some(f) => {
                let f = f.to_lowercase();
                (
                    (format!("{f}(position)"), self.at(&f, col("position"))?),
                    (format!("{f}(balance)"), self.at(&f, col("balance"))?),
                )
            }
            None => (
                ("position".to_owned(), col("position")),
                ("balance".to_owned(), col("balance")),
            ),
        };
        let targets = vec![
            ("date".to_owned(), col("date")),
            ("flag".to_owned(), col("flag")),
            ("MAXWIDTH(payee, 48)".to_owned(), maxwidth("payee", 48)),
            (
                "MAXWIDTH(narration, 80)".to_owned(),
                maxwidth("narration", 80),
            ),
            ("account".to_owned(), col("account")),
            position,
            balance,
        ];
        let filter = account.map(|a| {
            let (i, _) = operator(Op::Match, &[Type::Str, Type::Str]).expect("match");
            Typed {
                node: Node::Op(
                    i,
                    vec![
                        col("account"),
                        Typed {
                            node: Node::Const(Value::Str(a.to_owned())),
                            ty: Type::Str,
                        },
                    ],
                ),
                ty: Type::Bool,
            }
        });
        Ok(Plan {
            source,
            columns,
            entries,
            filter,
            targets,
            visible: 7,
            aggregates: Vec::new(),
            group_by: None,
            having: None,
            order_by: Vec::new(),
            distinct: false,
            limit: None,
            pivot_by: None,
        })
    }

    /// `PRINT [FROM …]`: the entries themselves.
    fn print(&self, from: Option<&bql::From>) -> Result<Plan, Error> {
        let (_, _, entries) = self.source(from)?;
        let columns: Vec<(String, Type)> = catalog::table("entries")
            .expect("entries")
            .iter()
            .map(|(c, t)| ((*c).to_owned(), *t))
            .collect();
        Ok(Plan {
            source: Source::Table("entries"),
            columns,
            entries,
            filter: None,
            targets: vec![(
                "ROW(*)".to_owned(),
                Typed {
                    node: Node::Row,
                    ty: Type::Object,
                },
            )],
            visible: 1,
            aggregates: Vec::new(),
            group_by: None,
            having: None,
            order_by: Vec::new(),
            distinct: false,
            limit: None,
            pivot_by: None,
        })
    }

    /// The table (or subquery) a SELECT reads, and FROM's clauses on entries.
    fn source(&self, from: Option<&bql::From>) -> Result<Read, Error> {
        let table = |name: &'static str| -> Vec<(String, Type)> {
            catalog::table(name)
                .expect("a catalog table")
                .iter()
                .map(|(c, t)| ((*c).to_owned(), *t))
                .collect()
        };
        let named = |n: &str| {
            catalog::TABLES
                .iter()
                .find(|(t, _)| t.eq_ignore_ascii_case(n))
                .map(|(t, _)| *t)
        };
        match from {
            None => Ok((
                Source::Table("postings"),
                table("postings"),
                Entries::default(),
            )),
            Some(bql::From::Table(name, span)) => match named(name) {
                Some(t) => Ok((Source::Table(t), table(t), Entries::default())),
                None => Err(err(Some(*span), format!("table \"{name}\" does not exist"))),
            },
            Some(bql::From::Subquery(s)) => {
                let plan = self.select(s)?;
                let columns = plan.result();
                Ok((
                    Source::Subquery(Box::new(plan)),
                    columns,
                    Entries::default(),
                ))
            }
            Some(bql::From::Entries {
                filter,
                open,
                close,
                clear,
            }) => {
                // `FROM name` with no clauses: a postings column first, then a table
                let postings = table("postings");
                let mut filter = filter.as_ref();
                if let Some(f) = filter
                    && let ExprKind::Name(n) = &f.kind
                    && !postings.iter().any(|(c, _)| c.eq_ignore_ascii_case(n))
                    && let Some(t) = named(n)
                {
                    if open.is_none() && close.is_none() && !clear {
                        return Ok((Source::Table(t), table(t), Entries::default()));
                    }
                    filter = None;
                }
                let entries_columns = table("entries");
                let scope = Scope {
                    table: "postings",
                    columns: &postings,
                };
                let entries_scope = Scope {
                    table: "entries",
                    columns: &entries_columns,
                };
                let _ = scope;
                let mut none = Vec::new();
                let filter = filter
                    .map(|e| self.expr(e, &entries_scope, Place::Where, &mut none))
                    .transpose()?;
                let day = |e: &bql::Expr| -> Result<Date, Error> {
                    match &e.kind {
                        ExprKind::Literal(Literal::Date(d)) => {
                            date(d).ok_or_else(|| err(Some(e.span), "invalid date"))
                        }
                        _ => Err(err(Some(e.span), "expected a date")),
                    }
                };
                Ok((
                    Source::Table("postings"),
                    postings.clone(),
                    Entries {
                        filter,
                        open: open.as_ref().map(day).transpose()?,
                        close: close
                            .as_ref()
                            .map(|c| c.as_ref().map(day).transpose())
                            .transpose()?,
                        clear: *clear,
                    },
                ))
            }
        }
    }

    fn expr(
        &self,
        e: &bql::Expr,
        scope: &Scope,
        place: Place,
        aggs: &mut Vec<Aggregate>,
    ) -> Result<Typed, Error> {
        let span = Some(e.span);
        match &e.kind {
            ExprKind::Paren(x) | ExprKind::Unary(UnaryOp::Plus, x) => {
                self.expr(x, scope, place, aggs)
            }
            ExprKind::Name(n) => {
                let lower = n.to_lowercase();
                match scope.columns.iter().position(|(c, _)| *c == lower) {
                    Some(i) => Ok(Typed {
                        node: Node::Column(i),
                        ty: scope.columns[i].1,
                    }),
                    None => Err(err(
                        span,
                        format!(
                            "column \"{n}\" not found in table \"{}\"",
                            if scope.table.is_empty() {
                                "postings"
                            } else {
                                scope.table
                            }
                        ),
                    )),
                }
            }
            ExprKind::Literal(l) => {
                let v = literal(l).ok_or_else(|| err(span, "invalid literal"))?;
                Ok(Typed {
                    ty: v.ty(),
                    node: Node::Const(v),
                })
            }
            ExprKind::Call { name, args, star } => {
                let lname = name.to_lowercase();
                let is_aggregate = FUNCTIONS.iter().any(|f| f.name == lname && f.aggregate);
                if is_aggregate && place == Place::Where {
                    return Err(err(None, "aggregates are not allowed in WHERE clause"));
                }
                let inner = if is_aggregate { Place::Where } else { place };
                let mut typed = Vec::new();
                for a in args {
                    let t = self.expr(a, scope, inner, aggs).map_err(|e| {
                        if is_aggregate && e.message == "aggregates are not allowed in WHERE clause"
                        {
                            err(None, "aggregates of aggregates are not allowed")
                        } else {
                            e
                        }
                    })?;
                    typed.push(t);
                }
                let tys: Vec<Type> = if *star {
                    vec![Type::Star]
                } else {
                    typed.iter().map(|t| t.ty).collect()
                };
                let Some(i) = function(&lname, &tys, None) else {
                    return Err(err(
                        span,
                        format!(
                            "no function matches \"{lname}({})\" name and argument types",
                            tys.iter()
                                .map(|t| class_name(*t))
                                .collect::<Vec<_>>()
                                .join(", ")
                        ),
                    ));
                };
                let f = &FUNCTIONS[i];
                // `any` in, the argument's type out: first, last, min, max
                let ty = if f.result == Type::Any {
                    typed.first().map_or(Type::Any, |t| t.ty)
                } else {
                    f.result
                };
                if f.aggregate {
                    aggs.push(Aggregate {
                        func: i,
                        arg: typed.into_iter().next(),
                    });
                    return Ok(Typed {
                        node: Node::Aggregate(aggs.len() - 1),
                        ty,
                    });
                }
                Ok(Typed {
                    node: Node::Func(i, typed),
                    ty,
                })
            }
            ExprKind::Unary(op, x) => {
                let a = self.expr(x, scope, place, aggs)?;
                let op = if *op == UnaryOp::Not {
                    Op::Not
                } else {
                    Op::Neg
                };
                self.apply(op, vec![a], e)
            }
            ExprKind::Binary(BinaryOp::And | BinaryOp::Or, a, b) => {
                let (a, b) = (
                    self.expr(a, scope, place, aggs)?,
                    self.expr(b, scope, place, aggs)?,
                );
                let node = if matches!(e.kind, ExprKind::Binary(BinaryOp::And, ..)) {
                    Node::And(Box::new(a), Box::new(b))
                } else {
                    Node::Or(Box::new(a), Box::new(b))
                };
                Ok(Typed {
                    node,
                    ty: Type::Bool,
                })
            }
            ExprKind::Binary(op, a, b) => {
                let a = self.expr(a, scope, place, aggs)?;
                let b = match (&b.kind, op) {
                    (ExprKind::Tuple(items), BinaryOp::In | BinaryOp::NotIn) => {
                        let items = items
                            .iter()
                            .map(|x| self.expr(x, scope, place, aggs))
                            .collect::<Result<Vec<_>, _>>()?;
                        Typed {
                            node: Node::List(items),
                            ty: Type::List,
                        }
                    }
                    _ => self.expr(b, scope, place, aggs)?,
                };
                self.apply(op_of(*op), vec![a, b], e)
            }
            ExprKind::Between {
                value,
                low,
                high,
                not,
            } => {
                let args = vec![
                    self.expr(value, scope, place, aggs)?,
                    self.expr(low, scope, place, aggs)?,
                    self.expr(high, scope, place, aggs)?,
                ];
                let t = self.apply(Op::Between, args, e)?;
                if *not {
                    let i = operator(Op::Not, &[Type::Bool]).expect("not").0;
                    return Ok(Typed {
                        node: Node::Op(i, vec![t]),
                        ty: Type::Bool,
                    });
                }
                Ok(t)
            }
            ExprKind::IsNull(x, not) => {
                let a = self.expr(x, scope, place, aggs)?;
                self.apply(if *not { Op::IsNotNull } else { Op::IsNull }, vec![a], e)
            }
            ExprKind::Tuple(_) => Err(err(span, "a list is only allowed after IN")),
            ExprKind::Attribute(base, name) => {
                let b = self.expr(base, scope, place, aggs)?;
                let Some(attrs) = catalog::attributes(b.ty) else {
                    return Err(err(span, "column type is not structured"));
                };
                let lower = name.to_lowercase();
                match attrs.iter().position(|(a, _)| *a == lower) {
                    Some(i) => Ok(Typed {
                        ty: attrs[i].1,
                        node: Node::Attr(Box::new(b), i),
                    }),
                    None => Err(err(
                        span,
                        format!("structured type has no attribute \"{name}\""),
                    )),
                }
            }
            ExprKind::Subscript(base, key) => {
                let b = self.expr(base, scope, place, aggs)?;
                if !matches!(b.ty, Type::Dict | Type::Metadata) {
                    return Err(err(span, "column type is not subscriptable"));
                }
                let k = self.expr(key, scope, place, aggs)?;
                Ok(Typed {
                    node: Node::Subscript(Box::new(b), Box::new(k)),
                    ty: Type::Object,
                })
            }
        }
    }

    /// An operator applied to typed operands, or beanquery's error.
    fn apply(&self, op: Op, args: Vec<Typed>, e: &bql::Expr) -> Result<Typed, Error> {
        let tys: Vec<Type> = args.iter().map(|t| t.ty).collect();
        // IN: anything in a set, a list or a dict, whatever its element type
        let lookup = if matches!(op, Op::In | Op::NotIn) {
            let container = match tys[1] {
                Type::FrozenSet | Type::StrSet => Type::Set,
                Type::Metadata => Type::Dict,
                t => t,
            };
            operator(op, &[tys[0], container])
        } else {
            operator(op, &tys)
        };
        let Some((i, casts)) = lookup else {
            let names: Vec<&str> = tys
                .iter()
                .map(|t| if *t == Type::Null { "NULL" } else { t.name() })
                .collect();
            let message = if op == Op::Between {
                format!(
                    "operator \"{} BETWEEN {} AND {}\" not supported",
                    names[0], names[1], names[2]
                )
            } else {
                format!(
                    "operator \"{}({})\" not supported",
                    op_message_name(op),
                    names.join(", ")
                )
            };
            return Err(err(Some(e.span), message));
        };
        let args = args
            .into_iter()
            .zip(casts)
            .map(|(a, c)| match c {
                Some(ty) => Typed {
                    node: Node::Cast(Box::new(a)),
                    ty,
                },
                None => a,
            })
            .collect();
        Ok(Typed {
            node: Node::Op(i, args),
            ty: OPERATORS[i].result,
        })
    }
}

/// Whether two expressions are the same, an aggregate compared by what it aggregates.
fn same(a: &Node, b: &Node, aggs: &[Aggregate]) -> bool {
    let all = |x: &[Typed], y: &[Typed]| {
        x.len() == y.len() && x.iter().zip(y).all(|(x, y)| same(&x.node, &y.node, aggs))
    };
    match (a, b) {
        (Node::Aggregate(i), Node::Aggregate(j)) => {
            let (x, y) = (&aggs[*i], &aggs[*j]);
            x.func == y.func
                && match (&x.arg, &y.arg) {
                    (None, None) => true,
                    (Some(p), Some(q)) => same(&p.node, &q.node, aggs),
                    _ => false,
                }
        }
        (Node::Func(f, x), Node::Func(g, y)) | (Node::Op(f, x), Node::Op(g, y)) => {
            f == g && all(x, y)
        }
        (Node::List(x), Node::List(y)) => all(x, y),
        (Node::Cast(x), Node::Cast(y)) => same(&x.node, &y.node, aggs),
        (Node::Attr(x, i), Node::Attr(y, j)) => i == j && same(&x.node, &y.node, aggs),
        (Node::And(a1, b1), Node::And(a2, b2))
        | (Node::Or(a1, b1), Node::Or(a2, b2))
        | (Node::Subscript(a1, b1), Node::Subscript(a2, b2)) => {
            same(&a1.node, &a2.node, aggs) && same(&b1.node, &b2.node, aggs)
        }
        _ => a == b,
    }
}

/// Whether an expression reads an aggregate.
pub(crate) fn uses_aggregate(n: &Node) -> bool {
    match n {
        Node::Aggregate(_) => true,
        Node::Column(_) | Node::Const(_) | Node::Row => false,
        Node::Func(_, a) | Node::Op(_, a) | Node::List(a) => {
            a.iter().any(|x| uses_aggregate(&x.node))
        }
        Node::Cast(a) | Node::Attr(a, _) => uses_aggregate(&a.node),
        Node::And(a, b) | Node::Or(a, b) | Node::Subscript(a, b) => {
            uses_aggregate(&a.node) || uses_aggregate(&b.node)
        }
    }
}
