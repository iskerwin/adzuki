//! The versioned API (docs/api.md): one table of operations, answered with JSON over HTTP (`/api/v1/…`) and by
//! `adzuki mcp`.

use adzuki_core::data::Kind;
use adzuki_core::{Date, FileId, path};
use adzuki_diag::{Diagnostic, Lang, Place, diagnose};
use adzuki_engine::Parsed;
use adzuki_query::render;
use adzuki_report::named::{self, Reports};
use adzuki_syntax::parse;
use serde_json::{Map, Value, json};

use crate::book::Book;
use crate::edit::{Desk, Done, No, entry_source, mark, plain, short, text};
use crate::queries::{self, Answer};
use crate::{page, url, words};

/// Goes up when an operation changes in a way its callers would notice.
pub const VERSION: &str = "1.0.0";
/// Where it is over HTTP.
pub const PATH: &str = "/api/v1/";
/// The most entries given at once, and how many when it isn't said.
const MOST: usize = 1000;
const SOME: usize = 100;

pub struct Operation {
    pub name: &'static str,
    pub writes: bool,
    pub about: &'static str,
    pub params: &'static [Param],
}

pub struct Param {
    pub name: &'static str,
    pub needed: bool,
    pub kind: Type,
    pub about: &'static str,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Type {
    Text,
    Number,
    Flag,
    /// `[{"account": "…", "amount": "…"}]`.
    Postings,
}

const fn p(name: &'static str, kind: Type, about: &'static str) -> Param {
    Param {
        name,
        needed: false,
        kind,
        about,
    }
}

const fn needed(name: &'static str, kind: Type, about: &'static str) -> Param {
    Param {
        needed: true,
        ..p(name, kind, about)
    }
}

const PERIOD: Param = p(
    "period",
    Type::Text,
    "A period: 2026, 2026-Q2, 2026-03 - 2026-06, month-1, year",
);
const FILTER: Param = p(
    "filter",
    Type::Text,
    "Only matching entries: #tag, ^link, payee:\"regex\", any(account:\"regex\")",
);
const ACCOUNT_FILTER: Param = p(
    "account_filter",
    Type::Text,
    "Only entries with a matching account: a regular expression",
);
const ID: Param = needed("id", Type::Text, "The entry's id, from `entries`");
const WAS: Param = needed(
    "was",
    Type::Text,
    "The entry's `was`, from `entries`: refused if the entry has changed since",
);
const FORCE: Param = p(
    "force",
    Type::Flag,
    "Write even if it adds errors to the ledger",
);

