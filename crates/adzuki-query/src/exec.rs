//! Runs a compiled [`Plan`] over a loaded ledger: the table's rows, the filter, grouping and aggregates, ordering,
//! `DISTINCT`, `LIMIT` and `PIVOT BY`, with beanquery's semantics: an operator or function given a null gives null,
//! a filter keeps a row only when it is true.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::Arc;

use adzuki_core::data::{Directive, Kind, Maybe, MetaValue, Posting, PostingCost};
use adzuki_core::inventory::{Inventory, Position};
use adzuki_core::{Date, Decimal};
use adzuki_engine::Parsed;
use regex::{Regex, RegexBuilder};

use crate::catalog::{FUNCTIONS, OPERATORS, Op};
use crate::compile::{Node, Plan, Source, Typed};
use crate::prices::PriceMap;
use crate::value::{Interval, Type, Value, int_dec, lineno};

/// A query's result.
#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    pub columns: Vec<(String, Type)>,
    pub rows: Vec<Vec<Value>>,
}

/// One row of a table: the values of its columns, read when asked for.
enum Row<'a> {
    Values(Vec<Value>),
    Posting {
        entry: &'a Arc<Directive>,
        posting: &'a Posting,
        balance: Option<Inventory>,
    },
    /// An entry of the `entries` table: its generic columns.
    Entry(&'a Arc<Directive>),
    /// An entry of a table of one kind (`balances`, `events`, …): that kind's columns.
    Kind(&'a Arc<Directive>),
    Account {
        name: &'a str,
        open: Option<&'a Arc<Directive>>,
        close: Option<&'a Arc<Directive>>,
    },
}

/// What evaluation reads: the row, the group's aggregates, compiled regexes.
struct Ctx<'r, 'a> {
    row: &'r Row<'a>,
    columns: &'r [(String, Type)],
    aggregates: &'r [Value],
}

/// Runs a plan.
pub fn run(ledger: &Parsed, plan: &Plan) -> Table {
    let mut ev = Eval {
        regexes: HashMap::new(),
        env: Env::new(ledger),
    };
    ev.run(ledger, plan)
}

/// What functions read from the whole ledger: prices, each account's Open and Close, each commodity's entry.
struct Env {
    prices: PriceMap,
    opens: HashMap<String, Arc<Directive>>,
    closes: HashMap<String, Arc<Directive>>,
    commodities: HashMap<String, Arc<Directive>>,
    /// The five root accounts' names, in Beancount's order: assets, liabilities, equity, income, expenses.
    roots: [String; 5],
}

impl Env {
    fn new(ledger: &Parsed) -> Self {
        let mut env = Env {
            prices: PriceMap::new(ledger.directives.iter().map(|d| &**d)),
            opens: HashMap::new(),
            closes: HashMap::new(),
            commodities: HashMap::new(),
            roots: ledger.options.root_names().map(str::to_owned),
        };
        for d in &ledger.directives {
            match &d.kind {
                Kind::Open { account, .. } => {
                    env.opens
                        .entry(account.clone())
                        .or_insert_with(|| d.clone());
                }
                Kind::Close { account } => {
                    env.closes
                        .entry(account.clone())
                        .or_insert_with(|| d.clone());
                }
                Kind::Commodity { currency } => {
                    env.commodities
                        .entry(currency.clone())
                        .or_insert_with(|| d.clone());
                }
                _ => {}
            }
        }
        env
    }
}

struct Eval {
    regexes: HashMap<String, Option<Regex>>,
    env: Env,
}

/// A metadata dict's value for `key`, or null.
fn lookup(dict: Value, key: &Value) -> Value {
    match (dict, key) {
        (Value::Dict(d), Value::Str(k)) => d
            .into_iter()
            .find(|(x, _)| x == k)
            .map_or(Value::Null, |x| x.1),
        _ => Value::Null,
    }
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

fn meta_value(v: &MetaValue) -> Value {
    match v {
        MetaValue::Str(s) | MetaValue::Account(s) => Value::Str(s.clone()),
        MetaValue::Number(n) => Value::Decimal(*n),
        MetaValue::Date(d) => Value::Date(*d),
        MetaValue::Bool(b) => Value::Bool(*b),
        MetaValue::Null => Value::Null,
        MetaValue::Amount(a) => match (some_num(&a.number), some_str(&a.currency)) {
            (Some(n), Some(c)) => Value::Amount(n, c.to_owned()),
            _ => Value::Null,
        },
        MetaValue::Tolerances(t) => Value::Dict(
            t.per_currency
                .iter()
                .map(|(c, n)| (c.clone(), Value::Decimal(*n)))
                .collect(),
        ),
    }
}

/// Metadata as beanquery reads it: `filename` and `lineno`, then the entry's keys.
fn meta_dict(m: &adzuki_core::data::Meta) -> Value {
    let mut d = vec![
        ("filename".to_owned(), Value::Str(m.file.to_string())),
        ("lineno".to_owned(), Value::Int(lineno(m))),
    ];
    d.extend(m.entries.iter().map(|(k, v)| (k.clone(), meta_value(v))));
    Value::Dict(d)
}

fn accounts_of(d: &Directive) -> Vec<String> {
    match &d.kind {
        Kind::Transaction { postings, .. } => postings.iter().map(|p| p.account.clone()).collect(),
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
}

/// A stable identifier of an entry (beanquery's is an MD5 of its Python fields; see deviations.md).
fn entry_id(d: &Directive) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    d.meta.file.hash(&mut h);
    d.meta.line.hash(&mut h);
    format!("{:016x}", h.finish())
}

fn amount(a: &adzuki_core::data::Amount) -> Value {
    match (some_num(&a.number), some_str(&a.currency)) {
        (Some(n), Some(c)) => Value::Amount(n, c.to_owned()),
        _ => Value::Null,
    }
}

/// The columns of an entry, as the `entries` table and the entry-reading columns of `postings` give them.
fn entry_column(d: &Arc<Directive>, name: &str) -> Value {
    let txn = match &d.kind {
        Kind::Transaction {
            flag,
            payee,
            narration,
            tags,
            links,
            ..
        } => Some((flag, payee, narration, tags, links)),
        _ => None,
    };
    match name {
        "id" => Value::Str(entry_id(d)),
        "type" => Value::Str(d.type_name().to_lowercase()),
        "filename" => Value::Str(d.meta.file.to_string()),
        "lineno" => Value::Int(lineno(&d.meta)),
        "date" => Value::Date(d.date),
        "year" => Value::Int(i64::from(d.date.year)),
        "month" => Value::Int(i64::from(d.date.month)),
        "day" => Value::Int(i64::from(d.date.day)),
        "flag" => opt(txn, |t| Value::Str(t.0.to_string())),
        "payee" => opt(txn.and_then(|t| t.1.clone()), Value::Str),
        "narration" => opt(txn, |t| Value::Str(t.2.clone())),
        "description" => opt(txn, |t| {
            Value::Str(match t.1 {
                Some(p) if !p.is_empty() => format!("{p} | {}", t.2),
                _ => t.2.clone(),
            })
        }),
        "tags" => match &d.kind {
            Kind::Transaction { tags, .. }
            | Kind::Note { tags, .. }
            | Kind::Document { tags, .. } => set(tags.iter().cloned()),
            _ => Value::Null,
        },
        "links" => match &d.kind {
            Kind::Transaction { links, .. }
            | Kind::Note { links, .. }
            | Kind::Document { links, .. } => set(links.iter().cloned()),
            _ => Value::Null,
        },
        "meta" => meta_dict(&d.meta),
        "accounts" => set(accounts_of(d)),
        _ => Value::Null,
    }
}

impl Row<'_> {
    fn get(&self, name: &str) -> Value {
        match self {
            Row::Values(_) => unreachable!("read by index"),
            Row::Entry(d) => entry_column(d, name),
            Row::Kind(d) => match (&d.kind, name) {
                (Kind::Balance { account, .. }, "account")
                | (Kind::Note { account, .. }, "account")
                | (Kind::Document { account, .. }, "account") => Value::Str(account.clone()),
                (Kind::Balance { amount: a, .. }, "amount")
                | (Kind::Price { amount: a, .. }, "amount") => amount(a),
                (Kind::Balance { tolerance, .. }, "tolerance") => opt(*tolerance, Value::Decimal),
                (Kind::Balance { diff_amount, .. }, "discrepancy") => {
                    opt(diff_amount.as_ref(), amount)
                }
                (Kind::Commodity { currency }, "name")
                | (Kind::Price { currency, .. }, "currency") => Value::Str(currency.clone()),
                (Kind::Document { filename, .. }, "filename") => Value::Str(filename.clone()),
                (Kind::Note { comment, .. }, "comment") => Value::Str(comment.clone()),
                (Kind::Event { kind, .. }, "type") => Value::Str(kind.clone()),
                (Kind::Event { description, .. }, "description") => Value::Str(description.clone()),
                _ => entry_column(d, name),
            },
            Row::Account {
                name: a,
                open,
                close,
            } => match name {
                "account" => Value::Str((*a).to_owned()),
                "open" => opt(*open, |d| Value::Entry(d.clone())),
                _ => opt(*close, |d| Value::Entry(d.clone())),
            },
            Row::Posting {
                entry,
                posting: p,
                balance,
            } => {
                let pos = position(p);
                let cost = pos.as_ref().and_then(|p| p.cost.clone());
                match name {
                    "type" | "id" | "date" | "year" | "month" | "day" | "flag" | "payee"
                    | "narration" | "description" | "tags" | "links" | "accounts" => {
                        entry_column(entry, name)
                    }
                    // a posting's own metadata: null for one made without (a summary's)
                    "filename" | "lineno" | "location" => match &p.meta {
                        None => Value::Null,
                        Some(m) => match name {
                            "filename" => Value::Str(m.file.to_string()),
                            "lineno" => Value::Int(lineno(m)),
                            _ => Value::Str(format!("{}:{:8}:", m.file, m.line)),
                        },
                    },
                    "posting_flag" => opt(p.flag, |f| Value::Str(f.to_string())),
                    "account" => Value::Str(p.account.clone()),
                    "other_accounts" => {
                        let all = match &entry.kind {
                            Kind::Transaction { postings, .. } => postings.as_slice(),
                            _ => &[],
                        };
                        set(all
                            .iter()
                            .filter(|q| !std::ptr::eq(*q, *p))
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
                    "price" => opt(p.price.as_ref(), amount),
                    "weight" => opt(weight(p), |(n, c)| Value::Amount(n, c)),
                    "balance" => opt(balance.clone(), Value::Inventory),
                    "meta" => opt(p.meta.as_ref(), meta_dict),
                    "entry" => Value::Entry((*entry).clone()),
                    _ => Value::Null,
                }
            }
        }
    }
}

/// The rows of a catalog table.
fn table_rows<'a>(ledger: &'a Parsed, table: &str, entries: &[&'a Arc<Directive>]) -> Vec<Row<'a>> {
    let kind = |want: fn(&Kind) -> bool| -> Vec<Row<'a>> {
        entries
            .iter()
            .filter(|d| want(&d.kind))
            .map(|d| Row::Kind(d))
            .collect()
    };
    match table {
        "postings" => {
            let mut out = Vec::new();
            for d in entries {
                if let Kind::Transaction { postings, .. } = &d.kind {
                    for p in postings {
                        out.push(Row::Posting {
                            entry: d,
                            posting: p,
                            balance: None,
                        });
                    }
                }
            }
            out
        }
        "entries" => entries.iter().map(|d| Row::Entry(d)).collect(),
        "transactions" => kind(|k| matches!(k, Kind::Transaction { .. })),
        "balances" => kind(|k| matches!(k, Kind::Balance { .. })),
        "commodities" => kind(|k| matches!(k, Kind::Commodity { .. })),
        "documents" => kind(|k| matches!(k, Kind::Document { .. })),
        "events" => kind(|k| matches!(k, Kind::Event { .. })),
        "notes" => kind(|k| matches!(k, Kind::Note { .. })),
        "prices" => kind(|k| matches!(k, Kind::Price { .. })),
        "accounts" => {
            let mut order: Vec<&'a str> = Vec::new();
            let mut opens: HashMap<&'a str, &'a Arc<Directive>> = HashMap::new();
            let mut closes: HashMap<&'a str, &'a Arc<Directive>> = HashMap::new();
            for d in &ledger.directives {
                match &d.kind {
                    Kind::Open { account, .. } => {
                        if !opens.contains_key(account.as_str())
                            && !closes.contains_key(account.as_str())
                        {
                            order.push(account);
                        }
                        opens.entry(account).or_insert(d);
                    }
                    Kind::Close { account } => {
                        if !opens.contains_key(account.as_str())
                            && !closes.contains_key(account.as_str())
                        {
                            order.push(account);
                        }
                        closes.entry(account).or_insert(d);
                    }
                    _ => {}
                }
            }
            order
                .into_iter()
                .map(|a| Row::Account {
                    name: a,
                    open: opens.get(a).copied(),
                    close: closes.get(a).copied(),
                })
                .collect()
        }
        _ => Vec::new(),
    }
}

fn reads_column(n: &Node, col: usize) -> bool {
    match n {
        Node::Column(c) => *c == col,
        Node::Const(_) | Node::Aggregate(_) | Node::Row => false,
        Node::Func(_, a) | Node::Op(_, a) | Node::List(a) => {
            a.iter().any(|x| reads_column(&x.node, col))
        }
        Node::Cast(a) | Node::Attr(a, _) => reads_column(&a.node, col),
        Node::And(a, b) | Node::Or(a, b) | Node::Subscript(a, b) => {
            reads_column(&a.node, col) || reads_column(&b.node, col)
        }
    }
}

fn dec(v: &Value) -> Option<Decimal> {
    match v {
        Value::Int(i) => Some(int_dec(*i)),
        Value::Decimal(d) => Some(*d),
        _ => None,
    }
}

/// Python's truth value.
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Int(i) => *i != 0,
        Value::Decimal(d) => !d.is_zero(),
        Value::Str(s) => !s.is_empty(),
        Value::Set(s) | Value::List(s) => !s.is_empty(),
        Value::Dict(d) => !d.is_empty(),
        Value::Inventory(i) => !i.is_empty(),
        _ => true,
    }
}

/// A key equal for equal values: grouping and DISTINCT.
fn key(v: &Value) -> String {
    match v {
        Value::Decimal(d) => format!("n{}", d.normalize()),
        Value::Int(i) => format!("n{i}"),
        Value::Amount(n, c) => format!("a{} {c}", n.normalize()),
        other => format!("{:?}", other),
    }
}

/// Days since 0001-01-01 (Python's `date.toordinal() - 1`).
fn ordinal(d: Date) -> i64 {
    let (y, m, day) = (i64::from(d.year), i64::from(d.month), i64::from(d.day));
    let (y2, m2) = if m <= 2 { (y - 1, m + 12) } else { (y, m) };
    365 * y2 + y2 / 4 - y2 / 100 + y2 / 400 + (153 * (m2 - 3) + 2) / 5 + day - 307
}

fn from_ordinal(n: i64) -> Option<Date> {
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
    Date::new(if m <= 2 { y + 1 } else { y }, m, d)
}

pub(crate) fn add_days(d: Date, n: i64) -> Option<Date> {
    from_ordinal(ordinal(d) + n)
}

fn days_in_month(y: i64, m: i64) -> i64 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        _ => 28,
    }
}

