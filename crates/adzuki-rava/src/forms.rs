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
    kinds: [(&'static str, &'static str); 3],
    today: Date,
    currency: &'a str,
    /// The ones used most come first.
    payees: Vec<&'a str>,
    files: Vec<(&'a str, String)>,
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
                ("balance", w.k_balance),
                ("note", w.k_note),
            ],
            today,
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
    journal: String,
    /// Each account's balance before the entry and after it.
    context: Vec<(Text, String, String)>,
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
            history: ask.link("/history/", &[("entry", &id.0.to_string())]),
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