pub const OPERATIONS: &[Operation] = &[
    Operation {
        name: "ledger",
        writes: false,
        about: "The ledger: its title, files, operating currencies, how many entries and errors",
        params: &[],
    },
    Operation {
        name: "check",
        writes: false,
        about: "The ledger's errors: where each is, what it means, how to fix it",
        params: &[],
    },
    Operation {
        name: "accounts",
        writes: false,
        about: "The accounts, with the days they were opened and closed and their currencies",
        params: &[],
    },
    Operation {
        name: "entries",
        writes: false,
        about: "Entries as ledger text, the latest first, each with the `id` and `was` that change and delete need",
        params: &[
            PERIOD,
            ACCOUNT_FILTER,
            FILTER,
            p("from", Type::Number, "How many to skip"),
            p("limit", Type::Number, "How many to give: 100, at most 1000"),
        ],
    },
    Operation {
        name: "query",
        writes: false,
        about: "Runs a BQL query, as beanquery does: SELECT account, sum(position) WHERE account ~ \"Expenses\" AND \
                year = 2026 GROUP BY account ORDER BY account. Amounts are exact decimals",
        params: &[needed("query", Type::Text, "The query")],
    },
    Operation {
        name: "report",
        writes: false,
        about: "A report: trial-balance, balances, balance-sheet, income-statement, journal, net-worth, \
                interval-totals, budgets, statistics, holdings, register, capital-gains, cash-flow or returns. \
                Income, liabilities and equity are negative, as in the ledger",
        params: &[
            needed("name", Type::Text, "Which report"),
            PERIOD,
            p(
                "conversion",
                Type::Text,
                "at_cost (if left out), at_value, units, or a currency",
            ),
            p(
                "interval",
                Type::Text,
                "For reports over time: year, quarter, month, week or day",
            ),
            p("account", Type::Text, "For the journal and the register"),
            p(
                "accounts",
                Type::Text,
                "Comma-separated, for interval totals, cash flow and returns",
            ),
            FILTER,
            ACCOUNT_FILTER,
        ],
    },
    Operation {
        name: "add",
        writes: true,
        about: "Adds a transaction, a balance check or a note where its date belongs. Refused, with the errors, if it \
                would add errors to the ledger. With `look` nothing is written: it says what would be",
        params: &[
            needed("date", Type::Text, "YYYY-MM-DD"),
            p(
                "kind",
                Type::Text,
                "transaction (if left out), balance or note",
            ),
            p("flag", Type::Text, "* or !"),
            p("payee", Type::Text, "The payee"),
            p("narration", Type::Text, "What it was for"),
            p("marks", Type::Text, "Tags and links: #trip ^invoice-1"),
            p(
                "postings",
                Type::Postings,
                "A transaction's postings; one amount may be left out",
            ),
            p(
                "account",
                Type::Text,
                "A balance check's or a note's account",
            ),
            p("amount", Type::Text, "A balance check's amount: 100.00 USD"),
            p("comment", Type::Text, "A note's text"),
            p(
                "file",
                Type::Text,
                "One of the ledger's files, as `ledger` names it; chosen if left out",
            ),
            p("look", Type::Flag, "Only say what would be written"),
            FORCE,
        ],
    },
    Operation {
        name: "change",
        writes: true,
        about: "Replaces an entry with another text. Refused if it isn't one entry, or adds errors to the ledger",
        params: &[
            ID,
            WAS,
            needed("text", Type::Text, "The entry's new text, all of it"),
            FORCE,
        ],
    },
    Operation {
        name: "delete",
        writes: true,
        about: "Deletes an entry. Refused if that adds errors to the ledger",
        params: &[ID, WAS, FORCE],
    },
];

/// An answer: its HTTP status and its JSON.
pub struct Answered {
    pub status: u16,
    pub json: String,
}

pub fn find(name: &str) -> Option<&'static Operation> {
    OPERATIONS.iter().find(|o| o.name == name)
}

/// The arguments a GET's query gives. A name given twice is refused, as is one the operation doesn't know.
pub fn from_query(op: &Operation, query: &str) -> Result<Value, String> {
    let mut out = Map::new();
    for (k, v) in url::all(query) {
        let kind = op.params.iter().find(|p| p.name == k).map(|p| p.kind);
        let v = match kind {
            Some(Type::Number) => match v.parse::<u64>() {
                Ok(n) => n.into(),
                Err(_) => return Err(format!("{k} is not a number")),
            },
            _ => v.into(),
        };
        if out.insert(k.clone(), v).is_some() {
            return Err(format!("{k} is given twice"));
        }
    }
    Ok(Value::Object(out))
}

/// Nothing misspelt is passed over: a filter that isn't applied would give another answer than the one asked for.
fn checked(op: &Operation, v: &Value) -> Result<(), String> {
    let given = v.as_object().ok_or("the arguments are not an object")?;
    for (k, v) in given {
        let Some(p) = op.params.iter().find(|p| p.name == k) else {
            return Err(format!("{} has no {k}", op.name));
        };
        let right = match p.kind {
            Type::Text => v.is_string(),
            Type::Number => v.is_u64(),
            Type::Flag => v.is_boolean(),
            Type::Postings => v.as_array().is_some_and(|all| {
                all.iter().all(|x| {
                    x["account"].is_string()
                        && x.as_object().is_some_and(|o| {
                            let known = |(k, v): (&String, &Value)| {
                                (k == "account" || k == "amount") && v.is_string()
                            };
                            o.iter().all(known)
                        })
                })
            }),
        };
        if !right {
            return Err(format!("{k} is not what {} takes", op.name));
        }
    }
    match op
        .params
        .iter()
        .find(|p| p.needed && !given.contains_key(p.name))
    {
        Some(p) => Err(format!("{} needs {}", op.name, p.name)),
        None => Ok(()),
    }
}

