//! The documents page: the files, the words in them, and the entry each belongs to (docs/planning.md). Showing it reads
//! no document: only the texts kept from before, which `/edit/read` adds to.

use std::path::Path;
use std::time::{Duration, Instant};

use adzuki_core::data::Kind;
use adzuki_papers::{Cache, Entries, Facts, Failed, linked, readable, snippet};
use adzuki_report::Filtered;
use askama::Template;
use serde_json::{Value, json};

use crate::Response;
use crate::bin::{Bin, Gone};
use crate::book::Book;
use crate::edit::{entry_source, mark};
use crate::lists::document_href;
use crate::page::{Asked, Rows, Shell, entry_path, html};
use crate::url;
use crate::words::Words;

/// How long one request reads; the page asks again until nothing is left.
const WHILE: Duration = Duration::from_millis(1500);

struct Entry {
    name: String,
    href: Option<String>,
    /// Its number and mark, when it only fits and can be linked.
    offer: Option<(String, String)>,
}

struct Paper {
    file: String,
    /// Whether an entry names it.
    named: bool,
    linked: bool,
    name: String,
    href: String,
    date: String,
    account: String,
    account_title: String,
    account_href: Option<String>,
    marks: String,
    entries: Vec<Entry>,
    said: Option<String>,
}

#[derive(Template)]
#[template(path = "documents.html")]
struct DocumentsPage<'a> {
    w: &'a Words,
    /// Whether texts can be read and kept: in a browser they can't.
    searched: bool,
    shell: Shell<'a>,
    /// The filters, which a search keeps.
    kept: Vec<(&'static str, String)>,
    papers: Vec<Paper>,
    /// Whether one can be taken away and brought back.
    kept_a_while: bool,
    gone: Vec<Gone>,
    asked: String,
    /// How many have text that wasn't read yet.
    unread: usize,
}

pub fn render(
    book: &Book,
    w: &Words,
    shell: Shell,
    status: u16,
    seen: Option<(&Filtered, &Asked)>,
    query: &str,
    (cache, bin): (Option<&Cache>, Option<(&Bin, String)>),
) -> Response {
    let named = crate::bin::named(book);
    let asked_text = url::get(query, "text");
    let words = asked_text.trim();
    let mut papers = Vec::new();
    let mut unread = 0;
    if let Some((f, asked)) = seen {
        let rows = Rows::plain(book, w, asked.ask);
        let all = &book.ledger.directives;
        let own = linked(all);
        let entries = Entries::new(all, &own);
        for d in f.entries.iter().rev() {
            let Kind::Document {
                account,
                filename,
                tags,
                links,
            } = &d.kind
            else {
                continue;
            };
            let text = cache.filter(|_| readable(filename)).and_then(|c| {
                let t = c.get(filename);
                unread += usize::from(t.is_none());
                t
            });
            let text = text.filter(|t| t.by != adzuki_papers::By::Nothing);
            let mut said = None;
            if !words.is_empty() {
                said = text.as_ref().and_then(|t| snippet(&t.text, words));
                if said.is_none() {
                    continue;
                }
            }
            let (found, fits) = match own.get(filename) {
                Some(l) => (l.clone(), false),
                None => {
                    let facts = text.map(|t| Facts::new(&t.text)).unwrap_or_default();
                    let found = entries.of(&facts, account, Some(d.date));
                    (found.into_iter().map(|x| x.entry).collect(), true)
                }
            };
            let name = filename.rsplit('/').next().unwrap_or("");
            let marks = tags.iter().map(|t| format!("#{t}"));
            let marks: Vec<String> = marks.chain(links.iter().map(|l| format!("^{l}"))).collect();
            papers.push(Paper {
                file: filename.clone(),
                named: named.contains(filename),
                linked: !fits,
                name: name.to_owned(),
                href: document_href(&asked.ask.base, filename),
                date: d.date.to_string(),
                account: account.clone(),
                account_title: rows.book.label(account, rows.w).to_owned(),
                account_href: rows.href(account),
                marks: marks.join(" "),
                // several that fit equally: a few to choose from
                entries: (found.iter().take(3))
                    .map(|i| entry(book, *i, fits, asked))
                    .collect(),
                said,
            });
        }
    }
    let kept = [
        ("time", &shell.time),
        ("account", &shell.account),
        ("filter", &shell.filter),
    ];
    let kept = kept.into_iter().filter(|(_, v)| !v.is_empty());
    let page = DocumentsPage {
        w,
        searched: cache.is_some(),
        kept: kept.map(|(k, v)| (k, v.clone())).collect(),
        shell,
        papers,
        kept_a_while: bin.is_some(),
        gone: bin.map_or_else(Vec::new, |(bin, root)| bin.list(&root)),
        asked: asked_text,
        unread,
    };
    html(status, &page)
}

fn entry(book: &Book, i: usize, fits: bool, asked: &Asked) -> Entry {
    let d = &book.ledger.directives[i];
    let id = book.ids[i];
    let title = match &d.kind {
        Kind::Transaction {
            payee, narration, ..
        } => match payee.as_deref() {
            Some(p) if !p.is_empty() => p,
            _ => narration,
        },
        _ => "",
    };
    Entry {
        name: format!("{} {title}", d.date),
        href: id.map(|id| asked.ask.link(&entry_path(id), &[])),
        offer: id.filter(|_| fits).and_then(|id| {
            let (_, _, _, text) = entry_source(book, id)?;
            Some((id.0.to_string(), mark(&text)))
        }),
    }
}

/// Reads documents not read before, from the `from`th of the ledger's on, for a while: at least one, so that asking
/// again from `next` comes to an end. How many are left, and what a missing program kept from being read.
pub fn read(book: &Book, cache: Option<&Cache>, v: &Value) -> Result<Value, String> {
    let cache = cache.ok_or("there is no cache folder: set ADZUKI_CACHE")?;
    let started = Instant::now();
    let from = v["from"].as_u64().map_or(0, |n| n as usize);
    let new = |file: &str| readable(file) && Path::new(file).is_file() && cache.get(file).is_none();
    let mut missing = None;
    let mut next = book.documents.len();
    for (i, (_, file)) in book.documents.iter().enumerate().skip(from) {
        if started.elapsed() > WHILE {
            next = i;
            break;
        }
        if !new(file) {
            continue;
        }
        match cache.read(file) {
            // the others may not need it
            Err(e @ Failed::Missing(_)) => missing = Some(e.to_string()),
            Err(Failed::File(why)) => return Err(why),
            Ok(_) if cache.get(file).is_none() && Path::new(file).is_file() => {
                return Err("the texts can't be kept in the cache folder".to_owned());
            }
            Ok(_) => {}
        }
    }
    let rest = book.documents.iter().skip(next);
    let left = rest.filter(|(_, f)| new(f)).count();
    if left == 0 {
        cache.prune();
    }
    Ok(json!({ "left": left, "next": next, "missing": missing }))
}
