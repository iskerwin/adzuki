//! Runs a compiled [`Plan`] over a loaded ledger: the table's rows, the filter, grouping and aggregates, ordering,
//! `DISTINCT`, `LIMIT` and `PIVOT BY`, with beanquery's semantics: an operator or function given a null gives null,
//! a filter keeps a row only when it is true.

use std::cell::OnceCell;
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
use crate::value::{Interval, Type, Value, int_dec, lineno, py_repr, set_repr};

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
        /// The running balance, set when the row's `balance` is first read (see `Eval::running`).
        balance: OnceCell<Inventory>,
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
        ledger,
        subqueries: HashMap::new(),
        regexes: HashMap::new(),
        env: Env::new(ledger),
        running: Inventory::default(),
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

struct Eval<'l> {
    ledger: &'l Parsed,
    /// Each subquery's value, by its plan, once read.
    subqueries: HashMap<*const Plan, Value>,
    regexes: HashMap<(String, bool), Option<Regex>>,
    env: Env,
    /// The postings whose `balance` has been read, summed: beanquery adds a posting the first time its balance is
    /// read, in the order rows are filtered and evaluated, so a WHERE that reads it counts the rows it rejects.
    running: Inventory,
}

/// An entry's metadata, from the `entry` column.
fn entry_meta(entry: &Value) -> Option<Value> {
    match entry {
        Value::Entry(d) => Some(meta_dict(&d.meta)),
        _ => None,
    }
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

/// Python's `repr()` of an entry, a namedtuple: every field, metadata in full.
pub(crate) fn entry_repr(d: &Directive) -> String {
    let date = py_repr(&Value::Date(d.date));
    let meta = py_repr(&meta_dict(&d.meta));
    let q = |s: &str| py_repr(&Value::Str(s.to_owned()));
    let amount = |a: &adzuki_core::data::Amount| match (some_num(&a.number), some_str(&a.currency))
    {
        (Some(n), Some(c)) => format!("{} {c}", n.to_fixed()),
        _ => "MISSING".to_owned(),
    };
    match &d.kind {
        Kind::Open {
            account,
            currencies,
            booking,
        } => format!(
            "Open(meta={meta}, date={date}, account={}, currencies={}, booking={})",
            q(account),
            currencies.as_ref().map_or_else(
                || "None".to_owned(),
                |c| py_repr(&Value::List(
                    c.iter().map(|c| Value::Str(c.clone())).collect()
                ))
            ),
            booking.map_or_else(
                || "None".to_owned(),
                |b| py_repr(&Value::Booking(format!("{b:?}").to_uppercase()))
            ),
        ),
        Kind::Close { account } => {
            format!("Close(meta={meta}, date={date}, account={})", q(account))
        }
        Kind::Transaction {
            flag,
            payee,
            narration,
            tags,
            links,
            postings,
        } => {
            let set = |s: &std::collections::BTreeSet<String>| {
                set_repr(&s.iter().cloned().collect::<Vec<_>>(), true)
            };
            let postings: Vec<String> = postings
                .iter()
                .map(|p| {
                    format!(
                        "Posting(account={}, units={}, cost={}, price={}, flag={}, meta={})",
                        q(&p.account),
                        p.units
                            .as_ref()
                            .map_or_else(|| "MISSING".to_owned(), amount),
                        match &p.cost {
                            Some(PostingCost::Cost(c)) => Value::Cost(c.clone()).to_string(),
                            _ => "None".to_owned(),
                        },
                        p.price.as_ref().map_or_else(|| "None".to_owned(), amount),
                        p.flag
                            .map_or_else(|| "None".to_owned(), |f| q(&f.to_string())),
                        p.meta
                            .as_ref()
                            .map_or_else(|| "None".to_owned(), |m| py_repr(&meta_dict(m))),
                    )
                })
                .collect();
            format!(
                "Transaction(meta={meta}, date={date}, flag={}, payee={}, narration={}, tags={}, links={}, postings=[{}])",
                q(&flag.to_string()),
                payee.as_deref().map_or_else(|| "None".to_owned(), q),
                q(narration),
                set(tags),
                set(links),
                postings.join(", ")
            )
        }
        _ => format!("{} {}:{}", d.type_name(), d.meta.file, lineno(&d.meta)),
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
        // payee and narration, the empty ones left out
        "description" => opt(txn, |t| {
            let parts: Vec<&str> = [t.1.as_deref().unwrap_or(""), t.2.as_str()]
                .into_iter()
                .filter(|x| !x.is_empty())
                .collect();
            Value::Str(parts.join(" | "))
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
                            _ => Value::Str(format!("{}:{}:", m.file, m.line)),
                        },
                    },
                    "posting_flag" => opt(p.flag, |f| Value::Str(f.to_string())),
                    "account" => Value::Str(p.account.clone()),
                    "other_accounts" => {
                        let all = match &entry.kind {
                            Kind::Transaction { postings, .. } => postings.as_slice(),
                            _ => &[],
                        };
                        // a sorted list, not a set: it compares as a list
                        let mut others: Vec<String> = all
                            .iter()
                            .filter(|q| !std::ptr::eq(*q, *p))
                            .map(|q| q.account.clone())
                            .collect();
                        others.sort();
                        others.dedup();
                        Value::List(others.into_iter().map(Value::Str).collect())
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
                    "balance" => opt(balance.get().cloned(), Value::Inventory),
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
        "" => vec![Row::Values(Vec::new())],
        "postings" => {
            let mut out = Vec::new();
            for d in entries {
                if let Kind::Transaction { postings, .. } = &d.kind {
                    for p in postings {
                        out.push(Row::Posting {
                            entry: d,
                            posting: p,
                            balance: OnceCell::new(),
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

fn dec(v: &Value) -> Option<Decimal> {
    match v {
        Value::Int(i) => Some(int_dec(*i)),
        Value::Decimal(d) => Some(*d),
        _ => None,
    }
}

/// Python's truth value.
/// Python's truth value: an amount is true when its number isn't zero (`Amount.__bool__`).
pub(crate) fn truthy(v: &Value) -> bool {
    match v {
        Value::Amount(n, _) => !n.is_zero(),
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Int(i) => *i != 0,
        Value::Decimal(d) => !d.is_zero(),
        Value::Str(s) => !s.is_empty(),
        Value::Set(s) => !s.is_empty(),
        Value::List(s) => !s.is_empty(),
        Value::Dict(d) => !d.is_empty(),
        Value::Inventory(i) => !i.is_empty(),
        _ => true,
    }
}

/// A key equal for equal values: grouping and DISTINCT.
/// What makes two values the same row for DISTINCT and GROUP BY, as beanquery's hashing has it: numbers by value,
/// sets and dicts whatever their order; anything else (amounts, positions, inventories, dates) is pickled, so by its
/// exact text, an inventory's positions in their order.
fn key(v: &Value) -> String {
    match v {
        Value::Decimal(d) => format!("n{}", d.normalize()),
        Value::Int(i) => format!("n{i}"),
        Value::Set(s) => {
            let mut s = s.clone();
            s.sort();
            format!("s{s:?}")
        }
        Value::Dict(d) => {
            let mut items: Vec<String> =
                d.iter().map(|(k, v)| format!("{k:?}={}", key(v))).collect();
            items.sort();
            format!("d{items:?}")
        }
        Value::Inventory(i) => {
            let ps: Vec<String> = i.iter().map(crate::value::position_text).collect();
            format!("i{ps:?}")
        }
        other => format!("{other:?}"),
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

impl Eval<'_> {
    /// A compiled pattern, ignoring case (`~`, `!~` and the functions) or not (`?~`).
    fn regex_case(&mut self, pattern: &str, ignore_case: bool) -> Option<&Regex> {
        self.regexes
            .entry((pattern.to_owned(), ignore_case))
            .or_insert_with(|| {
                RegexBuilder::new(pattern)
                    .case_insensitive(ignore_case)
                    .build()
                    .ok()
            })
            .as_ref()
    }

    fn regex(&mut self, pattern: &str) -> Option<&Regex> {
        self.regex_case(pattern, true)
    }

    fn eval(&mut self, t: &Typed, ctx: &Ctx) -> Value {
        match &t.node {
            Node::Column(i) => match ctx.row {
                Row::Values(v) => v[*i].clone(),
                Row::Posting {
                    posting, balance, ..
                } if ctx.columns[*i].0 == "balance" => {
                    let running = &mut self.running;
                    Value::Inventory(
                        balance
                            .get_or_init(|| {
                                if let Some(pos) = position(posting) {
                                    running.add(pos.number, &pos.currency, pos.cost.as_ref());
                                }
                                running.clone()
                            })
                            .clone(),
                    )
                }
                r => r.get(&ctx.columns[*i].0),
            },
            Node::Const(v) => v.clone(),
            Node::Aggregate(i) => ctx.aggregates[*i].clone(),
            Node::Row => match ctx.row {
                Row::Entry(d) | Row::Kind(d) => Value::Entry((*d).clone()),
                _ => Value::Null,
            },
            // AND stops at a null or a false; OR at a true, and is null when it found none but a null
            Node::And(a, b) => {
                for x in [a, b] {
                    match self.eval(x, ctx) {
                        Value::Null => return Value::Null,
                        v if !truthy(&v) => return Value::Bool(false),
                        _ => {}
                    }
                }
                Value::Bool(true)
            }
            Node::Or(a, b) => {
                let mut null = false;
                for x in [a, b] {
                    match self.eval(x, ctx) {
                        Value::Null => null = true,
                        v if truthy(&v) => return Value::Bool(true),
                        _ => {}
                    }
                }
                if null {
                    Value::Null
                } else {
                    Value::Bool(false)
                }
            }
            Node::Cast(a) => cast(self.eval(a, ctx), t.ty),
            Node::Subquery(plan) => {
                let key: *const Plan = &**plan;
                if let Some(v) = self.subqueries.get(&key) {
                    return v.clone();
                }
                // the outer query's running balance is its own
                let running = std::mem::take(&mut self.running);
                let table = self.run(self.ledger, plan);
                self.running = running;
                let column: Vec<Value> = table
                    .rows
                    .into_iter()
                    .filter_map(|r| r.into_iter().next())
                    .collect();
                // no rows: null
                let v = if column.is_empty() {
                    Value::Null
                } else {
                    Value::List(column)
                };
                self.subqueries.insert(key, v.clone());
                v
            }
            Node::Quantified {
                op,
                all,
                left,
                right,
            } => {
                let l = self.eval(left, ctx);
                if matches!(l, Value::Null) {
                    return Value::Null;
                }
                let items = match self.eval(right, ctx) {
                    Value::Null => return Value::Null,
                    Value::List(v) => v,
                    Value::Set(s) => s.into_iter().map(Value::Str).collect(),
                    _ => return Value::Null,
                };
                let mut hits = items
                    .into_iter()
                    .map(|x| matches!(self.operator(*op, vec![l.clone(), x]), Value::Bool(true)));
                Value::Bool(if *all {
                    hits.all(|h| h)
                } else {
                    hits.any(|h| h)
                })
            }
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
                let a = as_params(
                    FUNCTIONS[*i].args,
                    args.iter().map(|x| self.eval(x, ctx)).collect(),
                );
                // beanquery's functions give null for a null argument (all of them evaluated first); getitem is the
                // exception, and the columns some functions are given are not arguments
                let f = &FUNCTIONS[*i];
                // Python's repr of a set depends on its class: an entry's tags and links are frozensets, `accounts`
                // a set
                if f.name == "repr"
                    && let (Some(arg), Value::Set(s)) = (args.first(), &a[0])
                {
                    return Value::Str(set_repr(s, arg.ty != Type::StrSet));
                }
                if f.name != "getitem"
                    && a[..f.args.len().min(a.len())]
                        .iter()
                        .any(|v| matches!(v, Value::Null))
                {
                    return Value::Null;
                }
                match self.contextual(f.name, &a) {
                    Some(v) => v,
                    None => self.function(*i, a),
                }
            }
            Node::Op(i, args) => {
                let a = as_params(
                    OPERATORS[*i].args,
                    args.iter().map(|x| self.eval(x, ctx)).collect(),
                );
                self.operator(OPERATORS[*i].op, a)
            }
        }
    }

    /// The functions that read the row's entry or the whole ledger; `None` for the others.
    fn contextual(&mut self, name: &str, a: &[Value]) -> Option<Value> {
        use Value as V;
        let date = |v: Option<&Value>| match v {
            Some(V::Date(d)) => Some(*d),
            _ => None,
        };
        let entry_dict = |d: Option<&Arc<Directive>>| d.map(|d| meta_dict(&d.meta));
        Some(match (name, a) {
            // the row's `meta`, `entry` and `accounts` columns come after the written arguments (see compile)
            ("meta", [k, meta]) => lookup(meta.clone(), k),
            ("entry_meta", [k, entry]) => entry_meta(entry).map_or(V::Null, |m| lookup(m, k)),
            ("any_meta", [k, meta, entry]) => match lookup(meta.clone(), k) {
                V::Null => entry_meta(entry).map_or(V::Null, |m| lookup(m, k)),
                v => v,
            },
            ("has_account", [V::Str(pattern), V::Set(accounts)]) => self
                .regex(pattern)
                .map_or(V::Null, |r| V::Bool(accounts.iter().any(|a| r.is_match(a)))),
            ("has_account", _) => V::Null,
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
            // a null argument, a date among them, makes these null
            ("getprice" | "convert" | "value", args)
                if args.iter().any(|v| matches!(v, V::Null)) =>
            {
                V::Null
            }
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
                // `~` and `!~` ignore case, `?~` doesn't
                let found = self
                    .regex_case(p, op != Op::Matches)
                    .map(|r| r.is_match(&s));
                match found {
                    Some(m) => V::Bool(if op == Op::NotMatch { !m } else { m }),
                    None => V::Null,
                }
            }
            Op::In | Op::NotIn => {
                let found = match &a[1] {
                    V::Set(s) => match &a[0] {
                        V::Str(x) => s.contains(x),
                        _ => false,
                    },
                    V::List(s) => s.iter().any(|x| x.py_eq(&a[0])),
                    V::Dict(d) => d.iter().any(|(k, v)| {
                        if k.is_empty() {
                            order(v, &a[0]) == Ordering::Equal && v.ty() == a[0].ty()
                        } else {
                            matches!(&a[0], V::Str(x) if x == k)
                        }
                    }),
                    // Python's `in` on the rest: a substring; an amount's or position's fields (named tuples); an
                    // inventory's keys, which are tuples; anything else raises, which is null here (deviation 15)
                    V::Str(s) => match &a[0] {
                        V::Str(x) => s.contains(x.as_str()),
                        _ => return V::Null,
                    },
                    V::Amount(n, c) => match &a[0] {
                        V::Str(x) => x == c,
                        x => x.py_eq(&V::Decimal(*n)),
                    },
                    V::Position(p) => {
                        let units = V::Amount(p.number, p.currency.clone());
                        a[0].py_eq(&units)
                            || p.cost
                                .as_ref()
                                .is_some_and(|c| a[0].py_eq(&V::Cost(c.clone())))
                    }
                    V::Inventory(_) => false,
                    _ => return V::Null,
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
            // as beanquery's str(): TRUE and FALSE in capitals
            "str" => {
                return match &a[0] {
                    V::Null => V::Null,
                    V::Bool(b) => V::Str(if *b { "TRUE" } else { "FALSE" }.to_owned()),
                    v => V::Str(text(v)),
                };
            }
            "repr" => return V::Str(py_repr(&a[0])),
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
            ("parse_date", [V::Str(s)]) => opt(parse_date(s), V::Date),
            ("parse_date", [V::Str(s), V::Str(format)]) => opt(strptime(s, format), V::Date),
            ("interval", [V::Str(s)]) => opt(parse_interval(s), V::Interval),
            // null for an empty name; empty for a root
            ("parent", [V::Str(s)]) if s.is_empty() => V::Null,
            ("parent", [V::Str(s)]) => V::Str(s.rsplit_once(':').map_or("", |(p, _)| p).to_owned()),
            ("leaf", [V::Str(s)]) if s.is_empty() => V::Null,
            ("leaf", [V::Str(s)]) => V::Str(s.rsplit(':').next().unwrap_or(s).to_owned()),
            ("root", [V::Str(s)]) => V::Str(s.split(':').next().unwrap_or(s).to_owned()),
            // Python's `parts[:n]`: a negative n counts from the end
            ("root", [V::Str(s), V::Int(n)]) => {
                let parts: Vec<&str> = s.split(':').collect();
                let len = parts.len() as i64;
                let n = if *n < 0 {
                    (n + len).max(0)
                } else {
                    (*n).min(len)
                };
                V::Str(parts[..usize::try_from(n).unwrap_or(0)].join(":"))
            }
            ("length", [V::Str(s)]) => V::Int(s.chars().count() as i64),
            ("length", [V::Set(s)]) => V::Int(s.len() as i64),
            ("length", [V::List(s)]) => V::Int(s.len() as i64),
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
            // Python's `s[start:end]`: a negative bound counts from the end
            ("substr", [V::Str(s), V::Int(a), V::Int(b)]) => {
                let chars: Vec<char> = s.chars().collect();
                let n = chars.len() as i64;
                let bound = |x: i64| {
                    usize::try_from(if x < 0 { (x + n).max(0) } else { x.min(n) }).unwrap_or(0)
                };
                let (a, b) = (bound(*a), bound(*b));
                V::Str(if a < b {
                    chars[a..b].iter().collect()
                } else {
                    String::new()
                })
            }
            ("joinstr", [V::Set(s)]) => V::Str(s.join(",")),
            ("joinstr", [V::List(s)]) => match strings(s) {
                Some(s) => V::Str(s.join(",")),
                None => V::Null,
            },
            // Python's `re` without flags: case matters. findfirst matches at the start, over the values sorted
            ("findfirst", [V::Str(p), v @ (V::Set(_) | V::List(_))]) => {
                let mut sorted = match v {
                    V::Set(s) => s.clone(),
                    V::List(s) => strings(s).unwrap_or_default(),
                    _ => unreachable!(),
                };
                sorted.sort();
                match self.regex_case(&format!("^(?:{p})"), false) {
                    Some(r) => sorted
                        .into_iter()
                        .find(|x| r.is_match(x))
                        .map_or(V::Null, V::Str),
                    None => V::Null,
                }
            }
            ("grep", [V::Str(p), V::Str(s)]) => {
                let s = s.clone();
                match self.regex_case(p, false) {
                    Some(r) => r
                        .find(&s)
                        .map_or(V::Null, |m| V::Str(m.as_str().to_owned())),
                    None => V::Null,
                }
            }
            ("grepn", [V::Str(p), V::Str(s), V::Int(n)]) => {
                let s = s.clone();
                match self.regex_case(p, false) {
                    Some(r) => r
                        .captures(&s)
                        .and_then(|c| c.get(usize::try_from(*n).ok()?))
                        .map_or(V::Null, |m| V::Str(m.as_str().to_owned())),
                    None => V::Null,
                }
            }
            ("subst", [V::Str(p), V::Str(r), V::Str(s)]) => {
                let s = s.clone();
                match (python_repl(r), self.regex_case(p, false)) {
                    (Some(r), Some(re)) => V::Str(re.replace_all(&s, r.as_str()).into_owned()),
                    _ => V::Null,
                }
            }
            // Python's `s.split(sep)[n]`: a negative n counts from the end
            ("splitcomp", [V::Str(s), V::Str(sep), V::Int(n)]) if !sep.is_empty() => {
                let parts: Vec<&str> = s.split(sep.as_str()).collect();
                let i = if *n < 0 { *n + parts.len() as i64 } else { *n };
                usize::try_from(i)
                    .ok()
                    .and_then(|i| parts.get(i))
                    .map_or(V::Null, |x| V::Str((*x).to_owned()))
            }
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
                // the sign flipped unless the account is an asset or an expense (an unknown root is flipped too)
                let root = account.split(':').next().unwrap_or("");
                let flip = root != self.env.roots[0] && root != self.env.roots[4];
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
        let rows: Vec<Row> = match &plan.source {
            Source::Subquery(p) => {
                sub = self.run(ledger, p);
                sub.rows.iter().map(|r| Row::Values(r.clone())).collect()
            }
            Source::Table(t) => {
                // the period summarized as FROM's clauses ask (FROM's expression is part of the row filter)
                let c = &plan.entries;
                let mut entries: Vec<Arc<Directive>> = ledger.directives.clone();
                if c.open.is_some() || c.close.is_some() || c.clear {
                    entries = crate::summarize::apply(entries, c, &ledger.options);
                }
                owned = entries;
                let refs: Vec<&Arc<Directive>> = owned.iter().collect();
                table_rows(ledger, t, &refs)
            }
        };

        // each row filtered, then evaluated, before the next (the running balance depends on that order)
        self.running = Inventory::default();
        let keep = |ev: &mut Self, r: &Row| {
            plan.filter.as_ref().is_none_or(|f| {
                let ctx = Ctx {
                    row: r,
                    columns: &plan.columns,
                    aggregates: &[],
                };
                truthy(&ev.eval(f, &ctx))
            })
        };

        let mut out: Vec<Vec<Value>> = Vec::new();
        match &plan.group_by {
            None => {
                for r in &rows {
                    if !keep(self, r) {
                        continue;
                    }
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
                    if !keep(self, r) {
                        continue;
                    }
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
                        // first() reads its argument only until it has a value
                        if FUNCTIONS[a.func].name == "first"
                            && groups[g].1[j].iter().any(|v| !matches!(v, Value::Null))
                        {
                            continue;
                        }
                        let v = a
                            .arg
                            .as_ref()
                            .map_or(Value::Bool(true), |x| self.eval(x, &ctx));
                        groups[g].1[j].push(v);
                    }
                }
                // no rows, no groups: an aggregate query over nothing gives no row, as beanquery
                for (first, inputs) in groups {
                    let values: Vec<Value> = plan
                        .aggregates
                        .iter()
                        .zip(inputs)
                        .map(|(a, vals)| {
                            let f = &FUNCTIONS[a.func];
                            aggregate(f.name, a.arg.is_some(), f.result, vals)
                        })
                        .collect();
                    let ctx = Ctx {
                        row: &rows[first],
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

        // as beanquery: one Python sort per stretch of keys with the same direction, the last stretch first
        let mut end = plan.order_by.len();
        while end > 0 {
            let desc = plan.order_by[end - 1].1;
            let mut start = end - 1;
            while start > 0 && plan.order_by[start - 1].1 == desc {
                start -= 1;
            }
            let cols: Vec<usize> = plan.order_by[start..end].iter().map(|x| x.0).collect();
            let mut at: Vec<usize> = (0..out.len()).collect();
            crate::pysort::sort(&mut at, |&a, &b| tuple_lt(&out[a], &out[b], &cols), desc);
            let mut taken: Vec<Option<Vec<Value>>> = out.into_iter().map(Some).collect();
            out = at.into_iter().filter_map(|i| taken[i].take()).collect();
            end = start;
        }
        // DISTINCT after ORDER BY, as beanquery: the first of equal rows in that order is kept
        if plan.distinct {
            let mut seen = std::collections::HashSet::new();
            out.retain(|r| seen.insert(r[..plan.visible].iter().map(key).collect::<Vec<_>>()));
        }
        if let Some(n) = plan.limit {
            out.truncate(usize::try_from(n).unwrap_or(usize::MAX));
        }
        for r in &mut out {
            r.truncate(plan.visible);
        }
        let columns = plan.result();
        match plan.pivot_by {
            // a hidden target (by index) can't be pivoted on: beanquery fails there at run time
            Some((a, b)) if a < plan.visible && b < plan.visible => pivot(columns, out, a, b),
            _ => Table { columns, rows: out },
        }
    }
}

/// beanquery's sort: nulls first, then the values.
/// Python's `<` on the tuples of these columns: the first pair that isn't equal decides.
fn tuple_lt(a: &[Value], b: &[Value], cols: &[usize]) -> bool {
    cols.iter()
        .find(|&&c| !a[c].py_eq(&b[c]))
        .is_some_and(|&c| a[c].py_lt(&b[c]))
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
        if !keys.iter().any(|k| k.py_eq(&r[b])) {
            keys.push(r[b].clone());
        }
    }
    let mut at: Vec<usize> = (0..keys.len()).collect();
    crate::pysort::sort(&mut at, |&x, &y| keys[x].py_lt(&keys[y]), false);
    let keys: Vec<Value> = at.into_iter().map(|i| keys[i].clone()).collect();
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
    // as beanquery: the rows sorted by the first column, each stretch of equal values one row
    let mut order: Vec<usize> = (0..rows.len()).collect();
    crate::pysort::sort(&mut order, |&x, &y| rows[x][a].py_lt(&rows[y][a]), false);
    let mut out: Vec<Vec<Value>> = Vec::new();
    for i in order {
        let r = &rows[i];
        if !out
            .last()
            .is_some_and(|last: &Vec<Value>| last[0].py_eq(&r[a]))
        {
            let mut row = vec![r[a].clone()];
            row.resize(out_cols.len(), Value::Null);
            out.push(row);
        }
        let col = keys.iter().position(|k| k.py_eq(&r[b])).unwrap_or(0);
        let last = out.len() - 1;
        for (n, &o) in others.iter().enumerate() {
            out[last][1 + col * others.len() + n] = r[o].clone();
        }
    }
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

/// A replacement for Python's `re.sub` written for the regex crate: `\\1` and `\\g<name>` are groups, `\\n` and
/// the like are characters, `$` is itself. Null (None) for what Python rejects.
fn python_repl(r: &str) -> Option<String> {
    let mut out = String::new();
    let mut chars = r.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '$' => out.push_str("$$"),
            '\\' => match chars.next() {
                None => return None,
                Some(d) if d.is_ascii_digit() => {
                    let mut n = d.to_string();
                    if let Some(e) = chars.peek().filter(|e| e.is_ascii_digit()) {
                        n.push(*e);
                        chars.next();
                    }
                    out.push_str(&format!("${{{n}}}"));
                }
                Some('g') => {
                    if chars.next() != Some('<') {
                        return None;
                    }
                    let name: String = chars.by_ref().take_while(|x| *x != '>').collect();
                    if name.is_empty() {
                        return None;
                    }
                    out.push_str(&format!("${{{name}}}"));
                }
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some('f') => out.push('\x0c'),
                Some('v') => out.push('\x0b'),
                Some('a') => out.push('\x07'),
                Some('b') => out.push('\x08'),
                Some('\\') => out.push('\\'),
                Some(d) if d.is_ascii_alphabetic() => return None,
                Some(d) => {
                    out.push('\\');
                    out.push(d);
                }
            },
            c => out.push(c),
        }
    }
    Some(out)
}

/// Python's `datetime.strptime(text, format).date()`: the format made a regex, matched case-insensitively from the
/// start, all of the text consumed; year 1900, January and the 1st unless given. Null where Python raises.
fn strptime(text: &str, format: &str) -> Option<Date> {
    const MONTHS: [&str; 12] = [
        "january",
        "february",
        "march",
        "april",
        "may",
        "june",
        "july",
        "august",
        "september",
        "october",
        "november",
        "december",
    ];
    const DAYS: [&str; 7] = [
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
        "sunday",
    ];
    // Python's alternatives for the names: longest first
    let names = |full: &[&str], short: bool| {
        let mut v: Vec<String> = full
            .iter()
            .map(|n| {
                if short {
                    n[..3].to_owned()
                } else {
                    (*n).to_owned()
                }
            })
            .collect();
        v.sort_by_key(|n| std::cmp::Reverse(n.len()));
        v.join("|")
    };
    let mut re = String::from("^(?i:");
    let mut chars = format.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '%' {
            let d = chars.next()?;
            let part = match d {
                'd' => "(?P<d>3[01]|[12]\\d|0[1-9]|[1-9]| [1-9])".to_owned(),
                'm' => "(?P<m>1[0-2]|0[1-9]|[1-9])".to_owned(),
                'Y' => "(?P<Y>\\d\\d\\d\\d)".to_owned(),
                'y' => "(?P<y>\\d\\d)".to_owned(),
                'j' => {
                    "(?P<j>36[0-6]|3[0-5]\\d|[12]\\d\\d|0[1-9]\\d|00[1-9]|[1-9]\\d|0[1-9]|[1-9])"
                        .to_owned()
                }
                'H' => "(?:2[0-3]|[0-1]\\d|\\d)".to_owned(),
                'I' => "(?:1[0-2]|0[1-9]|[1-9])".to_owned(),
                'M' => "(?:[0-5]\\d|\\d)".to_owned(),
                'S' => "(?:6[0-1]|[0-5]\\d|\\d)".to_owned(),
                'f' => "(?:[0-9]{1,6})".to_owned(),
                'p' => "(?:am|pm)".to_owned(),
                'U' | 'W' => "(?:5[0-3]|[0-4]\\d|\\d)".to_owned(),
                'w' => "(?:[0-6])".to_owned(),
                'u' => "(?:[1-7])".to_owned(),
                'b' => format!("(?P<b>{})", names(&MONTHS, true)),
                'B' => format!("(?P<B>{})", names(&MONTHS, false)),
                'a' => format!("(?:{})", names(&DAYS, true)),
                'A' => format!("(?:{})", names(&DAYS, false)),
                '%' => "%".to_owned(),
                _ => return None,
            };
            re.push_str(&part);
        } else if c.is_whitespace() {
            while chars.peek().is_some_and(|x| x.is_whitespace()) {
                chars.next();
            }
            re.push_str("\\s+");
        } else {
            re.push_str(&regex::escape(&c.to_string()));
        }
    }
    re.push(')');
    let caps = Regex::new(&re).ok()?.captures(text)?;
    if caps.get(0)?.end() != text.len() {
        return None;
    }
    let num = |k: &str| {
        caps.name(k)
            .and_then(|m| m.as_str().trim().parse::<i64>().ok())
    };
    let month_of = |k: &str| {
        caps.name(k).and_then(|m| {
            let m = m.as_str().to_lowercase();
            MONTHS
                .iter()
                .position(|n| n.starts_with(&m) && (k == "b" || **n == m))
        })
    };
    let year = match (num("Y"), num("y")) {
        (Some(y), _) => y,
        (None, Some(y)) if y <= 68 => 2000 + y,
        (None, Some(y)) => 1900 + y,
        _ => 1900,
    };
    let month = num("m")
        .or_else(|| {
            month_of("B")
                .or_else(|| month_of("b"))
                .map(|i| i as i64 + 1)
        })
        .unwrap_or(1);
    let day = num("d").unwrap_or(1);
    match num("j") {
        // the day of the year decides the month and day
        Some(j) => add_days(Date::new(year, 1, 1)?, j - 1),
        None => Date::new(year, month, day),
    }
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
                    return opt(currencies.as_ref(), |c| {
                        V::List(c.iter().cloned().map(V::Str).collect())
                    });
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
            // Python's: the sign of the divisor
            Op::Mod => match x.checked_rem(*y) {
                None => V::Null,
                Some(r) if r != 0 && (r < 0) != (*y < 0) => V::Int(r + y),
                Some(r) => V::Int(r),
            },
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

/// Arguments as a signature takes them: a bool passed where an int is taken is that int (compile's `bases`).
fn as_params(params: &[Type], mut args: Vec<Value>) -> Vec<Value> {
    for (p, a) in params.iter().zip(args.iter_mut()) {
        if *p == Type::Int
            && let Value::Bool(b) = a
        {
            *a = Value::Int(i64::from(*b));
        }
    }
    args
}

/// A list's items, if all are strings.
fn strings(items: &[Value]) -> Option<Vec<String>> {
    items
        .iter()
        .map(|v| match v {
            Value::Str(s) => Some(s.clone()),
            _ => None,
        })
        .collect()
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

/// Python's `Decimal % Decimal`, exactly: the remainder of the truncated division, with the dividend's sign (a zero
/// too) and the smaller exponent.
fn rem(x: Decimal, y: Decimal) -> Option<Decimal> {
    if y.is_zero() {
        return None;
    }
    let e = x.exponent().min(y.exponent());
    let scale = |d: Decimal| -> Option<u128> {
        d.coefficient()
            .checked_mul(10u128.checked_pow(u32::try_from(d.exponent() - e).ok()?)?)
    };
    Some(Decimal::new(x.is_sign_negative(), scale(x)? % scale(y)?, e))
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

fn aggregate(name: &str, has_arg: bool, result: Type, vals: Vec<Value>) -> Value {
    let present = || vals.iter().filter(|v| !matches!(v, Value::Null));
    match name {
        "count" => Value::Int(if has_arg {
            present().count()
        } else {
            vals.len()
        } as i64),
        // the first value that isn't null; the last value, null or not
        "first" => present().next().cloned().unwrap_or(Value::Null),
        "last" => vals.last().cloned().unwrap_or(Value::Null),
        // kept when a later value is `<` (min) or `>` (max) it, as Python compares
        "min" => present()
            .fold(None, |m: Option<&Value>, v| match m {
                Some(m) if !v.py_lt(m) => Some(m),
                _ => Some(v),
            })
            .cloned()
            .unwrap_or(Value::Null),
        "max" => present()
            .fold(None, |m: Option<&Value>, v| match m {
                Some(m) if !v.py_gt(m) => Some(m),
                _ => Some(v),
            })
            .cloned()
            .unwrap_or(Value::Null),
        // a sum starts from zero, so a group of nulls sums to zero (an empty inventory)
        _ => match result {
            // a sum of bools counts the true ones
            Type::Int | Type::Bool => Value::Int(
                present()
                    .filter_map(|v| match v {
                        Value::Int(i) => Some(*i),
                        Value::Bool(b) => Some(i64::from(*b)),
                        _ => None,
                    })
                    .sum(),
            ),
            Type::Decimal => {
                Value::Decimal(present().filter_map(dec).fold(Decimal::ZERO, |a, b| a + b))
            }
            _ => {
                let mut inv = Inventory::default();
                for v in present() {
                    add_to(&mut inv, v);
                }
                Value::Inventory(inv)
            }
        },
    }
}

/// Python's `str()` of a value.
pub(crate) fn text(v: &Value) -> String {
    v.to_string()
}