/// Does `op`. Whether it may write is for the caller to have settled.
pub(crate) fn call(desk: &Desk, op: &Operation, v: &Value) -> Answered {
    let done = checked(op, v).map_err(No::Wrong).and_then(|()| {
        let book = desk.book();
        match op.name {
            "ledger" => Ok(ledger(&book).to_string()),
            "check" => Ok(json!({"errors": errors(&book.ledger)}).to_string()),
            "accounts" => Ok(accounts(&book).to_string()),
            "entries" => entries(desk, &book, v),
            "query" => query(desk, &book, text(v, "query")),
            "report" => report(desk, &book, v),
            "add" => written(add(desk, &book, v)),
            "change" => one_entry(text(v, "text")).and_then(|()| written(desk.change_entry(v))),
            "delete" => written(desk.delete_entry(v)),
            _ => Err(No::NotThere),
        }
    });
    let (status, json) = match done {
        Ok(json) => (200, json),
        Err(No::Changed(file)) => (
            409,
            json!({"error": format!("{file} has changed since it was read")}).to_string(),
        ),
        Err(No::NotThere) => (
            404,
            json!({"error": "there is no such entry or file"}).to_string(),
        ),
        Err(No::Wrong(e)) => (400, json!({"error": e}).to_string()),
        Err(No::Twice(e)) => (422, json!({"error": e}).to_string()),
        Err(No::Strained(all)) => (
            422,
            json!({"error": "not written: an account would run short", "errors": all}).to_string(),
        ),
        Err(No::Errors(all)) => (
            422,
            json!({"error": "not written: it adds errors to the ledger", "errors": all})
                .to_string(),
        ),
    };
    Answered { status, json }
}

fn written(done: Done) -> Result<String, No> {
    let mut v = done?;
    if let Some(o) = v.as_object_mut() {
        let looked = o.remove("version").is_none();
        o.insert("written".into(), (!looked).into());
    }
    Ok(v.to_string())
}

fn ledger(book: &Book) -> Value {
    let files = book.ledger.files.iter().map(|f| short(book, &f.path));
    json!({
        "api": VERSION,
        "title": book.title,
        "main": book.ledger.files.first().map(|f| &f.path),
        "files": files.collect::<Vec<_>>(),
        "operating_currencies": book.operating_currencies,
        "entries": book.ledger.directives.len(),
        "errors": book.ledger.errors.len(),
    })
}

fn accounts(book: &Book) -> Value {
    let mut all: Vec<Value> = Vec::new();
    for d in &book.ledger.directives {
        if let Kind::Open {
            account,
            currencies,
            ..
        } = &d.kind
        {
            all.push(json!({
                "account": account,
                "open": d.date.to_string(),
                "close": book.closed.get(account).map(ToString::to_string),
                "currencies": currencies.as_deref().unwrap_or_default(),
            }));
        }
    }
    all.sort_by(|a, b| text(a, "account").cmp(text(b, "account")));
    json!({ "accounts": all })
}

fn entries(desk: &Desk, book: &Book, v: &Value) -> Result<String, No> {
    let w = words::of(Lang::En);
    let (period, account) = (text(v, "period"), text(v, "account_filter"));
    let seen = page::filtered(
        book,
        period,
        page::filters(account, text(v, "filter"), w),
        (w, desk.today),
    );
    let seen = seen.map_err(No::Wrong)?;
    let number = |k: &str, or: usize| v[k].as_u64().map_or(or, |n| n as usize);
    let commas = book.ledger.options.truthy("render_commas");
    // a period begins with entries that sum up what was before it, the opens and prices of before among them
    let within = |d: Date| seen.range.is_none_or(|r| r.begin <= d && d < r.end);
    let own = seen.entries.iter().rev();
    let own = own.filter(|d| book.id(d).is_some() && within(d.date));
    let total = own.clone().count();
    let shown = own
        .skip(number("from", 0))
        .take(number("limit", SOME).min(MOST));
    let all: Vec<Value> = shown
        .map(|d| {
            let id = book.id(d);
            let source = id.and_then(|id| entry_source(book, id));
            let source = source.map(|(_, _, _, text)| text);
            json!({
                "id": id.map(|id| id.0.to_string()),
                "was": source.as_deref().map(mark),
                "type": d.type_name(),
                "date": d.date.to_string(),
                "file": short(book, &d.meta.file),
                "line": d.meta.line,
                "text": source.unwrap_or_else(|| adzuki_edit::print::entry(d, commas)),
            })
        })
        .collect();
    Ok(json!({"total": total, "entries": all}).to_string())
}

