//! The catalog: every table and its typed columns, every function and aggregate signature, every operator — those of
//! beanquery 0.2.0, and the types with attributes, which `oracle/query_catalog.py` dumps from beanquery's own registries. `adzuki query --catalog`
//! writes this one in the same JSON, and CI checks that the two are equal.
//!
//! The lists are facts about beanquery's interface (names and types), kept in beanquery's order; the code that
//! evaluates them is adzuki's own.

use crate::value::Type;

/// A function or aggregate signature.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Function {
    pub name: &'static str,
    pub args: &'static [Type],
    pub result: Type,
    pub aggregate: bool,
}

/// An operator, by beanquery's name for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Op {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Neg,
    Not,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Match,
    NotMatch,
    Matches,
    In,
    NotIn,
    Between,
    IsNull,
    IsNotNull,
}

impl Op {
    /// beanquery's name for it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Add => "Add",
            Self::Sub => "Sub",
            Self::Mul => "Mul",
            Self::Div => "Div",
            Self::Mod => "Mod",
            Self::Neg => "Neg",
            Self::Not => "Not",
            Self::Eq => "Equal",
            Self::Ne => "NotEqual",
            Self::Lt => "Less",
            Self::Le => "LessEq",
            Self::Gt => "Greater",
            Self::Ge => "GreaterEq",
            Self::Match => "Match",
            Self::NotMatch => "NotMatch",
            Self::Matches => "Matches",
            Self::In => "In",
            Self::NotIn => "NotIn",
            Self::Between => "Between",
            Self::IsNull => "IsNull",
            Self::IsNotNull => "IsNotNull",
        }
    }
}

/// An operator signature: its operand types and result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Operator {
    pub op: Op,
    pub args: &'static [Type],
    pub result: Type,
}

use Type as T;

const fn f(name: &'static str, args: &'static [Type], result: Type) -> Function {
    Function {
        name,
        args,
        result,
        aggregate: false,
    }
}

const fn agg(name: &'static str, args: &'static [Type], result: Type) -> Function {
    Function {
        name,
        args,
        result,
        aggregate: true,
    }
}

const fn op(op: Op, args: &'static [Type], result: Type) -> Operator {
    Operator { op, args, result }
}

/// The tables, each with its columns in order.
pub const TABLES: &[(&str, &[(&str, Type)])] = &[
    (
        "accounts",
        &[("account", T::Str), ("open", T::Open), ("close", T::Close)],
    ),
    (
        "balances",
        &[
            ("meta", T::Metadata),
            ("date", T::Date),
            ("account", T::Str),
            ("amount", T::Amount),
            ("tolerance", T::Decimal),
            ("discrepancy", T::Amount),
        ],
    ),
    (
        "commodities",
        &[("meta", T::Metadata), ("date", T::Date), ("name", T::Str)],
    ),
    (
        "documents",
        &[
            ("meta", T::Metadata),
            ("date", T::Date),
            ("account", T::Str),
            ("filename", T::Str),
            ("tags", T::FrozenSet),
            ("links", T::FrozenSet),
        ],
    ),
    (
        "entries",
        &[
            ("id", T::Str),
            ("type", T::Str),
            ("filename", T::Str),
            ("lineno", T::Int),
            ("date", T::Date),
            ("year", T::Int),
            ("month", T::Int),
            ("day", T::Int),
            ("flag", T::Str),
            ("payee", T::Str),
            ("narration", T::Str),
            ("description", T::Str),
            ("tags", T::Set),
            ("links", T::Set),
            ("meta", T::Dict),
            ("accounts", T::StrSet),
        ],
    ),
    (
        "events",
        &[
            ("meta", T::Metadata),
            ("date", T::Date),
            ("type", T::Str),
            ("description", T::Str),
        ],
    ),
    (
        "notes",
        &[
            ("meta", T::Metadata),
            ("date", T::Date),
            ("account", T::Str),
            ("comment", T::Str),
            ("tags", T::FrozenSet),
            ("links", T::FrozenSet),
        ],
    ),
    (
        "postings",
        &[
            ("type", T::Str),
            ("id", T::Str),
            ("date", T::Date),
            ("year", T::Int),
            ("month", T::Int),
            ("day", T::Int),
            ("filename", T::Str),
            ("lineno", T::Int),
            ("location", T::Str),
            ("flag", T::Str),
            ("payee", T::Str),
            ("narration", T::Str),
            ("description", T::Str),
            ("tags", T::Set),
            ("links", T::Set),
            ("posting_flag", T::Str),
            ("account", T::Str),
            ("other_accounts", T::Set),
            ("number", T::Decimal),
            ("currency", T::Str),
            ("cost_number", T::Decimal),
            ("cost_currency", T::Str),
            ("cost_date", T::Date),
            ("cost_label", T::Str),
            ("position", T::Position),
            ("price", T::Amount),
            ("weight", T::Amount),
            ("balance", T::Inventory),
            ("meta", T::Dict),
            ("entry", T::Transaction),
            ("accounts", T::StrSet),
        ],
    ),
    (
        "prices",
        &[
            ("meta", T::Metadata),
            ("date", T::Date),
            ("currency", T::Str),
            ("amount", T::Amount),
        ],
    ),
    (
        "transactions",
        &[
            ("meta", T::Metadata),
            ("date", T::Date),
            ("flag", T::Str),
            ("payee", T::Str),
            ("narration", T::Str),
            ("tags", T::Set),
            ("links", T::Set),
            ("accounts", T::StrSet),
        ],
    ),
];

