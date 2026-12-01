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
use crate::value::{Type, Value, py_repr, quote};
use adzuki_core::{Date, Decimal};

/// Why a query can't run, as beanquery reports it: a syntax error or a compilation error, and where.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub kind: ErrorKind,
    /// Characters of the query text (as beanquery counts them); none for some compilation errors.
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

/// A span of bytes of `text` in characters.
fn chars(text: &str, s: Span) -> Span {
    let at = |b: usize| text.get(..b).map_or(b, |t| t.chars().count());
    Span {
        start: at(s.start),
        end: at(s.end),
    }
}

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
    /// A subquery's first column, as a list (null if it has no rows); run once, when first read.
    Subquery(Box<Plan>),
    /// `left op ANY(right)` (or `ALL`), `op` one of `OPERATORS`' comparisons.
    Quantified {
        op: Op,
        all: bool,
        left: Box<Typed>,
        right: Box<Typed>,
    },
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
    /// A PRINT: its rows are entries, to be written as a ledger's text.
    pub fn prints_entries(&self) -> bool {
        matches!(
            self.targets.first(),
            Some((
                _,
                Typed {
                    node: Node::Row,
                    ..
                }
            ))
        )
    }

    /// The result's columns before any pivot.
    pub fn result(&self) -> Vec<(String, Type)> {
        self.targets[..self.visible]
            .iter()
            .map(|(n, t)| (n.clone(), t.ty))
            .collect()
    }
}

/// What a SELECT reads: its source, the source's columns, and FROM's clauses on entries.
/// What FROM reads: the source, its columns, the clauses on entries, and FROM's expression, a filter on rows.
type Read = (Source, Vec<(String, Type)>, Entries, Option<Typed>);

/// Whether an expression reads a column outside its aggregates.
fn reads_columns(n: &Node) -> bool {
    match n {
        Node::Column(_) | Node::Row => true,
        Node::Const(_) | Node::Aggregate(_) | Node::Subquery(_) => false,
        Node::Func(_, a) | Node::Op(_, a) => a.iter().any(|x| reads_columns(&x.node)),
        Node::Cast(a) | Node::Attr(a, _) => reads_columns(&a.node),
        Node::And(a, b)
        | Node::Or(a, b)
        | Node::Subscript(a, b)
        | Node::Quantified {
            left: a, right: b, ..
        } => reads_columns(&a.node) || reads_columns(&b.node),
    }
}

/// The aggregates an expression uses, by index.
fn aggregates_in(n: &Node) -> Vec<usize> {
    match n {
        Node::Aggregate(i) => vec![*i],
        Node::Column(_) | Node::Row | Node::Const(_) | Node::Subquery(_) => Vec::new(),
        Node::Func(_, a) | Node::Op(_, a) => {
            a.iter().flat_map(|x| aggregates_in(&x.node)).collect()
        }
        Node::Cast(a) | Node::Attr(a, _) => aggregates_in(&a.node),
        Node::And(a, b)
        | Node::Or(a, b)
        | Node::Subscript(a, b)
        | Node::Quantified {
            left: a, right: b, ..
        } => {
            let mut v = aggregates_in(&a.node);
            v.extend(aggregates_in(&b.node));
            v
        }
    }
}

/// FROM's expression and WHERE's, both: beanquery ANDs them.
fn both(from: Option<Typed>, filter: Option<Typed>) -> Option<Typed> {
    match (from, filter) {
        (Some(a), Some(b)) => Some(Typed {
            node: Node::And(Box::new(a), Box::new(b)),
            ty: Type::Bool,
        }),
        (a, b) => a.or(b),
    }
}

fn aggregate_check(t: &Option<Typed>, clause: &str) -> Result<(), Error> {
    if t.as_ref().is_some_and(|t| uses_aggregate(&t.node)) {
        return Err(err(
            None,
            format!("aggregates are not allowed in {clause} clause"),
        ));
    }
    Ok(())
}