fn query(desk: &Desk, book: &Book, q: &str) -> Result<String, No> {
    let entries = &book.ledger.directives;
    match queries::run(entries, book, q, desk.w()).map_err(No::Wrong)? {
        Answer::Table(t) => Ok(render::json(&t).trim_end().to_owned()),
        Answer::Text(t) => Ok(json!({ "text": t }).to_string()),
    }
}

fn report(desk: &Desk, book: &Book, v: &Value) -> Result<String, No> {
    let given = |k: &str| v[k].as_str();
    let options = named::Options {
        period: given("period"),
        conversion: given("conversion"),
        interval: given("interval"),
        account: given("account"),
        accounts: given("accounts"),
        filter: given("filter"),
        account_filter: given("account_filter"),
    };
    let name = text(v, "name");
    if !named::NAMES.contains(&name) {
        return Err(No::Wrong(format!(
            "there is no report {name}: {}",
            named::NAMES.join(", ")
        )));
    }
    let reports = Reports::new(&book.ledger, options, desk.today).map_err(No::Wrong)?;
    let json = reports.json(name).map_err(No::Wrong)?;
    Ok(json.trim_end().to_owned())
}

fn add(desk: &Desk, book: &Book, v: &Value) -> Done {
    if !["", "transaction", "balance", "note"].contains(&text(v, "kind")) {
        return Err(No::Wrong("kind is transaction, balance or note".to_owned()));
    }
    let mut v = v.clone();
    // named as `ledger` names it
    let root = book.ledger.files.first().map_or("", |f| &*f.path);
    if !text(&v, "file").is_empty() {
        let file = path::normalize(&path::join(path::dirname(root), text(&v, "file")));
        v["file"] = file.into();
    }
    desk.add(&v)
}

/// The text is one entry and nothing else: not an option, an include or a plugin, which would do more than was said.
fn one_entry(text: &str) -> Result<(), No> {
    // as it will be written
    let text = &*plain(text);
    let read = parse(FileId(0), "", text);
    let wrong = |why: &str| Err(No::Wrong(format!("the text is not one entry: {why}")));
    // the ledger may name its root accounts otherwise: the load with it tells
    let mut errors = read.errors.iter();
    if let Some(e) = errors.find(|e| !e.message.starts_with("Invalid account name")) {
        return wrong(&e.message);
    }
    if read.directives.len() != 1 {
        return wrong(&format!("there are {}", read.directives.len()));
    }
    let other = |l: &str| {
        [
            "option", "include", "plugin", "pushtag", "poptag", "pushmeta", "popmeta",
        ]
        .iter()
        .any(|k| l.starts_with(k))
    };
    match text.lines().find(|l| other(l)) {
        // inside a string over several lines it would only be text, which is refused too
        Some(l) => wrong(l),
        None => Ok(()),
    }
}

/// The ledger's errors as `adzuki check --format json` writes them.
pub fn errors(ledger: &Parsed) -> Vec<Value> {
    let all = diagnose(ledger);
    all.iter().map(|d| to_json(d, ledger)).collect()
}

fn place_json(p: &Place, ledger: &Parsed) -> Value {
    let text = ledger
        .files
        .iter()
        .find(|f| f.path == p.file)
        .map_or("", |f| &*f.text);
    let start = p.range.start.min(text.len());
    let line = text[..start].matches('\n').count() + 1;
    let column = text[text[..start].rfind('\n').map_or(0, |i| i + 1)..start]
        .chars()
        .count()
        + 1;
    json!({"file": p.file, "start": p.range.start, "end": p.range.end, "line": line, "column": column})
}

fn to_json(d: &Diagnostic, ledger: &Parsed) -> Value {
    json!({
        "code": d.code,
        "kind": d.error.kind.name(),
        "file": d.error.file,
        "line": d.error.line,
        "message": d.message.en,
        "message_zh": d.message.zh,
        "place": d.place.as_ref().map(|p| place_json(p, ledger)),
        "labels": d.labels.iter().map(|l| json!({"place": place_json(&l.place, ledger), "text": l.text.en, "text_zh": l.text.zh})).collect::<Vec<_>>(),
        "fixes": d.fixes.iter().map(|f| json!({
            "title": f.title.en,
            "title_zh": f.title.zh,
            "safe": f.safe,
            "edits": f.edits.iter().map(|(file, e)| json!({"file": file, "start": e.range.start, "end": e.range.end, "text": e.text})).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
    })
}