/// What `SELECT *` selects from each table.
pub const WILDCARDS: &[(&str, &[&str])] = &[
    ("accounts", &["account", "open", "close"]),
    (
        "balances",
        &["date", "account", "amount", "tolerance", "discrepancy"],
    ),
    ("commodities", &["meta", "date", "name"]),
    (
        "documents",
        &["date", "account", "filename", "tags", "links"],
    ),
    (
        "entries",
        &[
            "id",
            "type",
            "filename",
            "lineno",
            "date",
            "year",
            "month",
            "day",
            "flag",
            "payee",
            "narration",
            "description",
            "tags",
            "links",
            "meta",
            "accounts",
        ],
    ),
    ("events", &["date", "type", "description"]),
    ("notes", &["date", "account", "comment", "tags", "links"]),
    (
        "postings",
        &["date", "flag", "payee", "narration", "position"],
    ),
    ("prices", &["date", "currency", "amount"]),
    (
        "transactions",
        &[
            "date",
            "flag",
            "payee",
            "narration",
            "tags",
            "links",
            "accounts",
        ],
    ),
];

/// The functions and aggregates; one entry per signature.
pub const FUNCTIONS: &[Function] = &[
    f("abs", &[T::Inventory], T::Inventory),
    f("abs", &[T::Position], T::Position),
    f("abs", &[T::Decimal], T::Decimal),
    f("account_sortkey", &[T::Str], T::Str),
    f("any_meta", &[T::Str], T::Object),
    f("bool", &[T::Any], T::Bool),
    f("close_date", &[T::Str], T::Date),
    f("commodity", &[T::Amount], T::Str),
    f("commodity_meta", &[T::Str, T::Str], T::Object),
    f("commodity_meta", &[T::Str], T::Dict),
    f("convert", &[T::Amount, T::Str, T::Date], T::Amount),
    f("convert", &[T::Amount, T::Str], T::Amount),
    f("convert", &[T::Position, T::Str, T::Date], T::Amount),
    f("convert", &[T::Position, T::Str], T::Amount),
    f("convert", &[T::Inventory, T::Str, T::Date], T::Inventory),
    f("convert", &[T::Inventory, T::Str], T::Inventory),
    f("cost", &[T::Position], T::Amount),
    f("cost", &[T::Inventory], T::Inventory),
    agg("count", &[T::Star], T::Int),
    agg("count", &[T::Any], T::Int),
    f("currency", &[T::Amount], T::Str),
    f("currency_meta", &[T::Str, T::Str], T::Object),
    f("currency_meta", &[T::Str], T::Dict),
    f("date", &[T::Object], T::Date),
    f("date", &[T::Str], T::Date),
    f("date", &[T::Date], T::Date),
    f("date", &[T::Int, T::Int, T::Int], T::Date),
    f("date_add", &[T::Date, T::Int], T::Date),
    f("date_bin", &[T::RelativeDelta, T::Date, T::Date], T::Date),
    f("date_bin", &[T::Str, T::Date, T::Date], T::Date),
    f("date_diff", &[T::Date, T::Date], T::Int),
    f("date_part", &[T::Str, T::Date], T::Int),
    f("date_trunc", &[T::Str, T::Date], T::Date),
    f("day", &[T::Date], T::Int),
    f("decimal", &[T::Object], T::Decimal),
    f("decimal", &[T::Str], T::Decimal),
    f("decimal", &[T::Bool], T::Decimal),
    f("decimal", &[T::Int], T::Decimal),
    f("decimal", &[T::Decimal], T::Decimal),
    f("empty", &[T::Inventory], T::Bool),
    f("entry_meta", &[T::Str], T::Object),
    f("filter_currency", &[T::Position, T::Str], T::Position),
    f("filter_currency", &[T::Inventory, T::Str], T::Inventory),
    f("findfirst", &[T::Str, T::Set], T::Str),
    agg("first", &[T::Any], T::Any),
    f("getitem", &[T::Dict, T::Str], T::Object),
    f("getitem", &[T::Dict, T::Str, T::Any], T::Object),
    f("getprice", &[T::Str, T::Str, T::Date], T::Decimal),
    f("getprice", &[T::Str, T::Str], T::Decimal),
    f("grep", &[T::Str, T::Str], T::Str),
    f("grepn", &[T::Str, T::Str, T::Int], T::Str),
    f("has_account", &[T::Str], T::Bool),
    f("int", &[T::Object], T::Int),
    f("int", &[T::Str], T::Int),
    f("int", &[T::Decimal], T::Int),
    f("int", &[T::Bool], T::Int),
    f("int", &[T::Int], T::Int),
    f("interval", &[T::Str], T::RelativeDelta),
    f("joinstr", &[T::Set], T::Str),
    agg("last", &[T::Any], T::Any),
    f("leaf", &[T::Str], T::Str),
    f("length", &[T::Str], T::Int),
    f("length", &[T::Set], T::Int),
    f("length", &[T::List], T::Int),
    f("lower", &[T::Str], T::Str),
    agg("max", &[T::Any], T::Any),
    f("maxwidth", &[T::Str, T::Int], T::Str),
    f("meta", &[T::Str], T::Object),
    agg("min", &[T::Any], T::Any),
    f("month", &[T::Date], T::Int),
    f("neg", &[T::Inventory], T::Inventory),
    f("neg", &[T::Position], T::Position),
    f("neg", &[T::Amount], T::Amount),
    f("neg", &[T::Decimal], T::Decimal),
    f("number", &[T::Amount], T::Decimal),
    f("only", &[T::Str, T::Inventory], T::Amount),
    f("open_date", &[T::Str], T::Date),
    f("open_meta", &[T::Str, T::Str], T::Object),
    f("open_meta", &[T::Str], T::Dict),
    f("parent", &[T::Str], T::Str),
    f("parse_date", &[T::Str, T::Str], T::Date),
    f("parse_date", &[T::Str], T::Date),
    f("possign", &[T::Inventory, T::Str], T::Inventory),
    f("possign", &[T::Position, T::Str], T::Position),
    f("possign", &[T::Amount, T::Str], T::Amount),
    f("possign", &[T::Decimal, T::Str], T::Decimal),
    f("quarter", &[T::Date], T::Str),
    f("repr", &[T::Any], T::Str),
    f("root", &[T::Str, T::Int], T::Str),
    f("root", &[T::Str], T::Str),
    f("round", &[T::Int, T::Int], T::Int),
    f("round", &[T::Int], T::Int),
    f("round", &[T::Decimal, T::Int], T::Decimal),
    f("round", &[T::Decimal], T::Decimal),
    f("safediv", &[T::Decimal, T::Int], T::Decimal),
    f("safediv", &[T::Decimal, T::Decimal], T::Decimal),
    f("splitcomp", &[T::Str, T::Str, T::Int], T::Str),
    f("str", &[T::Any], T::Str),
    f("subst", &[T::Str, T::Str, T::Str], T::Str),
    f("substr", &[T::Str, T::Int, T::Int], T::Str),
    agg("sum", &[T::Int], T::Int),
    agg("sum", &[T::Decimal], T::Decimal),
    agg("sum", &[T::Amount], T::Inventory),
    agg("sum", &[T::Position], T::Inventory),
    agg("sum", &[T::Inventory], T::Inventory),
    f("today", &[], T::Date),
    f("units", &[T::Position], T::Amount),
    f("units", &[T::Inventory], T::Inventory),
    f("upper", &[T::Str], T::Str),
    f("value", &[T::Position, T::Date], T::Amount),
    f("value", &[T::Position], T::Amount),
    f("value", &[T::Inventory, T::Date], T::Inventory),
    f("value", &[T::Inventory], T::Inventory),
    f("weekday", &[T::Date], T::Str),
    f("year", &[T::Date], T::Int),
    f("yearmonth", &[T::Date], T::Date),
];

