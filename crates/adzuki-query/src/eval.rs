//! Type checking and running queries.

use std::collections::HashMap;

use adzuki_core::Decimal;
use adzuki_core::inventory::{Inventory, Position};
use adzuki_engine::Parsed;
use regex::Regex;

use crate::sources::{Row, position};
use crate::value::{Type, Value, int_dec};
use crate::{Agg, BinOp, Column, Expr, Query, QueryError, Source, Table, UnOp};

pub(crate) const FUNCTIONS: &[(&str, &[Type], Type)] = &[
    ("units", &[Type::Position], Type::Amount),
    ("units", &[Type::Inventory], Type::Inventory),
    ("cost", &[Type::Position], Type::Amount),
    ("cost", &[Type::Inventory], Type::Inventory),
    ("number", &[Type::Amount], Type::Decimal),
    ("currency", &[Type::Amount], Type::Str),
    ("year", &[Type::Date], Type::Int),
    ("month", &[Type::Date], Type::Int),
    ("day", &[Type::Date], Type::Int),
    ("parent", &[Type::Str], Type::Str),
    ("leaf", &[Type::Str], Type::Str),
    ("root", &[Type::Str, Type::Int], Type::Str),
    ("abs", &[Type::Decimal], Type::Decimal),
    ("length", &[Type::Str], Type::Int),
    ("length", &[Type::Set], Type::Int),
];

/// The expression as BQL writes it: the default column name.
pub(crate) fn text(e: &Expr) -> String {
    match e {
        Expr::Column(c) => c.clone(),
        Expr::Literal(Value::Str(s)) => format!("'{s}'"),
        Expr::Literal(v) => v.to_string(),
        Expr::Call(f, args) => format!(
            "{f}({})",
            args.iter().map(text).collect::<Vec<_>>().join(", ")
        ),
        Expr::Unary(UnOp::Not, a) => format!("NOT {}", text(a)),
        Expr::Unary(UnOp::Neg, a) => format!("-{}", text(a)),
        Expr::Binary(op, a, b) => {
            let o = match op {
                BinOp::Eq => "=",
                BinOp::Ne => "!=",
                BinOp::Lt => "<",
                BinOp::Le => "<=",
                BinOp::Gt => ">",
                BinOp::Ge => ">=",
                BinOp::Match => "~",
                BinOp::In => "IN",
                BinOp::And => "AND",
                BinOp::Or => "OR",
                BinOp::Add => "+",
                BinOp::Sub => "-",
                BinOp::Mul => "*",
                BinOp::Div => "/",
            };
            format!("{} {o} {}", text(a), text(b))
        }
        Expr::Agg(a, arg) => {
            let n = match a {
                Agg::Count => "count",
                Agg::Sum => "sum",
                Agg::First => "first",
                Agg::Last => "last",
                Agg::Min => "min",
                Agg::Max => "max",
            };
            format!(
                "{n}({})",
                arg.as_ref().map_or_else(|| "*".to_owned(), |e| text(e))
            )
        }
    }
}

fn has_agg(e: &Expr) -> bool {
    match e {
        Expr::Agg(..) => true,
        Expr::Call(_, a) => a.iter().any(has_agg),
        Expr::Unary(_, a) => has_agg(a),
        Expr::Binary(_, a, b) => has_agg(a) || has_agg(b),
        _ => false,
    }
}

fn uses(e: &Expr, col: &str) -> bool {
    match e {
        Expr::Column(c) => c == col,
        Expr::Call(_, a) => a.iter().any(|x| uses(x, col)),
        Expr::Unary(_, a) => uses(a, col),
        Expr::Binary(_, a, b) => uses(a, col) || uses(b, col),
        Expr::Agg(_, a) => a.as_ref().is_some_and(|x| uses(x, col)),
        Expr::Literal(_) => false,
    }
}

/// Whether every column `e` reads outside an aggregate is one of `grouped`'s expressions.
fn grouped_ok(e: &Expr, grouped: &[&Expr]) -> Result<(), QueryError> {
    if grouped.contains(&e) {
        return Ok(());
    }
    match e {
        Expr::Agg(..) | Expr::Literal(_) => Ok(()),
        Expr::Column(c) => Err(QueryError::NotGrouped(c.clone())),
        Expr::Call(_, a) => a.iter().try_for_each(|x| grouped_ok(x, grouped)),
        Expr::Unary(_, a) => grouped_ok(a, grouped),
        Expr::Binary(_, a, b) => grouped_ok(a, grouped).and(grouped_ok(b, grouped)),
    }
}

