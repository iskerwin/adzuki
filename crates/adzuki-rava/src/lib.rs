//! Rava: the web interface (docs/rava.md). [`Rava::respond`] turns a request's path into a page and touches no
//! socket, so tests read the pages without one; [`serve`] puts it on a loopback port.

mod account;
mod book;
mod grid;
mod journal;
mod links;
mod lists;
mod money;
mod page;
mod queries;
mod server;
mod url;
mod words;

use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex};

use adzuki_core::Date;
use adzuki_diag::Lang;

use crate::book::{Shelf, lock};
pub use crate::server::{Server, bind};

pub struct Rava {
    ledgers: Vec<Ledger>,
    /// The language of every page; without one, each request's `Accept-Language` decides.
    lang: Option<Lang>,
    /// The day relative periods (`month-1`) are taken around.
    today: Box<dyn Fn() -> Date + Send + Sync>,
}

struct Ledger {
    /// Its file's name.
    name: String,
    /// What its pages' addresses begin with: nothing when it is the only one.
    base: String,
    shelf: Mutex<Shelf>,
}

pub struct Response {
    pub status: u16,
    pub content_type: &'static str,
    pub body: Vec<u8>,
    /// Where a redirect goes.
    pub location: Option<String>,
    /// How the browser takes it: a file to keep or to show, with its name.
    pub disposition: Option<String>,
    /// Whether a page of ours may show it in a frame.
    pub framed: bool,
}

impl Response {
    fn new(status: u16, content_type: &'static str, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            content_type,
            body: body.into(),
            location: None,
            disposition: None,
            framed: false,
        }
    }

    /// A file to keep under `name`.
    fn named(self, name: &str) -> Self {
        Self {
            disposition: Some(format!(
                "attachment; filename*=UTF-8''{}",
                url::encode(name).replace(':', "%3A")
            )),
            ..self
        }
    }

    /// A document. What a browser would run on this address (HTML, SVG) is only given as a file to keep.
    fn document(path: &str) -> Self {
        let Ok(body) = std::fs::read(path) else {
            return Self::text(404, "Not found");
        };
        let name = path.rsplit('/').next().unwrap_or("");
        let kind = name.rsplit_once('.').map_or("", |(_, e)| e);
        let content_type = match &*kind.to_ascii_lowercase() {
            "pdf" => "application/pdf",
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "gif" => "image/gif",
            "webp" => "image/webp",
            "txt" | "csv" | "md" | "bean" | "beancount" => "text/plain; charset=utf-8",
            _ => return Self::new(200, "application/octet-stream", body).named(name),
        };
        let out = Self::new(200, content_type, body).named(name);
        Self {
            framed: true,
            disposition: out
                .disposition
                .map(|d| d.replacen("attachment", "inline", 1)),
            ..out
        }
    }

    fn text(status: u16, body: &str) -> Self {
        Self::new(status, "text/plain; charset=utf-8", body)
    }
}

impl Rava {
    /// `ledgers` are absolute paths, one or more.
    pub fn new(
        ledgers: &[String],
        lang: Option<Lang>,
        today: impl Fn() -> Date + Send + Sync + 'static,
    ) -> Self {
        let mut all: Vec<Ledger> = Vec::new();
        for path in ledgers {
            let file = path.rsplit('/').next().unwrap_or("");
            let name = file.rsplit_once('.').map_or(file, |(n, _)| n);
            // two files of one name are told apart by their folders, or else by a number
            let folder = path.rsplit('/').nth(1).unwrap_or("");
            let taken = |n: &str| all.iter().any(|l| l.name == n);
            let mut name = name.to_owned();
            if taken(&name) {
                name = format!("{folder}/{name}");
            }
            let first = name.clone();
            let mut i = 2;
            while taken(&name) {
                name = format!("{first} {i}");
                i += 1;
            }
            all.push(Ledger {
                base: if ledgers.len() > 1 {
                    format!("/@{}", url::encode(&name))
                } else {
                    String::new()
                },
                name,
                shelf: Mutex::new(Shelf::new(path)),
            });
        }
        Self {
            ledgers: all,
            lang,
            today: Box::new(today),
        }
    }

    /// The answer to a GET of `target` (a path and its query).
    pub fn respond(&self, target: &str, accept_language: &str) -> Response {
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        match path {
            "/static/rava.css" => {
                return Response::new(
                    200,
                    "text/css; charset=utf-8",
                    include_str!("../static/rava.css"),
                );
            }
            "/static/rava.js" => {
                return Response::new(
                    200,
                    "text/javascript; charset=utf-8",
                    include_str!("../static/rava.js"),
                );
            }
            _ => {}
        }
        let found = self.ledgers.iter().find_map(|l| {
            let rest = path.strip_prefix(&*l.base)?;
            rest.starts_with('/').then_some((l, rest))
        });
        let (ledger, path) = match (found, self.ledgers.first()) {
            (Some(f), _) => f,
            (None, Some(first)) if path == "/" => (first, path),
            _ => return Response::text(404, "Not found"),
        };
        // a bug in one page mustn't take the server down with it
        std::panic::catch_unwind(AssertUnwindSafe(|| {
            self.answer(ledger, path, query, accept_language)
        }))
        .unwrap_or_else(|_| Response::text(500, "Internal error"))
    }

    fn answer(&self, ledger: &Ledger, path: &str, query: &str, accept_language: &str) -> Response {
        if path == "/version" {
            return Response::text(200, &lock(&ledger.shelf).version().to_string());
        }
        let (book, version) = {
            let mut shelf = lock(&ledger.shelf);
            (Arc::clone(shelf.current()), shelf.version())
        };
        if path == "/" {
            let page = book.fava.default_page.as_deref().and_then(links::page);
            let page = page.unwrap_or_else(|| "/income-statement/".to_owned());
            return Response {
                location: Some(format!("{}{page}", ledger.base)),
                ..Response::text(302, "")
            };
        }
        let Some(place) = page::Place::at(path) else {
            return Response::text(404, "Not found");
        };
        let said = book.fava.language.as_deref().and_then(words::named);
        let lang = self.lang.or(said);
        let lang = lang.unwrap_or_else(|| words::accepted(accept_language));
        let others = self.ledgers.iter().filter(|l| l.base != ledger.base);
        let site = page::Site {
            base: &ledger.base,
            others: others
                .map(|l| (l.name.clone(), format!("{}/", l.base)))
                .collect(),
            version,
        };
        page::render(&book, &place, query, lang, (self.today)(), site)
    }
}