/// `date + relativedelta`: months first, the day clipped to the month's end, then days.
fn add_interval(d: Date, i: Interval, sign: i64) -> Option<Date> {
    let months = i64::from(d.year) * 12 + i64::from(d.month) - 1 + sign * (i.years * 12 + i.months);
    let (y, m) = (months.div_euclid(12), months.rem_euclid(12) + 1);
    let day = i64::from(d.day).min(days_in_month(y, m));
    add_days(Date::new(y, m, day)?, sign * i.days)
}

/// `interval('3 months')`: a number and a unit, singular or plural.
fn parse_interval(s: &str) -> Option<Interval> {
    let mut it = s.split_whitespace();
    let n: i64 = it.next()?.parse().ok()?;
    let unit = it.next()?;
    if it.next().is_some() {
        return None;
    }
    let unit = unit.strip_suffix('s').unwrap_or(unit);
    Some(match unit {
        "day" => Interval {
            days: n,
            ..Default::default()
        },
        "month" => Interval {
            months: n,
            ..Default::default()
        },
        "year" => Interval {
            years: n,
            ..Default::default()
        },
        _ => return None,
    })
}

fn order(a: &Value, b: &Value) -> Ordering {
    a.order(b)
}

impl Eval {
    fn regex(&mut self, pattern: &str) -> Option<&Regex> {
        self.regexes
            .entry(pattern.to_owned())
            .or_insert_with(|| {
                RegexBuilder::new(pattern)
                    .case_insensitive(true)
                    .build()
                    .ok()
            })
            .as_ref()
    }