fn numeric(t: Type) -> bool {
    matches!(t, Type::Int | Type::Decimal | Type::Null)
}

fn type_of(e: &Expr, source: Source, in_agg: bool) -> Result<Type, QueryError> {
    let bad = |what: String| Err(QueryError::Types(what));
    match e {
        Expr::Column(c) => source
            .columns()
            .iter()
            .find(|x| x.0 == c)
            .map(|x| x.1)
            .ok_or_else(|| QueryError::UnknownColumn(c.clone())),
        Expr::Literal(v) => Ok(v.ty()),
        Expr::Call(f, args) => {
            let tys = args
                .iter()
                .map(|a| type_of(a, source, in_agg))
                .collect::<Result<Vec<_>, _>>()?;
            let mut known = false;
            for (name, params, ret) in FUNCTIONS {
                if name == f {
                    known = true;
                    if params.len() == tys.len()
                        && params
                            .iter()
                            .zip(&tys)
                            .all(|(p, t)| p == t || *t == Type::Null)
                    {
                        return Ok(*ret);
                    }
                }
            }
            if known {
                bad(format!("{f} does not take {tys:?}"))
            } else {
                Err(QueryError::UnknownFunction(f.clone()))
            }
        }
        Expr::Unary(UnOp::Not, a) => type_of(a, source, in_agg).map(|_| Type::Bool),
        Expr::Unary(UnOp::Neg, a) => {
            let t = type_of(a, source, in_agg)?;
            if numeric(t) {
                Ok(t)
            } else {
                bad(format!("cannot negate {t:?}"))
            }
        }
        Expr::Binary(op, a, b) => {
            let (ta, tb) = (type_of(a, source, in_agg)?, type_of(b, source, in_agg)?);
            match op {
                BinOp::Eq
                | BinOp::Ne
                | BinOp::Lt
                | BinOp::Le
                | BinOp::Gt
                | BinOp::Ge
                | BinOp::And
                | BinOp::Or => Ok(Type::Bool),
                BinOp::Match if matches!(ta, Type::Str | Type::Null) && tb == Type::Str => {
                    Ok(Type::Bool)
                }
                BinOp::In if tb == Type::Set => Ok(Type::Bool),
                BinOp::Add | BinOp::Sub | BinOp::Mul if numeric(ta) && numeric(tb) => {
                    Ok(if ta == Type::Int && tb == Type::Int {
                        Type::Int
                    } else {
                        Type::Decimal
                    })
                }
                BinOp::Div if numeric(ta) && numeric(tb) => Ok(Type::Decimal),
                _ => bad(format!("{} cannot apply to {ta:?} and {tb:?}", text(e))),
            }
        }
        Expr::Agg(agg, arg) => {
            if in_agg {
                return bad(format!("{} nests an aggregate", text(e)));
            }
            let t = match arg {
                Some(a) => type_of(a, source, true)?,
                None => return Ok(Type::Int),
            };
            match agg {
                Agg::Count => Ok(Type::Int),
                Agg::Sum => match t {
                    Type::Int | Type::Decimal | Type::Null => Ok(t),
                    Type::Amount | Type::Position | Type::Inventory => Ok(Type::Inventory),
                    _ => bad(format!("cannot sum {t:?}")),
                },
                Agg::First | Agg::Last | Agg::Min | Agg::Max => Ok(t),
            }
        }
    }
}

fn grouping(q: &Query) -> bool {
    !q.group_by.is_empty()
        || q.select.iter().any(|t| has_agg(&t.expr))
        || q.order_by.iter().any(|o| has_agg(&o.0))
}