/// The operators; one entry per signature, in the order beanquery tries them.
pub const OPERATORS: &[Operator] = &[
    op(Op::Not, &[T::Any], T::Bool),
    op(Op::Neg, &[T::Decimal], T::Decimal),
    op(Op::Neg, &[T::Int], T::Int),
    op(Op::IsNull, &[T::Any], T::Bool),
    op(Op::IsNotNull, &[T::Any], T::Bool),
    op(Op::Mul, &[T::Int, T::Int], T::Int),
    op(Op::Mul, &[T::Int, T::Decimal], T::Decimal),
    op(Op::Mul, &[T::Decimal, T::Int], T::Decimal),
    op(Op::Mul, &[T::Decimal, T::Decimal], T::Decimal),
    op(Op::Div, &[T::Int, T::Decimal], T::Decimal),
    op(Op::Div, &[T::Decimal, T::Int], T::Decimal),
    op(Op::Div, &[T::Decimal, T::Decimal], T::Decimal),
    op(Op::Div, &[T::Int, T::Int], T::Decimal),
    op(Op::Mod, &[T::Decimal, T::Decimal], T::Decimal),
    op(Op::Mod, &[T::Int, T::Decimal], T::Decimal),
    op(Op::Mod, &[T::Decimal, T::Int], T::Decimal),
    op(Op::Mod, &[T::Int, T::Int], T::Int),
    op(
        Op::Add,
        &[T::RelativeDelta, T::RelativeDelta],
        T::RelativeDelta,
    ),
    op(Op::Add, &[T::RelativeDelta, T::Date], T::Date),
    op(Op::Add, &[T::Date, T::RelativeDelta], T::Date),
    op(Op::Add, &[T::Str, T::Str], T::Str),
    op(Op::Add, &[T::Int, T::Int], T::Int),
    op(Op::Add, &[T::Int, T::Decimal], T::Decimal),
    op(Op::Add, &[T::Decimal, T::Int], T::Decimal),
    op(Op::Add, &[T::Decimal, T::Decimal], T::Decimal),
    op(Op::Add, &[T::Date, T::Int], T::Date),
    op(Op::Add, &[T::Int, T::Date], T::Date),
    op(Op::Sub, &[T::RelativeDelta, T::RelativeDelta], T::Date),
    op(Op::Sub, &[T::RelativeDelta, T::Date], T::Date),
    op(Op::Sub, &[T::Date, T::RelativeDelta], T::Date),
    op(Op::Sub, &[T::Int, T::Int], T::Int),
    op(Op::Sub, &[T::Int, T::Decimal], T::Decimal),
    op(Op::Sub, &[T::Decimal, T::Int], T::Decimal),
    op(Op::Sub, &[T::Decimal, T::Decimal], T::Decimal),
    op(Op::Sub, &[T::Date, T::Int], T::Date),
    op(Op::Sub, &[T::Date, T::Date], T::Int),
    op(Op::Match, &[T::Str, T::Str], T::Bool),
    op(Op::NotMatch, &[T::Str, T::Str], T::Bool),
    op(Op::Matches, &[T::Str, T::Str], T::Bool),
    op(Op::In, &[T::Any, T::Dict], T::Bool),
    op(Op::In, &[T::Any, T::List], T::Bool),
    op(Op::In, &[T::Any, T::Set], T::Bool),
    op(Op::NotIn, &[T::Any, T::Dict], T::Bool),
    op(Op::NotIn, &[T::Any, T::List], T::Bool),
    op(Op::NotIn, &[T::Any, T::Set], T::Bool),
    op(Op::Eq, &[T::Int, T::Int], T::Bool),
    op(Op::Eq, &[T::Decimal, T::Int], T::Bool),
    op(Op::Eq, &[T::Int, T::Decimal], T::Bool),
    op(Op::Eq, &[T::Decimal, T::Decimal], T::Bool),
    op(Op::Eq, &[T::Date, T::Date], T::Bool),
    op(Op::Eq, &[T::Str, T::Str], T::Bool),
    op(Op::Ne, &[T::Int, T::Int], T::Bool),
    op(Op::Ne, &[T::Decimal, T::Int], T::Bool),
    op(Op::Ne, &[T::Int, T::Decimal], T::Bool),
    op(Op::Ne, &[T::Decimal, T::Decimal], T::Bool),
    op(Op::Ne, &[T::Date, T::Date], T::Bool),
    op(Op::Ne, &[T::Str, T::Str], T::Bool),
    op(Op::Gt, &[T::Int, T::Int], T::Bool),
    op(Op::Gt, &[T::Decimal, T::Int], T::Bool),
    op(Op::Gt, &[T::Int, T::Decimal], T::Bool),
    op(Op::Gt, &[T::Decimal, T::Decimal], T::Bool),
    op(Op::Gt, &[T::Date, T::Date], T::Bool),
    op(Op::Gt, &[T::Str, T::Str], T::Bool),
    op(Op::Ge, &[T::Int, T::Int], T::Bool),
    op(Op::Ge, &[T::Decimal, T::Int], T::Bool),
    op(Op::Ge, &[T::Int, T::Decimal], T::Bool),
    op(Op::Ge, &[T::Decimal, T::Decimal], T::Bool),
    op(Op::Ge, &[T::Date, T::Date], T::Bool),
    op(Op::Ge, &[T::Str, T::Str], T::Bool),
    op(Op::Lt, &[T::Int, T::Int], T::Bool),
    op(Op::Lt, &[T::Decimal, T::Int], T::Bool),
    op(Op::Lt, &[T::Int, T::Decimal], T::Bool),
    op(Op::Lt, &[T::Decimal, T::Decimal], T::Bool),
    op(Op::Lt, &[T::Date, T::Date], T::Bool),
    op(Op::Lt, &[T::Str, T::Str], T::Bool),
    op(Op::Le, &[T::Int, T::Int], T::Bool),
    op(Op::Le, &[T::Decimal, T::Int], T::Bool),
    op(Op::Le, &[T::Int, T::Decimal], T::Bool),
    op(Op::Le, &[T::Decimal, T::Decimal], T::Bool),
    op(Op::Le, &[T::Date, T::Date], T::Bool),
    op(Op::Le, &[T::Str, T::Str], T::Bool),
    op(Op::Between, &[T::Int, T::Int, T::Int], T::Bool),
    op(Op::Between, &[T::Int, T::Int, T::Decimal], T::Bool),
    op(Op::Between, &[T::Int, T::Decimal, T::Int], T::Bool),
    op(Op::Between, &[T::Int, T::Decimal, T::Decimal], T::Bool),
    op(Op::Between, &[T::Decimal, T::Int, T::Int], T::Bool),
    op(Op::Between, &[T::Decimal, T::Int, T::Decimal], T::Bool),
    op(Op::Between, &[T::Decimal, T::Decimal, T::Int], T::Bool),
    op(Op::Between, &[T::Decimal, T::Decimal, T::Decimal], T::Bool),
    op(Op::Between, &[T::Date, T::Date, T::Date], T::Bool),
    op(Op::Between, &[T::Str, T::Str, T::Str], T::Bool),
];