    fn eval(&mut self, t: &Typed, ctx: &Ctx) -> Value {
        match &t.node {
            Node::Column(i) => match ctx.row {
                Row::Values(v) => v[*i].clone(),
                r => r.get(&ctx.columns[*i].0),
            },
            Node::Const(v) => v.clone(),
            Node::Aggregate(i) => ctx.aggregates[*i].clone(),
            Node::Row => match ctx.row {
                Row::Entry(d) | Row::Kind(d) => Value::Entry((*d).clone()),
                _ => Value::Null,
            },
            Node::And(a, b) => {
                let l = self.eval(a, ctx);
                if !truthy(&l) {
                    return Value::Bool(false);
                }
                Value::Bool(truthy(&self.eval(b, ctx)))
            }
            Node::Or(a, b) => {
                let l = self.eval(a, ctx);
                if truthy(&l) {
                    return Value::Bool(true);
                }
                Value::Bool(truthy(&self.eval(b, ctx)))
            }
            Node::Cast(a) => cast(self.eval(a, ctx), t.ty),
            Node::List(items) => Value::Dict(
                items
                    .iter()
                    .map(|x| (String::new(), self.eval(x, ctx)))
                    .collect(),
            ),
            Node::Attr(base, i) => attribute(self.eval(base, ctx), *i),
            Node::Subscript(base, k) => {
                let (b, k) = (self.eval(base, ctx), self.eval(k, ctx));
                match (b, k) {
                    (Value::Dict(d), Value::Str(k)) => d
                        .into_iter()
                        .find(|(x, _)| *x == k)
                        .map_or(Value::Null, |x| x.1),
                    _ => Value::Null,
                }
            }
            Node::Func(i, args) => {
                let a: Vec<Value> = args.iter().map(|x| self.eval(x, ctx)).collect();
                match self.contextual(FUNCTIONS[*i].name, &a, ctx.row) {
                    Some(v) => v,
                    None => self.function(*i, a),
                }
            }
            Node::Op(i, args) => {
                let a: Vec<Value> = args.iter().map(|x| self.eval(x, ctx)).collect();
                self.operator(OPERATORS[*i].op, a)
            }
        }
    }

