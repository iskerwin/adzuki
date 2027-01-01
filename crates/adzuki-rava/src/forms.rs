//! The pages things are written on: a new entry, one entry with what it did, and a file's source.

use std::collections::HashMap;

use adzuki_core::Date;
use adzuki_core::data::Kind;
use adzuki_diag::doctor;
use adzuki_engine::EntryId;
use askama::Template;
use serde_json::Value;

use crate::Response;
use crate::book::Book;
use crate::edit::{entry_source, mark, plain, short};
use crate::journal::Text;
use crate::page::{Ask, Rows, Shell, html};
use crate::url;
use crate::words::Words;

fn files(book: &Book) -> Vec<(&str, String)> {
    let all = book.ledger.files.iter();
    all.map(|f| (&*f.path, short(book, &f.path))).collect()
}

/// The source of `file` at `line`, in Rava's editor or the system's.
pub fn editor_href(book: &Book, ask: &Ask, file: &str, line: u32) -> String {
    let line = line.to_string();
    if book.fava.external_editor {
        return format!(
            "beancount://{}?lineno={line}",
            url::encode(file).replace("%2F", "/")
        );
    }
    ask.link("/editor/", &[("file", file), ("line", &line)])
}

#[derive(Template)]
#[template(path = "add.html")]
struct Add<'a> {
    w: &'a Words,
    icons: &'static str,
    shell: Shell<'a>,
    kinds: [(&'static str, &'static str); 6],
    /// What the script offers to choose from.
    offers: String,
    /// Each with the places the ledger writes it to.
    currencies: Vec<(String, i32)>,
    floats: Option<Vec<(String, String)>>,
    people: bool,
    fees: bool,
    claims: bool,
    rewards: String,
    today: Date,
    currency: &'a str,
    /// The ones used most come first.
    payees: Vec<&'a str>,
    files: Vec<(&'a str, String)>,
}

pub fn add(book: &Book, w: &Words, shell: Shell, today: Date) -> Response {
    // who is paid or pays: the last used first, and not who only starts or closes the books (an entry to equity)
    let equity = book.ledger.options.root_names()[2];
    let booked = |a: &str| a.strip_prefix(equity).is_some_and(|r| r.starts_with(':'));
    let mut used: HashMap<&str, (Date, usize)> = HashMap::new();
    for d in &book.ledger.directives {
        if let Kind::Transaction {
            payee: Some(p),
            postings,
            ..
        } = &d.kind
            && !postings.iter().any(|x| booked(&x.account))
        {
            let e = used.entry(p).or_insert((d.date, 0));
            e.0 = e.0.max(d.date);
            e.1 += 1;
        }
    }
    let mut payees: Vec<(&str, (Date, usize))> =
        used.into_iter().filter(|(p, _)| !p.is_empty()).collect();
    payees.sort_by_key(|(p, (last, n))| (std::cmp::Reverse(*last), std::cmp::Reverse(*n), *p));
    let offers = crate::quick::offers(book, today, w);
    let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let name = |v: &Value| v.as_str().map(str::to_owned);
    html(
        200,
        &Add {
            w,
            icons: include_str!("../static/icons.svg"),
            shell,
            kinds: [
                ("expense", w.spent),
                ("income", w.earned),
                ("transfer", w.moved),
                ("transaction", w.by_postings),
                ("balance", w.k_balance),
                ("note", w.k_note),
            ],
            today,
            currencies: list(&offers["currencies"])
                .iter()
                .filter_map(name)
                .map(|c| {
                    let places = book.precisions.places(&c);
                    (c, places)
                })
                .collect(),
            floats: offers["floats"].as_array().map(|all| {
                let pair = |f: &Value| Some((name(&f[0])?, name(&f[1])?));
                all.iter().filter_map(pair).collect()
            }),
            people: offers["people"].is_array(),
            claims: offers["claims"] == true,
            fees: offers["fees"] == true,
            rewards: name(&offers["rewards"]).unwrap_or_default(),
            offers: offers.to_string(),
            currency: book.operating_currencies.first().map_or("", |c| c),
            payees: payees.into_iter().map(|(p, _)| p).collect(),
            files: files(book),
        },
    )
}

#[derive(Template)]
#[template(path = "entry.html")]
struct EntryPage<'a> {
    w: &'a Words,
    shell: Shell<'a>,
    id: u64,
    was: String,
    text: String,
    rows: usize,
    place: String,
    editor: String,
    history: String,
    /// The form filled with the same again, and with its refund.
    like: Option<String>,
    refund: Option<String>,
    journal: String,
    /// The subscriptions it can be made a charge of.
    joins: Vec<String>,
    /// The transactions of its day and file, as they are in it: each one's id, mark, words and whether it is this one.
    day: Vec<(u64, String, String, bool)>,
    /// Each account's balance before the entry and after it.
    context: Vec<(Text, String, String)>,
}