/// The types with attributes (`entry.narration`, `date.year`), each with its attributes in order.
pub const STRUCTURES: &[(Type, &[(&str, Type)])] = &[
    (T::Amount, &[("number", T::Decimal), ("currency", T::Str)]),
    (
        T::Close,
        &[
            ("meta", T::Metadata),
            ("date", T::Date),
            ("account", T::Str),
        ],
    ),
    (
        T::Cost,
        &[
            ("number", T::Decimal),
            ("currency", T::Str),
            ("date", T::Date),
            ("label", T::Str),
        ],
    ),
    (
        T::Date,
        &[("year", T::Int), ("month", T::Int), ("day", T::Int)],
    ),
    (
        T::Open,
        &[
            ("meta", T::Metadata),
            ("date", T::Date),
            ("account", T::Str),
            ("currencies", T::List),
            ("booking", T::Booking),
        ],
    ),
    (T::Position, &[("units", T::Amount), ("cost", T::Cost)]),
    (
        T::Transaction,
        &[
            ("meta", T::Metadata),
            ("date", T::Date),
            ("flag", T::Str),
            ("payee", T::Str),
            ("narration", T::Str),
            ("tags", T::Set),
            ("links", T::Set),
            ("accounts", T::StrSet),
        ],
    ),
];

/// The attributes of a type, if it has any.
pub fn attributes(t: Type) -> Option<&'static [(&'static str, Type)]> {
    STRUCTURES.iter().find(|(s, _)| *s == t).map(|(_, a)| *a)
}