    /// The functions that read the row's entry or the whole ledger; `None` for the others.
    fn contextual(&self, name: &str, a: &[Value], row: &Row) -> Option<Value> {
        use Value as V;
        let (entry_meta, posting_meta) = match row {
            Row::Posting { entry, posting, .. } => (
                Some(meta_dict(&entry.meta)),
                Some(
                    posting
                        .meta
                        .as_ref()
                        .map_or_else(|| V::Dict(Vec::new()), meta_dict),
                ),
            ),
            Row::Entry(d) | Row::Kind(d) => (Some(meta_dict(&d.meta)), None),
            _ => (None, None),
        };
        let date = |v: Option<&Value>| match v {
            Some(V::Date(d)) => Some(*d),
            _ => None,
        };
        let entry_dict = |d: Option<&Arc<Directive>>| d.map(|d| meta_dict(&d.meta));
        Some(match (name, a) {
            ("meta", [k]) => posting_meta.map_or(V::Null, |m| lookup(m, k)),
            ("entry_meta", [k]) => entry_meta.map_or(V::Null, |m| lookup(m, k)),
            ("any_meta", [k]) => {
                let p = posting_meta.map_or(V::Null, |m| lookup(m, k));
                if matches!(p, V::Null) {
                    entry_meta.map_or(V::Null, |m| lookup(m, k))
                } else {
                    p
                }
            }
            ("open_meta", [V::Str(acc), rest @ ..]) => {
                let m = entry_dict(self.env.opens.get(acc)).unwrap_or(V::Null);
                match rest {
                    [k] => lookup(m, k),
                    _ => m,
                }
            }
            ("commodity_meta" | "currency_meta", [V::Str(c), rest @ ..]) => {
                let m = entry_dict(self.env.commodities.get(c)).unwrap_or(V::Null);
                match rest {
                    [k] => lookup(m, k),
                    _ => m,
                }
            }
            ("account_sortkey", [V::Str(acc)]) => {
                let root = acc.split(':').next().unwrap_or("");
                opt(self.env.roots.iter().position(|r| r == root), |i| {
                    V::Str(format!("{i}-{acc}"))
                })
            }
            ("open_date", [V::Str(acc)]) => opt(self.env.opens.get(acc), |d| V::Date(d.date)),
            ("close_date", [V::Str(acc)]) => opt(self.env.closes.get(acc), |d| V::Date(d.date)),
            ("getprice", [V::Str(b), V::Str(q), rest @ ..]) => {
                opt(self.env.prices.rate(b, q, date(rest.first())), V::Decimal)
            }
            ("convert", [x, V::Str(target), rest @ ..]) => {
                let d = date(rest.first());
                let pm = &self.env.prices;
                match x {
                    V::Amount(n, c) => {
                        let (n, c) = pm.convert(*n, c, target, d, None);
                        V::Amount(n, c)
                    }
                    V::Position(p) => {
                        let (n, c) = pm.convert(
                            p.number,
                            &p.currency,
                            target,
                            d,
                            p.cost.as_ref().map(|c| c.currency.as_str()),
                        );
                        V::Amount(n, c)
                    }
                    V::Inventory(inv) => {
                        let mut out = Inventory::default();
                        for p in inv.iter() {
                            let (n, c) = pm.convert(
                                p.number,
                                &p.currency,
                                target,
                                d,
                                p.cost.as_ref().map(|c| c.currency.as_str()),
                            );
                            out.add(n, &c, None);
                        }
                        V::Inventory(out)
                    }
                    _ => V::Null,
                }
            }
            ("value", [x, rest @ ..]) => {
                let d = date(rest.first());
                match x {
                    V::Position(p) => {
                        let (n, c) = self.env.prices.value(p, d);
                        V::Amount(n, c)
                    }
                    V::Inventory(inv) => {
                        let mut out = Inventory::default();
                        for p in inv.iter() {
                            let (n, c) = self.env.prices.value(p, d);
                            out.add(n, &c, None);
                        }
                        V::Inventory(out)
                    }
                    _ => V::Null,
                }
            }
            _ => return None,
        })
    }

    fn operator(&mut self, op: Op, a: Vec<Value>) -> Value {
        use Value as V;
        match op {
            Op::Not => return V::Bool(!truthy(&a[0])),
            Op::IsNull => return V::Bool(matches!(a[0], V::Null)),
            Op::IsNotNull => return V::Bool(!matches!(a[0], V::Null)),
            _ => {}
        }
        if a.iter().any(|v| matches!(v, V::Null)) {
            return V::Null;
        }
        match op {
            Op::Neg => match &a[0] {
                V::Int(i) => V::Int(-i),
                V::Decimal(d) => V::Decimal(-*d),
                _ => V::Null,
            },
            Op::Eq => V::Bool(order(&a[0], &a[1]) == Ordering::Equal),
            Op::Ne => V::Bool(order(&a[0], &a[1]) != Ordering::Equal),
            Op::Lt => V::Bool(order(&a[0], &a[1]) == Ordering::Less),
            Op::Le => V::Bool(order(&a[0], &a[1]) != Ordering::Greater),
            Op::Gt => V::Bool(order(&a[0], &a[1]) == Ordering::Greater),
            Op::Ge => V::Bool(order(&a[0], &a[1]) != Ordering::Less),
            Op::Between => V::Bool(
                order(&a[1], &a[0]) != Ordering::Greater
                    && order(&a[0], &a[2]) != Ordering::Greater,
            ),
            Op::Match | Op::NotMatch | Op::Matches => {
                let (s, p) = if op == Op::Matches {
                    (&a[1], &a[0])
                } else {
                    (&a[0], &a[1])
                };
                let (V::Str(s), V::Str(p)) = (s, p) else {
                    return V::Null;
                };
                let s = s.clone();
                match self.regex(p) {
                    Some(r) => {
                        let m = r.is_match(&s);
                        V::Bool(if op == Op::NotMatch { !m } else { m })
                    }
                    None => V::Null,
                }
            }
            Op::In | Op::NotIn => {
                let found = match &a[1] {
                    V::Set(s) | V::List(s) => match &a[0] {
                        V::Str(x) => s.contains(x),
                        _ => false,
                    },
                    V::Dict(d) => d.iter().any(|(k, v)| {
                        if k.is_empty() {
                            order(v, &a[0]) == Ordering::Equal && v.ty() == a[0].ty()
                        } else {
                            matches!(&a[0], V::Str(x) if x == k)
                        }
                    }),
                    _ => false,
                };
                V::Bool(if op == Op::In { found } else { !found })
            }
            Op::Add | Op::Sub | Op::Mul | Op::Div | Op::Mod => arith(op, &a[0], &a[1]),
            Op::IsNull | Op::IsNotNull | Op::Not => unreachable!(),
        }
    }

