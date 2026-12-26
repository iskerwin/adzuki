//! The pages things are written on: a new entry, one entry with what it did, and a file's source.

use std::collections::HashMap;

use adzuki_core::Date;
use adzuki_core::data::Kind;
use adzuki_diag::doctor;
use adzuki_engine::EntryId;
use askama::Template;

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
    shell: Shell<'a>,
    kinds: [(&'static str, &'static str); 4],
    /// Spent on most lately, and paid from most.
    common: [(&'static str, Vec<(&'a str, &'a str)>); 2],
    income: &'a str,
    today: Date,
    currency: &'a str,
    /// The ones used most come first.
    payees: Vec<&'a str>,
    files: Vec<(&'a str, String)>,
}

fn most(used: HashMap<&str, usize>, n: usize) -> Vec<(&str, &str)> {
    let mut all: Vec<_> = used.into_iter().collect();
    all.sort_by_key(|(a, n)| (std::cmp::Reverse(*n), *a));
    let name = |a| (a, str::split_once(a, ':').map_or(a, |x| x.1));
    all.into_iter().take(n).map(|(a, _)| name(a)).collect()
}

/// The accounts spent on most in the last year, and those paid from most, each with its name below the root.
fn common(book: &Book, today: Date) -> [(&'static str, Vec<(&str, &str)>); 2] {
    let [assets, liabilities, _, _, expenses] = book.ledger.options.root_names();
    let under = |a: &str, root: &str| a.strip_prefix(root).is_some_and(|r| r.starts_with(':'));
    let mut spent: HashMap<&str, usize> = HashMap::new();
    let mut paid: HashMap<&str, usize> = HashMap::new();
    for d in &book.ledger.directives {
        let Kind::Transaction { postings, .. } = &d.kind else {
            continue;
        };
        if today.ordinal() - d.date.ordinal() > 365
            || !postings.iter().any(|p| under(&p.account, expenses))
        {
            continue;
        }
        for p in postings
            .iter()
            .filter(|p| book.accounts.contains(&p.account))
        {
            if under(&p.account, expenses) {
                *spent.entry(&p.account).or_default() += 1;
            } else if under(&p.account, assets) || under(&p.account, liabilities) {
                *paid.entry(&p.account).or_default() += 1;
            }
        }
    }
    [("category", most(spent, 8)), ("from", most(paid, 4))]
}

pub fn add(book: &Book, w: &Words, shell: Shell, today: Date) -> Response {
    let mut used: HashMap<&str, usize> = HashMap::new();
    for d in &book.ledger.directives {
        if let Kind::Transaction { payee: Some(p), .. } = &d.kind {
            *used.entry(p).or_default() += 1;
        }
    }
    let mut payees: Vec<(&str, usize)> = used.into_iter().filter(|(p, _)| !p.is_empty()).collect();
    payees.sort_by_key(|(p, n)| (std::cmp::Reverse(*n), *p));
    html(
        200,
        &Add {
            w,
            shell,
            kinds: [
                ("transaction", w.transaction),
                ("quick", w.quick),
                ("balance", w.k_balance),
                ("note", w.k_note),
            ],
            today,
            common: common(book, today),
            income: book.ledger.options.root_names()[3],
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
            day,
            context: context
                .into_iter()
                .map(|c| {
                    let href = rows.href(&c.account);
                    let account = Text {
                        text: c.account,
                        href,
                    };
                    (account, c.before, c.after)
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