/// Parses and compiles a query.
pub fn compile(text: &str) -> Result<Plan, Error> {
    let statement = bql::parse(text).map_err(|e| {
        let at = chars(
            text,
            Span {
                start: e.at,
                end: e.at,
            },
        )
        .start;
        Error {
            kind: ErrorKind::Parse,
            span: Some(Span {
                start: at,
                end: at + 1,
            }),
            message: "syntax error".into(),
        }
    })?;
    match statement {
        Statement::Select(s) => Compiler { text }.select(&s, "postings"),
        Statement::Balances { at, from, filter } => {
            Compiler { text }.balances(at.as_deref(), from.as_ref(), filter.as_ref())
        }
        Statement::Journal { account, at, from } => {
            Compiler { text }.journal(account.as_deref(), at.as_deref(), from.as_ref())
        }
        Statement::Print { from } => Compiler { text }.print(from.as_ref()),
        Statement::CreateTable { .. } => Err(err(None, "not supported yet")),
        Statement::Insert { table, span } => Err(err(
            Some(chars(text, span)),
            format!("table \"{table}\" does not exist"),
        )),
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

/// The types an argument of type `t` is also taken as, as Python's classes are: a bool is an int.
fn bases(t: Type) -> &'static [Type] {
    match t {
        Type::Bool => &[Type::Bool, Type::Int],
        Type::Int => &[Type::Int],
        _ => &[],
    }
}

/// Each combination of the arguments' types and their bases, the first argument's changing slowest (Python's
/// `itertools.product`).
fn signatures(args: &[Type]) -> Vec<Vec<Type>> {
    args.iter().fold(vec![Vec::new()], |acc, t| {
        let own = [*t];
        let ts: &[Type] = if bases(*t).is_empty() {
            &own
        } else {
            bases(*t)
        };
        acc.iter()
            .flat_map(|prefix| {
                ts.iter().map(move |t| {
                    let mut v = prefix.clone();
                    v.push(*t);
                    v
                })
            })
            .collect()
    })
}

/// The first of `name`'s signatures whose parameters `args` match, trying each argument as its own type, then as
/// its bases.
fn function(name: &str, args: &[Type], aggregate: Option<bool>) -> Option<usize> {
    signatures(args).iter().find_map(|args| {
        FUNCTIONS.iter().position(|f| {
            f.name == name
                && aggregate.is_none_or(|a| a == f.aggregate)
                && f.args.len() == args.len()
                && f.args.iter().zip(args).all(|(p, a)| matches(*p, *a))
        })
    })
}

/// The first of `op`'s signatures that `args` match: an `object` operand read as the other one's type.
fn operator(op: Op, args: &[Type]) -> Option<(usize, Vec<Option<Type>>)> {
    // a unary operator takes a bool as an int too
    if let [t] = args {
        return signatures(&[*t]).iter().find_map(|a| {
            OPERATORS
                .iter()
                .position(|o| o.op == op && o.args.len() == 1 && matches(o.args[0], a[0]))
                .map(|i| (i, vec![None]))
        });
    }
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

/// A Python class's `__name__`, as beanquery's "not a list or set" message shows it.
fn python_class(t: Type) -> &'static str {
    match t {
        Type::Null => "NoneType",
        Type::Decimal => "Decimal",
        Type::Amount => "Amount",
        Type::Position => "Position",
        Type::Inventory => "Inventory",
        Type::Metadata => "dict",
        t => t.name(),
    }
}

/// How Python prints a class: `<class 'decimal.Decimal'>`.
fn python_class_path(t: Type) -> String {
    let path = match t {
        Type::Decimal => "decimal.Decimal",
        Type::Date => "datetime.date",
        Type::Amount => "beancount.core.amount.Amount",
        Type::Position => "beancount.core.position.Position",
        Type::Inventory => "beancount.core.inventory.Inventory",
        t => python_class(t),
    };
    format!("<class '{path}'>")
}

/// The table a SELECT without FROM inside a query reads: that query's table (`postings` inside a subquery's rows or
/// `#`, which a nested query can't read here).
fn inner_base(table: &str) -> &'static str {
    catalog::TABLES
        .iter()
        .find(|(t, _)| *t == table)
        .map_or("postings", |(t, _)| *t)
}