pub(crate) fn check(q: &Query) -> Result<Vec<Column>, QueryError> {
    if let Some(f) = &q.filter {
        if has_agg(f) {
            return Err(QueryError::Types("an aggregate in WHERE".into()));
        }
        type_of(f, q.source, false)?;
    }
    if let Some(&i) = q.group_by.iter().find(|&&i| i >= q.select.len()) {
        return Err(QueryError::Types(format!(
            "GROUP BY {} is past the selected columns",
            i + 1
        )));
    }
    if grouping(q) {
        let grouped: Vec<&Expr> = q.group_by.iter().map(|&i| &q.select[i].expr).collect();
        // as beanquery: sets, positions and inventories can't be grouped by
        for e in &grouped {
            if matches!(
                type_of(e, q.source, false)?,
                Type::Set | Type::Position | Type::Inventory
            ) {
                return Err(QueryError::Types(format!(
                    "GROUP BY {} of a type that can't be grouped",
                    text(e)
                )));
            }
        }
        for e in q
            .select
            .iter()
            .map(|t| &t.expr)
            .chain(q.order_by.iter().map(|o| &o.0))
        {
            grouped_ok(e, &grouped)?;
        }
    }
    for (e, _) in &q.order_by {
        type_of(e, q.source, false)?;
    }
    q.select
        .iter()
        .map(|t| {
            Ok(Column {
                name: t.name.clone().unwrap_or_else(|| text(&t.expr)),
                ty: type_of(&t.expr, q.source, false)?,
            })
        })
        .collect()
}

struct Data<'a> {
    row: Row<'a>,
    balance: Option<Value>,
}