    fn function(&mut self, i: usize, a: Vec<Value>) -> Value {
        use Value as V;
        let f = &FUNCTIONS[i];
        // these read nulls themselves
        match f.name {
            "str" => {
                return opt((!matches!(a[0], V::Null)).then(|| a[0].clone()), |v| {
                    V::Str(text(&v))
                });
            }
            "repr" => return V::Str(repr(&a[0])),
            "bool" => return V::Bool(truthy(&a[0])),
            "today" => return today(),
            "getitem" => {
                let default = a.get(2).cloned().unwrap_or(V::Null);
                return match (&a[0], &a[1]) {
                    (V::Dict(d), V::Str(k)) => d
                        .iter()
                        .find(|(x, _)| x == k)
                        .map_or(default, |x| x.1.clone()),
                    _ => default,
                };
            }
            _ => {}
        }
        if a.iter().any(|v| matches!(v, V::Null)) {
            return V::Null;
        }
        match (f.name, a.as_slice()) {
            ("abs", [V::Decimal(d)]) => V::Decimal(d.abs()),
            ("abs", [V::Position(p)]) => V::Position(Position {
                number: p.number.abs(),
                ..p.clone()
            }),
            ("abs", [V::Inventory(inv)]) => {
                let mut out = Inventory::default();
                for p in inv.iter() {
                    out.add(p.number.abs(), &p.currency, p.cost.as_ref());
                }
                V::Inventory(out)
            }
            ("neg", [V::Decimal(d)]) => V::Decimal(-*d),
            ("neg", [V::Amount(n, c)]) => V::Amount(-*n, c.clone()),
            ("neg", [V::Position(p)]) => V::Position(Position {
                number: -p.number,
                ..p.clone()
            }),
            ("neg", [V::Inventory(inv)]) => {
                let mut out = Inventory::default();
                for p in inv.iter() {
                    out.add(-p.number, &p.currency, p.cost.as_ref());
                }
                V::Inventory(out)
            }
            ("units", [V::Position(p)]) => V::Amount(p.number, p.currency.clone()),
            ("units", [V::Inventory(inv)]) => {
                let mut out = Inventory::default();
                for p in inv.iter() {
                    out.add(p.number, &p.currency, None);
                }
                V::Inventory(out)
            }
            ("cost", [V::Position(p)]) => {
                let (n, c) = cost_of(p);
                V::Amount(n, c)
            }
            ("cost", [V::Inventory(inv)]) => {
                let mut out = Inventory::default();
                for p in inv.iter() {
                    let (n, c) = cost_of(p);
                    out.add(n, &c, None);
                }
                V::Inventory(out)
            }
            ("number", [V::Amount(n, _)]) => V::Decimal(*n),
            ("currency" | "commodity", [V::Amount(_, c)]) => V::Str(c.clone()),
            ("year", [V::Date(d)]) => V::Int(i64::from(d.year)),
            ("month", [V::Date(d)]) => V::Int(i64::from(d.month)),
            ("day", [V::Date(d)]) => V::Int(i64::from(d.day)),
            ("weekday", [V::Date(d)]) => V::Str(
                ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]
                    [ordinal(*d).rem_euclid(7) as usize]
                    .into(),
            ),
            ("quarter", [V::Date(d)]) => {
                V::Str(format!("{:04}-Q{}", d.year, (d.month - 1) / 3 + 1))
            }
            ("yearmonth", [V::Date(d)]) => {
                opt(Date::new(i64::from(d.year), i64::from(d.month), 1), V::Date)
            }
            ("date_add", [V::Date(d), V::Int(n)]) => opt(add_days(*d, *n), V::Date),
            ("date_diff", [V::Date(a), V::Date(b)]) => V::Int(ordinal(*a) - ordinal(*b)),
            ("date", [V::Int(y), V::Int(m), V::Int(d)]) => opt(Date::new(*y, *m, *d), V::Date),
            ("date", [V::Date(d)]) => V::Date(*d),
            ("date", [V::Str(s)]) => opt(parse_date(s), V::Date),
            ("date", [v]) => match v {
                V::Date(d) => V::Date(*d),
                V::Str(s) => opt(parse_date(s), V::Date),
                _ => V::Null,
            },
            ("parse_date", [V::Str(s), ..]) => opt(parse_date(s), V::Date),
            ("interval", [V::Str(s)]) => opt(parse_interval(s), V::Interval),
            ("parent", [V::Str(s)]) => s
                .rsplit_once(':')
                .map_or(V::Null, |(p, _)| V::Str(p.to_owned())),
            ("leaf", [V::Str(s)]) => V::Str(s.rsplit(':').next().unwrap_or(s).to_owned()),
            ("root", [V::Str(s)]) => V::Str(s.split(':').next().unwrap_or(s).to_owned()),
            ("root", [V::Str(s), V::Int(n)]) => V::Str(
                s.split(':')
                    .take(usize::try_from(*n).unwrap_or(0))
                    .collect::<Vec<_>>()
                    .join(":"),
            ),
            ("length", [V::Str(s)]) => V::Int(s.chars().count() as i64),
            ("length", [V::Set(s) | V::List(s)]) => V::Int(s.len() as i64),
            ("lower", [V::Str(s)]) => V::Str(s.to_lowercase()),
            ("upper", [V::Str(s)]) => V::Str(s.to_uppercase()),
            ("maxwidth", [V::Str(s), V::Int(n)]) => {
                // Python's textwrap.shorten: whitespace collapsed, then whole words and " [...]" within the width
                let n = usize::try_from(*n).unwrap_or(0);
                let words: Vec<&str> = s.split_whitespace().collect();
                let all = words.join(" ");
                if all.chars().count() <= n {
                    return V::Str(all);
                }
                let mut kept = String::new();
                for w in words {
                    let next = if kept.is_empty() {
                        w.to_owned()
                    } else {
                        format!("{kept} {w}")
                    };
                    if next.chars().count() + 6 > n {
                        break;
                    }
                    kept = next;
                }
                V::Str(if kept.is_empty() {
                    "[...]".into()
                } else {
                    kept + " [...]"
                })
            }
            ("substr", [V::Str(s), V::Int(a), V::Int(b)]) => {
                let chars: Vec<char> = s.chars().collect();
                let a = usize::try_from(*a).unwrap_or(0).min(chars.len());
                let b = usize::try_from(*b).unwrap_or(0).min(chars.len());
                V::Str(if a < b {
                    chars[a..b].iter().collect()
                } else {
                    String::new()
                })
            }
            ("joinstr", [V::Set(s)]) => V::Str(s.join(",")),
            ("findfirst", [V::Str(p), V::Set(s)]) => {
                let p = p.clone();
                match self.regex(&p) {
                    Some(r) => s
                        .iter()
                        .find(|x| r.is_match(x))
                        .map_or(V::Null, |x| V::Str(x.clone())),
                    None => V::Null,
                }
            }
            ("grep", [V::Str(p), V::Str(s)]) => {
                let (p, s) = (p.clone(), s.clone());
                match self.regex(&p) {
                    Some(r) => r
                        .find(&s)
                        .map_or(V::Null, |m| V::Str(m.as_str().to_owned())),
                    None => V::Null,
                }
            }
            ("grepn", [V::Str(p), V::Str(s), V::Int(n)]) => {
                let (p, s) = (p.clone(), s.clone());
                match self.regex(&p) {
                    Some(r) => r
                        .captures(&s)
                        .and_then(|c| c.get(usize::try_from(*n).ok()?))
                        .map_or(V::Null, |m| V::Str(m.as_str().to_owned())),
                    None => V::Null,
                }
            }
            ("subst", [V::Str(p), V::Str(r), V::Str(s)]) => {
                let (p, r, s) = (p.clone(), r.clone(), s.clone());
                match self.regex(&p) {
                    Some(re) => V::Str(re.replace_all(&s, r.as_str()).into_owned()),
                    None => V::Null,
                }
            }
            ("splitcomp", [V::Str(s), V::Str(sep), V::Int(n)]) => usize::try_from(*n)
                .ok()
                .and_then(|n| s.split(sep.as_str()).nth(n))
                .map_or(V::Null, |x| V::Str(x.to_owned())),
            ("int", [v]) => match v {
                V::Int(i) => V::Int(*i),
                V::Bool(b) => V::Int(i64::from(*b)),
                V::Decimal(d) => trunc(*d).map_or(V::Null, V::Int),
                V::Str(s) => s.trim().parse().map_or(V::Null, V::Int),
                _ => V::Null,
            },
            ("decimal", [v]) => match v {
                V::Int(i) => V::Decimal(int_dec(*i)),
                V::Bool(b) => V::Decimal(int_dec(i64::from(*b))),
                V::Decimal(d) => V::Decimal(*d),
                V::Str(s) => Decimal::from_python_str(s.trim()).map_or(V::Null, V::Decimal),
                _ => V::Null,
            },
            ("round", [V::Int(i)]) => V::Int(*i),
            ("round", [V::Int(i), V::Int(_)]) => V::Int(*i),
            ("round", [V::Decimal(d)]) => round(*d, 0),
            ("round", [V::Decimal(d), V::Int(n)]) => round(*d, i32::try_from(*n).unwrap_or(0)),
            ("safediv", [V::Decimal(a), b]) => match dec(b) {
                Some(b) if !b.is_zero() => a.checked_div(b).map_or(V::Null, V::Decimal),
                _ => V::Decimal(Decimal::ZERO),
            },
            ("empty", [V::Inventory(i)]) => V::Bool(i.is_empty()),
            ("only", [V::Str(c), V::Inventory(inv)]) => {
                let mut n = Decimal::ZERO;
                for p in inv.iter().filter(|p| p.currency == *c) {
                    n = n + p.number;
                }
                V::Amount(n, c.clone())
            }
            ("filter_currency", [V::Position(p), V::Str(c)]) => {
                if p.currency == *c {
                    V::Position(p.clone())
                } else {
                    V::Null
                }
            }
            ("filter_currency", [V::Inventory(inv), V::Str(c)]) => {
                let mut out = Inventory::default();
                for p in inv.iter().filter(|p| p.currency == *c) {
                    out.add(p.number, &p.currency, p.cost.as_ref());
                }
                V::Inventory(out)
            }
            ("possign", [v, V::Str(account)]) => {
                // credit-normal accounts (liabilities, equity, income) have their sign flipped
                let root = account.split(':').next().unwrap_or("");
                let flip = self.env.roots[1..4].iter().any(|r| r == root);
                if !flip {
                    return v.clone();
                }
                match v {
                    V::Decimal(d) => V::Decimal(-*d),
                    V::Amount(n, c) => V::Amount(-*n, c.clone()),
                    V::Position(p) => V::Position(Position {
                        number: -p.number,
                        ..p.clone()
                    }),
                    V::Inventory(inv) => {
                        let mut out = Inventory::default();
                        for p in inv.iter() {
                            out.add(-p.number, &p.currency, p.cost.as_ref());
                        }
                        V::Inventory(out)
                    }
                    other => other.clone(),
                }
            }
            ("date_part", [V::Str(part), V::Date(d)]) => match part.as_str() {
                "year" => V::Int(i64::from(d.year)),
                "month" => V::Int(i64::from(d.month)),
                "day" => V::Int(i64::from(d.day)),
                "quarter" => V::Int(i64::from((d.month - 1) / 3 + 1)),
                "weekday" | "dow" => V::Int(ordinal(*d).rem_euclid(7)),
                "doy" => V::Int(
                    ordinal(*d)
                        - ordinal(Date {
                            month: 1,
                            day: 1,
                            ..*d
                        })
                        + 1,
                ),
                _ => V::Null,
            },
            ("date_trunc", [V::Str(part), V::Date(d)]) => {
                let (y, m) = (i64::from(d.year), i64::from(d.month));
                opt(
                    match part.as_str() {
                        "year" => Date::new(y, 1, 1),
                        "quarter" => Date::new(y, (m - 1) / 3 * 3 + 1, 1),
                        "month" => Date::new(y, m, 1),
                        "week" => add_days(*d, -ordinal(*d).rem_euclid(7)),
                        "day" => Some(*d),
                        _ => None,
                    },
                    V::Date,
                )
            }
            ("date_bin", [stride, V::Date(d), V::Date(origin)]) => {
                let stride = match stride {
                    V::Interval(i) => Some(*i),
                    V::Str(s) => parse_interval(s),
                    _ => None,
                };
                opt(stride.and_then(|s| date_bin(s, *d, *origin)), V::Date)
            }
            _ => V::Null,
        }
    }

    fn run(&mut self, ledger: &Parsed, plan: &Plan) -> Table {
        // the source's rows
        let sub;
        // the entries read: the ledger's, summarized when FROM asks for a period
        let owned: Vec<Arc<Directive>>;
        let mut rows: Vec<Row> = match &plan.source {
            Source::Subquery(p) => {
                sub = self.run(ledger, p);
                sub.rows.iter().map(|r| Row::Values(r.clone())).collect()
            }
            Source::Table(t) => {
                let entry_columns: Vec<(String, Type)> = crate::catalog::table("entries")
                    .unwrap_or(&[])
                    .iter()
                    .map(|(c, t)| ((*c).to_owned(), *t))
                    .collect();
                // summarized first, from every entry; then FROM's expression keeps some
                let c = &plan.entries;
                let mut entries: Vec<Arc<Directive>> = ledger.directives.clone();
                if c.open.is_some() || c.close.is_some() || c.clear {
                    entries = crate::summarize::apply(entries, c, &ledger.options);
                }
                if let Some(f) = &c.filter {
                    let mut kept = Vec::with_capacity(entries.len());
                    for d in entries {
                        let row = Row::Entry(&d);
                        let ctx = Ctx {
                            row: &row,
                            columns: &entry_columns,
                            aggregates: &[],
                        };
                        if truthy(&self.eval(f, &ctx)) {
                            kept.push(d);
                        }
                    }
                    entries = kept;
                }
                owned = entries;
                let refs: Vec<&Arc<Directive>> = owned.iter().collect();
                table_rows(ledger, t, &refs)
            }
        };

        if let Some(f) = &plan.filter {
            let mut kept = Vec::with_capacity(rows.len());
            for r in rows {
                let ctx = Ctx {
                    row: &r,
                    columns: &plan.columns,
                    aggregates: &[],
                };
                if truthy(&self.eval(f, &ctx)) {
                    kept.push(r);
                }
            }
            rows = kept;
        }
        // the running balance: of the rows the filter kept, in their order
        let balance = matches!(plan.source, Source::Table("postings"))
            && plan
                .columns
                .iter()
                .position(|(c, _)| c == "balance")
                .is_some_and(|i| plan.targets.iter().any(|(_, t)| reads_column(&t.node, i)));
        if balance {
            let mut running = Inventory::default();
            for r in &mut rows {
                if let Row::Posting {
                    posting, balance, ..
                } = r
                {
                    if let Some(pos) = position(posting) {
                        running.add(pos.number, &pos.currency, pos.cost.as_ref());
                    }
                    *balance = Some(running.clone());
                }
            }
        }

        let mut out: Vec<Vec<Value>> = Vec::new();
        match &plan.group_by {
            None => {
                for r in &rows {
                    let ctx = Ctx {
                        row: r,
                        columns: &plan.columns,
                        aggregates: &[],
                    };
                    out.push(
                        plan.targets
                            .iter()
                            .map(|(_, t)| self.eval(t, &ctx))
                            .collect(),
                    );
                }
            }
            Some(by) => {
                // groups in the order first seen, each with its first row and its aggregates' inputs
                let mut index: HashMap<Vec<String>, usize> = HashMap::new();
                let mut groups: Vec<(usize, Vec<Vec<Value>>)> = Vec::new();
                for (n, r) in rows.iter().enumerate() {
                    let ctx = Ctx {
                        row: r,
                        columns: &plan.columns,
                        aggregates: &[],
                    };
                    let k: Vec<String> = by
                        .iter()
                        .map(|&i| key(&self.eval(&plan.targets[i].1, &ctx)))
                        .collect();
                    let g = *index.entry(k).or_insert_with(|| {
                        groups.push((n, vec![Vec::new(); plan.aggregates.len()]));
                        groups.len() - 1
                    });
                    for (j, a) in plan.aggregates.iter().enumerate() {
                        let v = a
                            .arg
                            .as_ref()
                            .map_or(Value::Bool(true), |x| self.eval(x, &ctx));
                        groups[g].1[j].push(v);
                    }
                }
                if groups.is_empty() && by.is_empty() {
                    groups.push((usize::MAX, vec![Vec::new(); plan.aggregates.len()]));
                }
                let empty = Row::Values(vec![Value::Null; plan.columns.len()]);
                for (first, inputs) in groups {
                    let values: Vec<Value> = plan
                        .aggregates
                        .iter()
                        .zip(inputs)
                        .map(|(a, vals)| aggregate(FUNCTIONS[a.func].name, a.arg.is_some(), vals))
                        .collect();
                    let row = if first == usize::MAX {
                        &empty
                    } else {
                        &rows[first]
                    };
                    let ctx = Ctx {
                        row,
                        columns: &plan.columns,
                        aggregates: &values,
                    };
                    if let Some(h) = &plan.having
                        && !truthy(&self.eval(h, &ctx))
                    {
                        continue;
                    }
                    out.push(
                        plan.targets
                            .iter()
                            .map(|(_, t)| self.eval(t, &ctx))
                            .collect(),
                    );
                }
            }
        }

        if plan.distinct {
            let mut seen = std::collections::HashSet::new();
            out.retain(|r| seen.insert(r[..plan.visible].iter().map(key).collect::<Vec<_>>()));
        }
        if !plan.order_by.is_empty() {
            out.sort_by(|a, b| {
                for &(i, desc) in &plan.order_by {
                    let o = sort_order(&a[i], &b[i]);
                    let o = if desc { o.reverse() } else { o };
                    if o.is_ne() {
                        return o;
                    }
                }
                Ordering::Equal
            });
        }
        if let Some(n) = plan.limit {
            out.truncate(usize::try_from(n).unwrap_or(usize::MAX));
        }
        for r in &mut out {
            r.truncate(plan.visible);
        }
        let columns = plan.result();
        match plan.pivot_by {
            Some((a, b)) => pivot(columns, out, a, b),
            None => Table { columns, rows: out },
        }
    }
}