/// The transactions written on the day and in the file of the one at `i`; none when it is alone.
fn same_day(book: &Book, i: usize) -> Vec<(u64, String, String, bool)> {
    let me = &book.ledger.directives[i];
    let all = book.ledger.directives.iter().zip(&book.ids).enumerate();
    let mut day: Vec<_> = all
        .filter(|(_, (d, _))| d.date == me.date && d.span.file == me.span.file)
        .filter_map(|(j, (d, id))| {
            let Kind::Transaction {
                payee, narration, ..
            } = &d.kind
            else {
                return None;
            };
            let words = [payee.as_deref().unwrap_or(""), narration];
            let words: Vec<&str> = words.into_iter().filter(|x| !x.is_empty()).collect();
            let row = (
                (*id)?.0,
                crate::edit::was(book, d),
                words.join(" · "),
                i == j,
            );
            Some((d.span.range().start, row))
        })
        .collect();
    let mine = matches!(me.kind, Kind::Transaction { .. });
    day.sort_by_key(|(at, _)| *at);
    let rows: Vec<_> = day.into_iter().map(|(_, row)| row).collect();
    if mine && rows.len() > 1 {
        rows
    } else {
        Vec::new()
    }
}

pub fn entry(book: &Book, id: EntryId, w: &Words, shell: Shell, ask: &Ask) -> Response {
    let Some((i, file, _, text)) = entry_source(book, id) else {
        return Response::text(404, "Not found");
    };
    let d = &book.ledger.directives[i];
    let rows = Rows::plain(book, w, ask);
    // an incomplete ledger's balances are wrong (deviation 21)
    let told = book.ledger.unread.is_empty()
        && matches!(d.kind, Kind::Transaction { .. } | Kind::Balance { .. });
    let context = if told {
        doctor::context(&book.ledger, i)
    } else {
        Vec::new()
    };
    let day = same_day(book, i);
    let shown = plain(&text);
    html(
        200,
        &EntryPage {
            w,
            shell,
            id: id.0,
            was: mark(&text),
            rows: shown.lines().count() + 1,
            text: shown,
            place: format!("{}:{}", short(book, file), d.meta.line),
            editor: editor_href(book, ask, file, d.meta.line),
            journal: ask.link("/journal/", &[]),
            like: matches!(d.kind, Kind::Transaction { .. })
                .then(|| ask.link("/add/", &[("like", &id.0.to_string())])),
            refund: crate::again::draft(book, id, true, w)
                .map(|_| ask.link("/add/", &[("refund", &id.0.to_string())])),
            history: ask.link("/history/", &[("entry", &id.0.to_string())]),
            joins: crate::subs::joinable(book, i),
            day,
            context: context
                .into_iter()
                .map(|c| {
                    let href = rows.href(&c.account);
                    let account = Text {
                        text: c.account,
                        href,
                    };
                    (account, grouped(&c.before), grouped(&c.after))
                })
                .collect(),
        },
    )
}

#[derive(Template)]
#[template(path = "editor.html")]
struct EditorPage<'a> {
    w: &'a Words,
    shell: Shell<'a>,
    file: String,
    line: String,
    files: Vec<(&'a str, String)>,
}

pub fn editor(book: &Book, w: &Words, shell: Shell, query: &str) -> Response {
    let known = |f: &String| book.ledger.files.iter().any(|x| x.path == *f);
    let asked = Some(url::get(query, "file")).filter(known);
    let file = asked.or_else(|| book.fava.default_file.clone().filter(known));
    let first = || {
        book.ledger
            .files
            .first()
            .map_or(String::new(), |f| f.path.clone())
    };
    html(
        200,
        &EditorPage {
            w,
            shell,
            file: file.unwrap_or_else(first),
            line: url::get(query, "line"),
            files: files(book),
        },
    )
}

/// The numbers in a balance's words with the page's thousands separators, as every other figure is shown:
/// `6763.51 CNY, 20 HKD` is `6,763.51 CNY, 20 HKD`.
fn grouped(words: &str) -> String {
    let one = |w: &str| {
        let (n, rest) = w.strip_suffix(',').map_or((w, ""), |n| (n, ","));
        let (minus, n) = n.strip_prefix('-').map_or(("", n), |n| ("\u{2212}", n));
        match adzuki_core::Decimal::from_literal(n) {
            Some(d) => format!("{minus}{}{rest}", crate::money::exact(d)),
            None => w.to_owned(),
        }
    };
    words.split(' ').map(one).collect::<Vec<_>>().join(" ")
}