/// The name an operator has in beanquery's messages.
fn op_message_name(op: Op) -> &'static str {
    match op {
        Op::Eq => "equal",
        Op::Ne => "notequal",
        Op::Lt => "less",
        Op::Le => "lesseq",
        Op::Gt => "greater",
        Op::Ge => "greatereq",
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

/// How beanquery's messages show an expression: its parser's node, `Column(name='x')`, or the integer.
fn ast_repr(e: &bql::Expr) -> String {
    // an integer on its own is a column index, which beanquery names by itself
    match &bare(e).kind {
        ExprKind::Literal(Literal::Int(n)) => n.clone(),
        _ => node_repr(e),
    }
}

/// Python's `repr()` of beanquery's syntax tree node for `e`.
fn node_repr(e: &bql::Expr) -> String {
    let constant = |v: String| format!("Constant(value={v})");
    let class = |op: BinaryOp| match op {
        BinaryOp::Or => "Or",
        BinaryOp::And => "And",
        BinaryOp::Eq => "Equal",
        BinaryOp::Ne => "NotEqual",
        BinaryOp::Lt => "Less",
        BinaryOp::Le => "LessEq",
        BinaryOp::Gt => "Greater",
        BinaryOp::Ge => "GreaterEq",
        BinaryOp::Match => "Match",
        BinaryOp::NotMatch => "NotMatch",
        BinaryOp::Matches => "Matches",
        BinaryOp::In => "In",
        BinaryOp::NotIn => "NotIn",
        BinaryOp::Add => "Add",
        BinaryOp::Sub => "Sub",
        BinaryOp::Mul => "Mul",
        BinaryOp::Div => "Div",
        BinaryOp::Mod => "Mod",
    };
    match &bare(e).kind {
        ExprKind::Literal(l) => {
            constant(literal(l).map_or_else(|| "None".to_owned(), |v| py_repr(&v)))
        }
        ExprKind::Tuple(items) => constant(format!(
            "[{}]",
            items
                .iter()
                .map(|x| match &bare(x).kind {
                    ExprKind::Literal(l) =>
                        literal(l).map_or_else(|| "None".to_owned(), |v| py_repr(&v)),
                    _ => node_repr(x),
                })
                .collect::<Vec<_>>()
                .join(", ")
        )),
        ExprKind::Quoted(s) => constant(quote(s)),
        ExprKind::Name(n) => format!("Column(name={})", quote(&n.to_lowercase())),
        ExprKind::Call { name, args, star } => format!(
            "Function(fname={}, operands=[{}])",
            quote(&name.to_lowercase()),
            if *star {
                "Asterisk()".to_owned()
            } else {
                args.iter().map(node_repr).collect::<Vec<_>>().join(", ")
            }
        ),
        ExprKind::Unary(op, x) => format!(
            "{}(operand={})",
            if *op == UnaryOp::Not { "Not" } else { "Neg" },
            node_repr(x)
        ),
        // a chain of ANDs (or ORs) is one node with all its operands
        ExprKind::Binary(op @ (BinaryOp::And | BinaryOp::Or), ..) => {
            fn chain<'a>(e: &'a bql::Expr, op: BinaryOp, out: &mut Vec<&'a bql::Expr>) {
                match &e.kind {
                    ExprKind::Binary(o, l, r) if *o == op => {
                        chain(l, op, out);
                        chain(r, op, out);
                    }
                    _ => out.push(e),
                }
            }
            let mut args = Vec::new();
            chain(bare(e), *op, &mut args);
            format!(
                "{}(args=[{}])",
                class(*op),
                args.iter()
                    .map(|a| node_repr(a))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
        ExprKind::Binary(op, l, r) => format!(
            "{}(left={}, right={})",
            class(*op),
            node_repr(l),
            node_repr(r)
        ),
        ExprKind::Attribute(x, name) => {
            format!("Attribute(operand={}, name={})", node_repr(x), quote(name))
        }
        ExprKind::Subscript(x, key) => format!(
            "Subscript(operand={}, key={})",
            node_repr(x),
            match &bare(key).kind {
                ExprKind::Literal(l) =>
                    literal(l).map_or_else(|| "None".to_owned(), |v| py_repr(&v)),
                _ => node_repr(key),
            }
        ),
        ExprKind::Between { value, low, high } => format!(
            "Between(operand={}, lower={}, upper={})",
            node_repr(value),
            node_repr(low),
            node_repr(high)
        ),
        ExprKind::IsNull(x, not) => format!(
            "{}(operand={})",
            if *not { "IsNotNull" } else { "IsNull" },
            node_repr(x)
        ),
        ExprKind::Quantified {
            op,
            all,
            left,
            right,
        } => format!(
            "{}(left={}, op=<class 'beanquery.parser.ast.{}'>, right={})",
            if *all { "All" } else { "Any" },
            node_repr(left),
            class(*op),
            node_repr(right)
        ),
        _ => format!("{:?}", e.kind),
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

struct Scope<'a> {
    table: &'a str,
    columns: &'a [(String, Type)],
}

struct Compiler<'t> {
    text: &'t str,
}

impl Compiler<'_> {
    /// A compilation error at bytes of the query, given in characters as beanquery counts them.
    fn err(&self, span: Option<Span>, message: impl Into<String>) -> Error {
        err(span.map(|s| chars(self.text, s)), message)
    }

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

    /// A `SELECT`; with no FROM it reads `base`: `postings`, or the table of the query it is part of.
    fn select(&self, s: &bql::Select, base: &'static str) -> Result<Plan, Error> {
        let (source, columns, entries, from) = self.source(s.from.as_ref(), base)?;
        let table = match &source {
            Source::Table(t) => *t,
            Source::Subquery(_) => "",
        };
        let scope = Scope {
            table,
            columns: &columns,
        };
        let mut aggregates = Vec::new();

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
                    let typed = self.expr(&t.expr, &scope, &mut aggregates)?;
                    if reads_columns(&typed.node) && uses_aggregate(&typed.node) {
                        return Err(
                            self.err(None, "mixed aggregates and non-aggregates are not allowed")
                        );
                    }
                    if aggregates_in(&typed.node).iter().any(|&i| {
                        aggregates[i]
                            .arg
                            .as_ref()
                            .is_some_and(|a| uses_aggregate(&a.node))
                    }) {
                        return Err(self.err(None, "aggregates of aggregates are not allowed"));
                    }
                    let name = t
                        .alias
                        .clone()
                        .unwrap_or_else(|| self.name(&t.expr, &scope));
                    targets.push((Some(name), typed, t.alias.clone()));
                    written.push(t.expr.clone());
                }
            }
        }
        // compiled in beanquery's order, which decides the error reported first: targets, WHERE, GROUP BY,
        // HAVING, ORDER BY
        let filter = s
            .filter
            .as_ref()
            .map(|e| self.expr(e, &scope, &mut aggregates))
            .transpose()?;
        aggregate_check(&filter, "WHERE")?;
        let filter = both(from, filter);
        let visible = targets.len();

        // GROUP BY, HAVING, ORDER BY and PIVOT BY as beanquery resolves them: an integer is a target's position, a bare
        // name the last target of that name, anything else the same expression or a new hidden target
        let names = |targets: &[(Option<String>, Typed, Option<String>)], n: &str| {
            targets
                .iter()
                .rposition(|t| t.0.as_deref().is_some_and(|x| x.eq_ignore_ascii_case(n)))
        };
        let resolve = |e: &bql::Expr,
                       targets: &mut Vec<(Option<String>, Typed, Option<String>)>,
                       aggregates: &mut Vec<Aggregate>,
                       group: bool|
         -> Result<usize, Error> {
            if let ExprKind::Name(n) = &bare(e).kind
                && let Some(i) = names(&targets[..visible], n)
            {
                return Ok(i);
            }
            let typed = self.expr(e, &scope, aggregates)?;
            if group && uses_aggregate(&typed.node) {
                return Err(self.err(
                    None,
                    format!(
                        "GROUP-BY expressions may not be aggregates: \"{}\"",
                        ast_repr(e)
                    ),
                ));
            }
            if let Some(i) = targets
                .iter()
                .position(|t| same(&t.1.node, &typed.node, aggregates))
            {
                return Ok(i);
            }
            targets.push((None, typed, None));
            Ok(targets.len() - 1)
        };
        let index = |e: &bql::Expr, limit: usize, what: &str| -> Option<Result<usize, Error>> {
            let ExprKind::Literal(Literal::Int(n)) = &e.kind else {
                return None;
            };
            let n: i64 = n.parse().unwrap_or(0);
            Some(
                usize::try_from(n - 1)
                    .ok()
                    .filter(|i| *i < limit)
                    .ok_or_else(|| self.err(None, format!("invalid {what} column index {n}"))),
            )
        };

        let mut group_by = match &s.group_by {
            None => None,
            Some(list) => {
                let mut at = Vec::new();
                for e in list {
                    let i = match index(e, visible, "GROUP-BY") {
                        Some(i) => i?,
                        None => resolve(e, &mut targets, &mut aggregates, true)?,
                    };
                    let t = &targets[i].1;
                    if uses_aggregate(&t.node) {
                        return Err(self.err(
                            None,
                            format!(
                                "GROUP-BY expressions may not reference aggregates: \"{}\"",
                                ast_repr(e)
                            ),
                        ));
                    }
                    // Python can't hash these
                    if matches!(
                        t.ty,
                        Type::Set | Type::Dict | Type::Metadata | Type::Inventory | Type::List
                    ) {
                        return Err(self.err(
                            None,
                            format!(
                                "GROUP-BY a non-hashable type is not supported: \"{}\"",
                                ast_repr(e)
                            ),
                        ));
                    }
                    at.push(i);
                }
                Some(at)
            }
        };
        let having = match (&s.group_by, &s.having) {
            (Some(_), Some(e)) => {
                let t = self.expr(e, &scope, &mut aggregates)?;
                if !uses_aggregate(&t.node) {
                    return Err(self.err(None, "the HAVING clause must be an aggregate expression"));
                }
                Some(t)
            }
            _ => None,
        };
        // an index counts the targets with distinct names
        let named = {
            let mut seen: Vec<String> = Vec::new();
            for t in &targets[..visible] {
                if let Some(n) = &t.0
                    && !seen.contains(n)
                {
                    seen.push(n.clone());
                }
            }
            seen.len()
        };
        let mut order_by = Vec::new();
        for o in &s.order_by {
            let i = match index(&o.expr, named, "ORDER-BY") {
                Some(i) => i?,
                None => resolve(&o.expr, &mut targets, &mut aggregates, false)?,
            };
            order_by.push((i, o.descending));
        }

        // an aggregate query: without GROUP BY, the targets written that aren't aggregates are the groups; every
        // target that isn't an aggregate, ORDER BY's hidden ones too, must be a group
        let aggregated = |t: &Typed| uses_aggregate(&t.node);
        if group_by.is_none() && targets[..visible].iter().any(|t| aggregated(&t.1)) {
            group_by = Some(
                (0..visible)
                    .filter(|&i| !aggregated(&targets[i].1))
                    .collect(),
            );
        }
        if let Some(g) = &group_by {
            let missing: Vec<String> = (0..targets.len())
                .filter(|&i| !aggregated(&targets[i].1) && !g.contains(&i))
                .map(|i| {
                    format!(
                        "\"{}\"",
                        targets[i].0.clone().unwrap_or_else(|| "None".into())
                    )
                })
                .collect();
            if !missing.is_empty() {
                return Err(self.err(
                    None,
                    format!(
                        "all non-aggregates must be covered by GROUP-BY clause in aggregate query: the following \
                         targets are missing: {}",
                        missing.join(",")
                    ),
                ));
            }
        }

        let pivot_by = match &s.pivot_by {
            None => None,
            Some(list) => {
                let mut at = Vec::new();
                for e in list {
                    let i = match index(e, targets.len(), "PIVOT BY") {
                        Some(i) => i?,
                        None => match &bare(e).kind {
                            ExprKind::Name(n) => names(&targets, n).ok_or_else(|| {
                                self.err(
                                    None,
                                    format!(
                                        "PIVOT BY column {} is not in the targets list",
                                        ast_repr(e)
                                    ),
                                )
                            })?,
                            _ => {
                                return Err(
                                    self.err(None, "PIVOT BY columns must be names or indexes")
                                );
                            }
                        },
                    };
                    at.push(i);
                }
                if at.len() != 2 {
                    return Err(self.err(None, "PIVOT BY requires exactly 2 columns"));
                }
                if at[0] == at[1] {
                    return Err(
                        self.err(None, "the two PIVOT BY columns cannot be the same column")
                    );
                }
                if !group_by.as_ref().is_some_and(|g| g.contains(&at[1])) {
                    return Err(
                        self.err(None, "the second PIVOT BY column must be a GROUP BY column")
                    );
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
    /// `f(arg)` for `AT f`. beanquery compiles BALANCES and JOURNAL as a SELECT it writes itself, so an unknown `f`
    /// is reported at `f(position)` in that text, which starts at `offset`.
    fn at(&self, f: &str, arg: Typed, offset: usize) -> Result<Typed, Error> {
        let name = f.to_lowercase();
        let Some(i) = function(&name, &[arg.ty], Some(false)) else {
            return Err(err(
                Some(Span {
                    start: offset,
                    end: offset + f.len() + "(position)".len(),
                }),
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
        let (source, columns, entries, from) = self.source(from, "postings")?;
        let scope = Scope {
            table: "postings",
            columns: &columns,
        };
        // beanquery compiles the targets before WHERE, so an error in AT comes first
        let mut aggregates = Vec::new();
        let position = Self::column(&columns, "position");
        let (arg, name) = match at {
            Some(f) => (
                self.at(f, position, 28)?,
                format!("SUM({}(position))", f.to_lowercase()),
            ),
            None => (position, "SUM((position))".to_owned()),
        };
        let Some(sum) = function("sum", &[arg.ty], Some(true)) else {
            return Err(self.err(
                None,
                format!(
                    "no function matches \"sum({})\" name and argument types",
                    class_name(arg.ty)
                ),
            ));
        };
        let filter = filter
            .map(|e| self.expr(e, &scope, &mut aggregates))
            .transpose()?;
        aggregate_check(&filter, "WHERE")?;
        let filter = both(from, filter);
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
        let (source, columns, entries, from) = self.source(from, "postings")?;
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
                    (format!("{f}(position)"), self.at(&f, col("position"), 150)?),
                    (format!("{f}(balance)"), self.at(&f, col("balance"), 150)?),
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
            filter: both(from, filter),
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
        let (_, columns, entries, from) = self.source(from, "entries")?;
        Ok(Plan {
            source: Source::Table("entries"),
            columns,
            entries,
            filter: from,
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

    /// The table (or subquery) a statement reads, and FROM's clauses on entries; `base` is the table FROM's
    /// expression is about (postings, or entries for PRINT).
    fn source(&self, from: Option<&bql::From>, base: &'static str) -> Result<Read, Error> {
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
            None => Ok((Source::Table(base), table(base), Entries::default(), None)),
            // `#` alone: beanquery's table of one row and no columns
            Some(bql::From::Table(name, _)) if name.is_empty() => {
                Ok((Source::Table(""), Vec::new(), Entries::default(), None))
            }
            Some(bql::From::Table(name, span)) => match named(name) {
                Some(t) => Ok((Source::Table(t), table(t), Entries::default(), None)),
                None => Err(self.err(Some(*span), format!("table \"{name}\" does not exist"))),
            },
            Some(bql::From::Subquery(s)) => {
                let plan = self.select(s, base)?;
                let columns = plan.result();
                Ok((
                    Source::Subquery(Box::new(plan)),
                    columns,
                    Entries::default(),
                    None,
                ))
            }
            Some(bql::From::Entries {
                filter,
                open,
                close,
                clear,
            }) => {
                // `FROM name`: a column of the table first, else that table, as it is (beanquery leaves out OPEN,
                // CLOSE and CLEAR then); `(name)` and `+name` are the name
                let columns = table(base);
                let filter = filter.as_ref();
                if let Some(f) = filter
                    && let ExprKind::Name(n) = &bare(f).kind
                    && !columns.iter().any(|(c, _)| c == n)
                    && let Some(t) = named(n)
                {
                    return Ok((Source::Table(t), table(t), Entries::default(), None));
                }
                let scope = Scope {
                    table: base,
                    columns: &columns,
                };
                let mut none = Vec::new();
                let filter = filter
                    .map(|e| self.expr(e, &scope, &mut none))
                    .transpose()?;
                aggregate_check(&filter, "FROM")?;
                let day = |e: &bql::Expr| -> Result<Date, Error> {
                    match &e.kind {
                        ExprKind::Literal(Literal::Date(d)) => {
                            date(d).ok_or_else(|| self.err(Some(e.span), "invalid date"))
                        }
                        _ => Err(self.err(Some(e.span), "expected a date")),
                    }
                };
                let entries = Entries {
                    open: open.as_ref().map(day).transpose()?,
                    close: close
                        .as_ref()
                        .map(|c| c.as_ref().map(day).transpose())
                        .transpose()?,
                    clear: *clear,
                };
                if let (Some(o), Some(Some(c))) = (entries.open, entries.close)
                    && o > c
                {
                    return Err(self.err(None, "CLOSE date must follow OPEN date"));
                }
                Ok((Source::Table(base), columns, entries, filter))
            }
        }
    }

    /// The right side of `IN`, `ANY` and `ALL`: a subquery of one column, read as a list of that column's type
    /// (returned), or any expression.
    fn list_or_subquery(
        &self,
        e: &bql::Expr,
        scope: &Scope,
        aggs: &mut Vec<Aggregate>,
    ) -> Result<(Typed, Option<Type>), Error> {
        let ExprKind::Select(s) = &bare(e).kind else {
            return Ok((self.expr(e, scope, aggs)?, None));
        };
        let plan = self.select(s, inner_base(scope.table))?;
        let columns = plan.result();
        if columns.len() != 1 {
            return Err(self.err(Some(bare(e).span), "subquery has too many columns"));
        }
        let element = columns[0].1;
        Ok((
            Typed {
                node: Node::Subquery(Box::new(plan)),
                ty: Type::List,
            },
            Some(element),
        ))
    }

    fn expr(
        &self,
        e: &bql::Expr,
        scope: &Scope,
        aggs: &mut Vec<Aggregate>,
    ) -> Result<Typed, Error> {
        let span = Some(e.span);
        match &e.kind {
            ExprKind::Paren(x) | ExprKind::Unary(UnaryOp::Plus, x) => self.expr(x, scope, aggs),
            ExprKind::Name(n) => {
                let lower = n.to_lowercase();
                match scope.columns.iter().position(|(c, _)| *c == lower) {
                    Some(i) => Ok(Typed {
                        node: Node::Column(i),
                        ty: scope.columns[i].1,
                    }),
                    None => Err(self.err(
                        span,
                        format!("column \"{n}\" not found in table \"{}\"", scope.table),
                    )),
                }
            }
            ExprKind::Literal(l) => {
                let v = literal(l).ok_or_else(|| self.err(span, "invalid literal"))?;
                Ok(Typed {
                    ty: v.ty(),
                    node: Node::Const(v),
                })
            }
            ExprKind::Call { name, args, star } => {
                let lname = name.to_lowercase();
                // where aggregates may be is checked once a clause is compiled (see `select`)
                let mut typed = Vec::new();
                for a in args {
                    typed.push(self.expr(a, scope, aggs)?);
                }
                let tys: Vec<Type> = if *star {
                    vec![Type::Star]
                } else {
                    typed.iter().map(|t| t.ty).collect()
                };
                if lname == "coalesce" && tys.iter().any(|t| *t != tys[0]) {
                    let found: Vec<&str> = tys.iter().map(|t| python_class(*t)).collect();
                    return Err(self.err(
                        span,
                        format!(
                            "coalesce() function arguments must have uniform type, found: {}",
                            found.join(", ")
                        ),
                    ));
                }
                let Some(i) = function(&lname, &tys, None) else {
                    return Err(self.err(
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
                // sum(int) is typed as its operand: sum of bools is a bool (Python adds them as ints)
                let operand_typed = f.result == Type::Any
                    || (f.aggregate && f.name == "sum" && f.args == [Type::Int]);
                let ty = if operand_typed {
                    typed.first().map_or(f.result, |t| t.ty)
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
                // the functions that read a column of the row get it as further arguments, which the table must have:
                // a missing one is reported at the call (has_account's without a position)
                let needs: &[&str] = match lname.as_str() {
                    "meta" => &["meta"],
                    "entry_meta" => &["entry"],
                    "any_meta" => &["meta", "entry"],
                    "has_account" => &["accounts"],
                    _ => &[],
                };
                for c in needs {
                    let Some(at) = scope.columns.iter().position(|x| x.0 == *c) else {
                        let at = if lname == "has_account" { None } else { span };
                        return Err(self.err(
                            at,
                            format!("column \"{c}\" not found in table \"{}\"", scope.table),
                        ));
                    };
                    typed.push(Typed {
                        node: Node::Column(at),
                        ty: scope.columns[at].1,
                    });
                }
                Ok(Typed {
                    node: Node::Func(i, typed),
                    ty,
                })
            }
            ExprKind::Unary(op, x) => {
                let a = self.expr(x, scope, aggs)?;
                let op = if *op == UnaryOp::Not {
                    Op::Not
                } else {
                    Op::Neg
                };
                self.apply(op, vec![a], e)
            }
            ExprKind::Binary(BinaryOp::And | BinaryOp::Or, a, b) => {
                let (a, b) = (self.expr(a, scope, aggs)?, self.expr(b, scope, aggs)?);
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
                let a = self.expr(a, scope, aggs)?;
                let b = match op {
                    BinaryOp::In | BinaryOp::NotIn => self.list_or_subquery(b, scope, aggs)?.0,
                    _ => self.expr(b, scope, aggs)?,
                };
                self.apply(op_of(*op), vec![a, b], e)
            }
            ExprKind::Between { value, low, high } => {
                let args = vec![
                    self.expr(value, scope, aggs)?,
                    self.expr(low, scope, aggs)?,
                    self.expr(high, scope, aggs)?,
                ];
                self.apply(Op::Between, args, e)
            }
            // a column of the table by that name (as written), else the string
            ExprKind::Quoted(q) => match scope.columns.iter().position(|(c, _)| c == q) {
                Some(i) => Ok(Typed {
                    node: Node::Column(i),
                    ty: scope.columns[i].1,
                }),
                None => Ok(Typed {
                    node: Node::Const(Value::Str(q.clone())),
                    ty: Type::Str,
                }),
            },
            ExprKind::Placeholder => Err(self.err(span, "a query parameter was not given")),
            ExprKind::IsNull(x, not) => {
                let a = self.expr(x, scope, aggs)?;
                self.apply(if *not { Op::IsNotNull } else { Op::IsNull }, vec![a], e)
            }
            // a list of literals is a constant
            ExprKind::Tuple(items) => Ok(Typed {
                node: Node::Const(Value::List(
                    items
                        .iter()
                        .filter_map(|x| match &x.kind {
                            ExprKind::Literal(l) => literal(l),
                            ExprKind::Quoted(s) => Some(Value::Str(s.clone())),
                            _ => None,
                        })
                        .collect(),
                )),
                ty: Type::List,
            }),
            ExprKind::Select(s) => {
                let plan = self.select(s, inner_base(scope.table))?;
                Ok(Typed {
                    node: Node::Subquery(Box::new(plan)),
                    ty: Type::List,
                })
            }
            ExprKind::Quantified {
                op,
                all,
                left,
                right,
            } => {
                let (r, element) = self.list_or_subquery(right, scope, aggs)?;
                let element = match (r.ty, element) {
                    (_, Some(t)) => t,
                    (Type::List | Type::Set | Type::FrozenSet, None) => Type::Object,
                    (Type::StrSet, None) => Type::Str,
                    (t, None) => {
                        return Err(self.err(
                            Some(right.span),
                            format!("not a list or set but {}", python_class_path(t)),
                        ));
                    }
                };
                let l = self.expr(left, scope, aggs)?;
                let op = op_of(*op);
                if !OPERATORS
                    .iter()
                    .any(|o| o.op == op && o.args == [element, l.ty])
                {
                    return Err(self.err(
                        span,
                        format!(
                            "operator \"{}({}, {})\" not supported",
                            op_message_name(op),
                            python_class(l.ty),
                            python_class(element)
                        ),
                    ));
                }
                Ok(Typed {
                    node: Node::Quantified {
                        op,
                        all: *all,
                        left: Box::new(l),
                        right: Box::new(r),
                    },
                    ty: Type::Bool,
                })
            }
            ExprKind::Attribute(base, name) => {
                let b = self.expr(base, scope, aggs)?;
                let Some(attrs) = catalog::attributes(b.ty) else {
                    return Err(self.err(span, "column type is not structured"));
                };
                let lower = name.to_lowercase();
                match attrs.iter().position(|(a, _)| *a == lower) {
                    Some(i) => Ok(Typed {
                        ty: attrs[i].1,
                        node: Node::Attr(Box::new(b), i),
                    }),
                    None => {
                        Err(self.err(span, format!("structured type has no attribute \"{name}\"")))
                    }
                }
            }
            ExprKind::Subscript(base, key) => {
                let b = self.expr(base, scope, aggs)?;
                if !matches!(b.ty, Type::Dict | Type::Metadata) {
                    return Err(self.err(span, "column type is not subscriptable"));
                }
                let k = self.expr(key, scope, aggs)?;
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
            // beanquery doesn't look IN up by type: it takes the first IN, and Python's `in` decides when it runs
            operator(op, &[tys[0], container]).or_else(|| operator(op, &[tys[0], Type::Set]))
        } else {
            operator(op, &tys)
        };
        let Some((i, casts)) = lookup else {
            // beanquery reads an untyped operand as the other's type (an int's as a decimal) before it gives up, and
            // names the types it last tried
            let mut tys = tys;
            if tys.len() == 2 && !matches!(op, Op::In | Op::NotIn) {
                let object = |t: Type| t == Type::Object;
                if let Some(o) = (0..2).find(|&i| object(tys[i]) && !object(tys[1 - i])) {
                    let other = tys[1 - o];
                    if matches!(
                        other,
                        Type::Bool | Type::Date | Type::Decimal | Type::Int | Type::Str
                    ) {
                        tys[o] = if other == Type::Int {
                            Type::Decimal
                        } else {
                            other
                        };
                    }
                }
            }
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
            return Err(self.err(Some(e.span), message));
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
        Node::Column(_) | Node::Const(_) | Node::Row | Node::Subquery(_) => false,
        Node::Func(_, a) | Node::Op(_, a) => a.iter().any(|x| uses_aggregate(&x.node)),
        Node::Cast(a) | Node::Attr(a, _) => uses_aggregate(&a.node),
        Node::And(a, b)
        | Node::Or(a, b)
        | Node::Subscript(a, b)
        | Node::Quantified {
            left: a, right: b, ..
        } => uses_aggregate(&a.node) || uses_aggregate(&b.node),
    }
}