/// beanquery's sort: nulls first, then the values.
fn sort_order(a: &Value, b: &Value) -> Ordering {
    a.order(b)
}

fn date_bin(stride: Interval, d: Date, origin: Date) -> Option<Date> {
    if stride.years == 0 && stride.months == 0 {
        if stride.days <= 0 {
            return None;
        }
        let diff = ordinal(d) - ordinal(origin);
        return add_days(origin, diff.div_euclid(stride.days) * stride.days);
    }
    let months = stride.years * 12 + stride.months;
    if months <= 0 || stride.days != 0 {
        return None;
    }
    let diff = (i64::from(d.year) - i64::from(origin.year)) * 12 + i64::from(d.month)
        - i64::from(origin.month);
    let mut n = diff.div_euclid(months);
    let step = |n: i64| {
        add_interval(
            origin,
            Interval {
                months: n * months,
                ..Default::default()
            },
            1,
        )
    };
    while step(n)? > d {
        n -= 1;
    }
    step(n)
}

fn pivot(columns: Vec<(String, Type)>, rows: Vec<Vec<Value>>, a: usize, b: usize) -> Table {
    let others: Vec<usize> = (0..columns.len()).filter(|i| *i != a && *i != b).collect();
    let mut keys: Vec<Value> = Vec::new();
    for r in &rows {
        if !keys.iter().any(|k| key(k) == key(&r[b])) {
            keys.push(r[b].clone());
        }
    }
    keys.sort_by(sort_order);
    let mut out_cols = vec![(format!("{}/{}", columns[a].0, columns[b].0), columns[a].1)];
    for k in &keys {
        for &o in &others {
            let name = if others.len() == 1 {
                text(k)
            } else {
                format!("{}/{}", text(k), columns[o].0)
            };
            out_cols.push((name, columns[o].1));
        }
    }
    let mut out: Vec<Vec<Value>> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    for r in rows {
        let i = *at.entry(key(&r[a])).or_insert_with(|| {
            let mut row = vec![r[a].clone()];
            row.resize(out_cols.len(), Value::Null);
            out.push(row);
            out.len() - 1
        });
        let col = keys.iter().position(|k| key(k) == key(&r[b])).unwrap_or(0);
        for (n, &o) in others.iter().enumerate() {
            out[i][1 + col * others.len() + n] = r[o].clone();
        }
    }
    out.sort_by(|x, y| sort_order(&x[0], &y[0]));
    Table {
        columns: out_cols,
        rows: out,
    }
}