/// The columns `SELECT *` selects from a table.
pub fn wildcard(table: &str) -> &'static [&'static str] {
    WILDCARDS
        .iter()
        .find(|(n, _)| *n == table)
        .map_or(&[], |(_, c)| *c)
}

/// The table's columns, by name.
pub fn table(name: &str) -> Option<&'static [(&'static str, Type)]> {
    TABLES.iter().find(|(n, _)| *n == name).map(|(_, c)| *c)
}

/// The catalog as JSON, in the shape `oracle/query_catalog.py` writes.
pub fn to_json() -> String {
    fn names(ts: &[Type]) -> String {
        ts.iter()
            .map(|t| format!("\"{}\"", t.name()))
            .collect::<Vec<_>>()
            .join(", ")
    }
    let tables = TABLES
        .iter()
        .map(|(n, cols)| {
            let cols = cols
                .iter()
                .map(|(c, t)| format!("[\"{c}\", \"{}\"]", t.name()))
                .collect::<Vec<_>>()
                .join(", ");
            format!("\"{n}\": [{cols}]")
        })
        .collect::<Vec<_>>()
        .join(", ");
    let wildcards = WILDCARDS
        .iter()
        .map(|(n, cols)| {
            let cols = cols
                .iter()
                .map(|c| format!("\"{c}\""))
                .collect::<Vec<_>>()
                .join(", ");
            format!("\"{n}\": [{cols}]")
        })
        .collect::<Vec<_>>()
        .join(", ");
    let structures = STRUCTURES
        .iter()
        .map(|(t, attrs)| {
            let attrs = attrs
                .iter()
                .map(|(a, t)| format!("[\"{a}\", \"{}\"]", t.name()))
                .collect::<Vec<_>>()
                .join(", ");
            format!("\"{}\": [{attrs}]", t.name())
        })
        .collect::<Vec<_>>()
        .join(", ");
    let functions = FUNCTIONS
        .iter()
        .map(|f| {
            format!(
                "{{\"name\": \"{}\", \"args\": [{}], \"result\": \"{}\", \"aggregate\": {}}}",
                f.name,
                names(f.args),
                f.result.name(),
                f.aggregate
            )
        })
        .collect::<Vec<_>>()
        .join(",\n ");
    let operators = OPERATORS
        .iter()
        .map(|o| {
            format!(
                "{{\"op\": \"{}\", \"args\": [{}], \"result\": \"{}\"}}",
                o.op.name(),
                names(o.args),
                o.result.name()
            )
        })
        .collect::<Vec<_>>()
        .join(",\n ");
    format!(
        "{{\"tables\": {{{tables}}},\n \"wildcards\": {{{wildcards}}},\n \"structures\": {{{structures}}},\n \"functions\": [\n {functions}],\n \"operators\": [\n {operators}]}}\n"
    )
}