enum Ctx<'a, 'b> {
    Row(&'b Data<'a>),
    Group(&'b [&'b Data<'a>]),
}

struct Eval {
    regexes: HashMap<String, Regex>,
}

fn dec(v: &Value) -> Option<Decimal> {
    match v {
        Value::Int(i) => Some(int_dec(*i)),
        Value::Decimal(d) => Some(*d),
        _ => None,
    }
}

fn cost_of(p: &Position) -> (Decimal, String) {
    match &p.cost {
        Some(c) => (p.number * c.number, c.currency.clone()),
        None => (p.number, p.currency.clone()),
    }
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

fn key(v: &Value) -> String {
    match v {
        Value::Decimal(d) => format!("d{}", d.normalize()),
        Value::Int(i) => format!("d{i}"),
        Value::Amount(n, c) => format!("a{} {c}", n.normalize()),
        other => format!("{:?}{other}", other.ty()),
    }
}

impl Eval {
    fn regex(&mut self, pattern: &str) -> Result<&Regex, QueryError> {
        if !self.regexes.contains_key(pattern) {
            let r = Regex::new(pattern).map_err(|e| QueryError::Regex(e.to_string()))?;
            self.regexes.insert(pattern.to_owned(), r);
        }
        Ok(&self.regexes[pattern])
    }

    fn eval(&mut self, e: &Expr, ctx: &Ctx) -> Result<Value, QueryError> {
        Ok(match e {
            Expr::Column(c) => {
                let d = match ctx {
                    Ctx::Row(d) => *d,
                    Ctx::Group(rows) => match rows.first() {
                        Some(d) => *d,
                        None => return Ok(Value::Null),
                    },
                };
                if c == "balance" {
                    d.balance.clone().unwrap_or(Value::Null)
                } else {
                    d.row
                        .get(c)
                        .ok_or_else(|| QueryError::UnknownColumn(c.clone()))?
                }
            }
            Expr::Literal(v) => v.clone(),
            Expr::Call(f, args) => {
                let a = args
                    .iter()
                    .map(|x| self.eval(x, ctx))
                    .collect::<Result<Vec<_>, _>>()?;
                call(f, &a)
            }
            Expr::Unary(UnOp::Not, a) => Value::Bool(!self.eval(a, ctx)?.truthy()),
            Expr::Unary(UnOp::Neg, a) => match self.eval(a, ctx)? {
                Value::Int(i) => Value::Int(-i),
                Value::Decimal(d) => Value::Decimal(-d),
                _ => Value::Null,
            },
            Expr::Binary(op, a, b) => {
                if matches!(op, BinOp::And | BinOp::Or) {
                    let l = self.eval(a, ctx)?.truthy();
                    let short = (*op == BinOp::And && !l) || (*op == BinOp::Or && l);
                    return Ok(Value::Bool(if short {
                        l
                    } else {
                        self.eval(b, ctx)?.truthy()
                    }));
                }
                let (l, r) = (self.eval(a, ctx)?, self.eval(b, ctx)?);
                self.binary(*op, &l, &r)?
            }
            Expr::Agg(agg, arg) => {
                let Ctx::Group(rows) = ctx else {
                    return Err(QueryError::Types("an aggregate outside a group".into()));
                };
                let mut vals = Vec::with_capacity(rows.len());
                if let Some(arg) = arg {
                    for d in rows.iter() {
                        vals.push(self.eval(arg, &Ctx::Row(d))?);
                    }
                }
                aggregate(*agg, arg.is_some(), rows.len(), vals)
            }
        })
    }

    fn binary(&mut self, op: BinOp, l: &Value, r: &Value) -> Result<Value, QueryError> {
        use std::cmp::Ordering as O;
        Ok(match op {
            BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                if matches!(l, Value::Null) || matches!(r, Value::Null) {
                    return Ok(Value::Bool(match op {
                        BinOp::Eq => matches!((l, r), (Value::Null, Value::Null)),
                        BinOp::Ne => !matches!((l, r), (Value::Null, Value::Null)),
                        _ => false,
                    }));
                }
                let o = l.order(r);
                Value::Bool(match op {
                    BinOp::Eq => o == O::Equal,
                    BinOp::Ne => o != O::Equal,
                    BinOp::Lt => o == O::Less,
                    BinOp::Le => o != O::Greater,
                    BinOp::Gt => o == O::Greater,
                    _ => o != O::Less,
                })
            }
            BinOp::Match => match (l, r) {
                (Value::Str(s), Value::Str(p)) => Value::Bool(self.regex(p)?.is_match(s)),
                _ => Value::Bool(false),
            },
            BinOp::In => match (l, r) {
                (Value::Str(s), Value::Set(set)) => Value::Bool(set.binary_search(s).is_ok()),
                _ => Value::Bool(false),
            },
            BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div => {
                if let (Value::Int(a), Value::Int(b), false) = (l, r, op == BinOp::Div) {
                    return Ok(Value::Int(match op {
                        BinOp::Add => a + b,
                        BinOp::Sub => a - b,
                        _ => a * b,
                    }));
                }
                let (Some(a), Some(b)) = (dec(l), dec(r)) else {
                    return Ok(Value::Null);
                };
                match op {
                    BinOp::Add => Value::Decimal(a + b),
                    BinOp::Sub => Value::Decimal(a - b),
                    BinOp::Mul => Value::Decimal(a * b),
                    _ => a.checked_div(b).map_or(Value::Null, Value::Decimal),
                }
            }
            BinOp::And | BinOp::Or => unreachable!("evaluated with short-circuit"),
        })
    }
}

fn call(f: &str, a: &[Value]) -> Value {
    match (f, a) {
        ("units", [Value::Position(p)]) => Value::Amount(p.number, p.currency.clone()),
        ("units", [Value::Inventory(i)]) => {
            let mut out = Inventory::default();
            for p in i.iter() {
                out.add(p.number, &p.currency, None);
            }
            Value::Inventory(out)
        }
        ("cost", [Value::Position(p)]) => {
            let (n, c) = cost_of(p);
            Value::Amount(n, c)
        }
        ("cost", [Value::Inventory(i)]) => {
            let mut out = Inventory::default();
            for p in i.iter() {
                let (n, c) = cost_of(p);
                out.add(n, &c, None);
            }
            Value::Inventory(out)
        }
        ("number", [Value::Amount(n, _)]) => Value::Decimal(*n),
        ("currency", [Value::Amount(_, c)]) => Value::Str(c.clone()),
        ("year", [Value::Date(d)]) => Value::Int(i64::from(d.year)),
        ("month", [Value::Date(d)]) => Value::Int(i64::from(d.month)),
        ("day", [Value::Date(d)]) => Value::Int(i64::from(d.day)),
        ("parent", [Value::Str(s)]) => s
            .rsplit_once(':')
            .map_or(Value::Null, |(p, _)| Value::Str(p.to_owned())),
        ("leaf", [Value::Str(s)]) => Value::Str(s.rsplit(':').next().unwrap_or(s).to_owned()),
        ("root", [Value::Str(s), Value::Int(n)]) => Value::Str(
            s.split(':')
                .take(usize::try_from(*n).unwrap_or(0))
                .collect::<Vec<_>>()
                .join(":"),
        ),
        ("abs", [Value::Decimal(d)]) => Value::Decimal(d.abs()),
        ("length", [Value::Str(s)]) => Value::Int(s.chars().count() as i64),
        ("length", [Value::Set(s)]) => Value::Int(s.len() as i64),
        _ => Value::Null,
    }
}

fn aggregate(agg: Agg, has_arg: bool, rows: usize, vals: Vec<Value>) -> Value {
    let present = || vals.iter().filter(|v| !matches!(v, Value::Null));
    match agg {
        Agg::Count => Value::Int(if has_arg { present().count() } else { rows } as i64),
        Agg::First => vals.first().cloned().unwrap_or(Value::Null),
        Agg::Last => vals.last().cloned().unwrap_or(Value::Null),
        Agg::Min => present()
            .min_by(|a, b| a.order(b))
            .cloned()
            .unwrap_or(Value::Null),
        Agg::Max => present()
            .max_by(|a, b| a.order(b))
            .cloned()
            .unwrap_or(Value::Null),
        Agg::Sum => {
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

/// Runs `q` over a loaded ledger.
pub fn run(ledger: &Parsed, q: &Query) -> Result<Table, QueryError> {
    let columns = check(q)?;
    let mut ev = Eval {
        regexes: HashMap::new(),
    };
    let wants_balance = q.select.iter().any(|t| uses(&t.expr, "balance"))
        || q.order_by.iter().any(|o| uses(&o.0, "balance"));
    let mut data = Vec::new();
    let mut running = Inventory::default();
    for row in q.source.rows(ledger) {
        let mut d = Data { row, balance: None };
        if let Some(f) = &q.filter
            && !ev.eval(f, &Ctx::Row(&d))?.truthy()
        {
            continue;
        }
        if wants_balance {
            if let Some(p) = d.row.posting.and_then(position) {
                running.add(p.number, &p.currency, p.cost.as_ref());
            }
            d.balance = Some(Value::Inventory(running.clone()));
        }
        data.push(d);
    }

    // each output row with its sort keys
    let mut out: Vec<(Vec<Value>, Vec<Value>)> = Vec::new();
    if grouping(q) {
        let mut groups: Vec<Vec<&Data>> = Vec::new();
        let mut index: HashMap<Vec<String>, usize> = HashMap::new();
        for d in &data {
            let k = q
                .group_by
                .iter()
                .map(|&i| ev.eval(&q.select[i].expr, &Ctx::Row(d)).map(|v| key(&v)))
                .collect::<Result<Vec<_>, _>>()?;
            let n = groups.len();
            let g = *index.entry(k).or_insert(n);
            if g == n {
                groups.push(Vec::new());
            }
            groups[g].push(d);
        }
        if groups.is_empty() && q.group_by.is_empty() {
            groups.push(Vec::new());
        }
        for g in &groups {
            let ctx = Ctx::Group(g);
            let row = q
                .select
                .iter()
                .map(|t| ev.eval(&t.expr, &ctx))
                .collect::<Result<Vec<_>, _>>()?;
            let keys = q
                .order_by
                .iter()
                .map(|o| ev.eval(&o.0, &ctx))
                .collect::<Result<Vec<_>, _>>()?;
            out.push((row, keys));
        }
    } else {
        for d in &data {
            let ctx = Ctx::Row(d);
            let row = q
                .select
                .iter()
                .map(|t| ev.eval(&t.expr, &ctx))
                .collect::<Result<Vec<_>, _>>()?;
            let keys = q
                .order_by
                .iter()
                .map(|o| ev.eval(&o.0, &ctx))
                .collect::<Result<Vec<_>, _>>()?;
            out.push((row, keys));
        }
    }
    if !q.order_by.is_empty() {
        out.sort_by(|a, b| {
            for (i, (_, desc)) in q.order_by.iter().enumerate() {
                let o = a.1[i].order(&b.1[i]);
                let o = if *desc { o.reverse() } else { o };
                if o.is_ne() {
                    return o;
                }
            }
            std::cmp::Ordering::Equal
        });
    }
    let mut rows: Vec<Vec<Value>> = out.into_iter().map(|r| r.0).collect();
    if let Some(n) = q.limit {
        rows.truncate(n);
    }
    Ok(Table { columns, rows })
}