fn cost_of(p: &Position) -> (Decimal, String) {
    match &p.cost {
        Some(c) => (p.number * c.number, c.currency.clone()),
        None => (p.number, p.currency.clone()),
    }
}

fn parse_date(s: &str) -> Option<Date> {
    let mut it = s.trim().splitn(3, '-').map(|p| p.parse::<i64>());
    let (y, m, d) = (it.next()?.ok()?, it.next()?.ok()?, it.next()?.ok()?);
    Date::new(y, m, d)
}

fn today() -> Value {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    // local midnight isn't known without a time zone library: UTC's date
    opt(
        add_days(
            Date {
                year: 1970,
                month: 1,
                day: 1,
            },
            secs.div_euclid(86_400),
        ),
        Value::Date,
    )
}

/// A metadata value read as `ty`, or null when it isn't one.
fn cast(v: Value, ty: Type) -> Value {
    match (v, ty) {
        (Value::Null, _) => Value::Null,
        (Value::Int(i), Type::Decimal) => Value::Decimal(int_dec(i)),
        (v, t) if v.ty() == t => v,
        (v, Type::Any | Type::Object) => v,
        _ => Value::Null,
    }
}

fn attribute(v: Value, i: usize) -> Value {
    use Value as V;
    match v {
        V::Null => V::Null,
        V::Date(d) => match i {
            0 => V::Int(i64::from(d.year)),
            1 => V::Int(i64::from(d.month)),
            _ => V::Int(i64::from(d.day)),
        },
        V::Amount(n, c) => {
            if i == 0 {
                V::Decimal(n)
            } else {
                V::Str(c)
            }
        }
        V::Position(p) => {
            if i == 0 {
                V::Amount(p.number, p.currency)
            } else {
                opt(p.cost, V::Cost)
            }
        }
        V::Cost(c) => match i {
            0 => V::Decimal(c.number),
            1 => V::Str(c.currency),
            2 => opt(c.date, V::Date),
            _ => opt(c.label, V::Str),
        },
        V::Entry(d) => {
            let name = match (&d.kind, i) {
                (_, 0) => return meta_dict(&d.meta),
                (_, 1) => return V::Date(d.date),
                (Kind::Open { account, .. } | Kind::Close { account }, 2) => {
                    return V::Str(account.clone());
                }
                (Kind::Open { currencies, .. }, 3) => {
                    return opt(currencies.clone(), V::List);
                }
                (Kind::Open { booking, .. }, 4) => {
                    return opt(booking.as_ref(), |b| {
                        V::Booking(format!("{b:?}").to_uppercase())
                    });
                }
                (Kind::Transaction { .. }, 2) => "flag",
                (Kind::Transaction { .. }, 3) => "payee",
                (Kind::Transaction { .. }, 4) => "narration",
                (Kind::Transaction { .. }, 5) => "tags",
                (Kind::Transaction { .. }, 6) => "links",
                (Kind::Transaction { .. }, 7) => "accounts",
                _ => return V::Null,
            };
            entry_column(&d, name)
        }
        _ => V::Null,
    }
}

fn arith(op: Op, a: &Value, b: &Value) -> Value {
    use Value as V;
    match (a, b) {
        (V::Int(x), V::Int(y)) => match op {
            Op::Add => x.checked_add(*y).map_or(V::Null, V::Int),
            Op::Sub => x.checked_sub(*y).map_or(V::Null, V::Int),
            Op::Mul => x.checked_mul(*y).map_or(V::Null, V::Int),
            Op::Mod => {
                if *y == 0 {
                    V::Null
                } else {
                    V::Int(
                        x.rem_euclid(*y)
                            * if *y < 0 && x.rem_euclid(*y) != 0 {
                                -1
                            } else {
                                1
                            },
                    )
                }
            }
            _ => match (int_dec(*x)).checked_div(int_dec(*y)) {
                Ok(d) => V::Decimal(d),
                Err(_) => V::Null,
            },
        },
        (V::Str(x), V::Str(y)) if op == Op::Add => V::Str(format!("{x}{y}")),
        (V::Date(d), V::Int(n)) | (V::Int(n), V::Date(d)) if op == Op::Add => {
            opt(add_days(*d, *n), V::Date)
        }
        (V::Date(d), V::Int(n)) if op == Op::Sub => opt(add_days(*d, -*n), V::Date),
        (V::Date(x), V::Date(y)) if op == Op::Sub => V::Int(ordinal(*x) - ordinal(*y)),
        (V::Date(d), V::Interval(i)) | (V::Interval(i), V::Date(d)) => opt(
            add_interval(*d, *i, if op == Op::Sub { -1 } else { 1 }),
            V::Date,
        ),
        (V::Interval(x), V::Interval(y)) => {
            let s = if op == Op::Sub { -1 } else { 1 };
            V::Interval(Interval {
                years: x.years + s * y.years,
                months: x.months + s * y.months,
                days: x.days + s * y.days,
            })
        }
        _ => {
            let (Some(x), Some(y)) = (dec(a), dec(b)) else {
                return V::Null;
            };
            match op {
                Op::Add => V::Decimal(x + y),
                Op::Sub => V::Decimal(x - y),
                Op::Mul => V::Decimal(x * y),
                Op::Div => x.checked_div(y).map_or(V::Null, V::Decimal),
                _ => rem(x, y).map_or(V::Null, V::Decimal),
            }
        }
    }
}

/// Python's `int(Decimal)`: toward zero.
fn trunc(d: Decimal) -> Option<i64> {
    let s = d.to_fixed();
    s.split('.')
        .next()?
        .parse::<i64>()
        .ok()
        .map(|i| if i == 0 { 0 } else { i })
}

/// `round(d, n)`: half even, to `n` places.
fn round(d: Decimal, n: i32) -> Value {
    d.quantize(Decimal::new(false, 1, -n))
        .map_or(Value::Null, Value::Decimal)
}

/// Python's `Decimal % Decimal`: the sign of the dividend.
fn rem(x: Decimal, y: Decimal) -> Option<Decimal> {
    if y.is_zero() {
        return None;
    }
    let q = x.checked_div(y).ok()?;
    let q = Decimal::from_literal(q.to_fixed().split('.').next()?)?;
    Some(x - y * q)
}

fn add_to(inv: &mut Inventory, v: &Value) {
    match v {
        Value::Amount(n, c) => {
            inv.add(*n, c, None);
        }
        Value::Position(p) => {
            inv.add(p.number, &p.currency, p.cost.as_ref());
        }
        Value::Inventory(i) => {
            for p in i.iter() {
                inv.add(p.number, &p.currency, p.cost.as_ref());
            }
        }
        _ => {}
    }
}

fn aggregate(name: &str, has_arg: bool, vals: Vec<Value>) -> Value {
    let present = || vals.iter().filter(|v| !matches!(v, Value::Null));
    match name {
        "count" => Value::Int(if has_arg {
            present().count()
        } else {
            vals.len()
        } as i64),
        "first" => vals.first().cloned().unwrap_or(Value::Null),
        "last" => vals.last().cloned().unwrap_or(Value::Null),
        "min" => present()
            .min_by(|a, b| a.order(b))
            .cloned()
            .unwrap_or(Value::Null),
        "max" => present()
            .max_by(|a, b| a.order(b))
            .cloned()
            .unwrap_or(Value::Null),
        _ => {
            let mut it = present().peekable();
            match it.peek() {
                None => Value::Null,
                Some(Value::Int(_)) => Value::Int(
                    it.filter_map(|v| {
                        if let Value::Int(i) = v {
                            Some(*i)
                        } else {
                            None
                        }
                    })
                    .sum(),
                ),
                Some(Value::Decimal(_)) => {
                    Value::Decimal(it.filter_map(dec).fold(Decimal::ZERO, |a, b| a + b))
                }
                Some(_) => {
                    let mut inv = Inventory::default();
                    for v in it {
                        add_to(&mut inv, v);
                    }
                    Value::Inventory(inv)
                }
            }
        }
    }
}

/// Python's `str()` of a value.
pub(crate) fn text(v: &Value) -> String {
    v.to_string()
}

/// Python's `repr()` of a value.
fn repr(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Str(s) => format!("'{s}'"),
        Value::Decimal(d) => format!("Decimal('{d}')"),
        Value::Date(d) => format!("datetime.date({}, {}, {})", d.year, d.month, d.day),
        other => other.to_string(),
    }
}
