//! Rava: the web interface (docs/rava.md). [`Rava::respond`] turns a request's path into a page and touches no
//! socket, so tests read the pages without one; [`serve`] puts it on a loopback port.

mod account;
mod book;
mod grid;
mod journal;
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
    shelf: Mutex<Shelf>,
    /// The language of every page; without one, each request's `Accept-Language` decides.
    lang: Option<Lang>,
    /// The day relative periods (`month-1`) are taken around.
    today: Box<dyn Fn() -> Date + Send + Sync>,
}

pub struct Response {
    pub status: u16,
    pub content_type: &'static str,
    pub body: Vec<u8>,
    /// Where a redirect goes.
    pub location: Option<&'static str>,
    /// How the browser takes it: a file to keep or to show, with its name.
    pub disposition: Option<String>,
}

impl Response {
    fn new(status: u16, content_type: &'static str, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            content_type,
            body: body.into(),
            location: None,
            disposition: None,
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
    /// `ledger` is an absolute path.
    pub fn new(
        ledger: &str,
        lang: Option<Lang>,
        today: impl Fn() -> Date + Send + Sync + 'static,
    ) -> Self {
        Self {
            shelf: Mutex::new(Shelf::new(ledger)),
            lang,
            today: Box::new(today),
        }
    }

    /// The answer to a GET of `target` (a path and its query).
    pub fn respond(&self, target: &str, accept_language: &str) -> Response {
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        match path {
            "/" => {
                return Response {
                    location: Some("/income-statement/"),
                    ..Response::text(302, "")
                };
            }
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
        let Some(place) = page::Place::at(path) else {
            return Response::text(404, "Not found");
        };
        let lang = self
            .lang
            .unwrap_or_else(|| words::accepted(accept_language));
        // a bug in one page mustn't take the server down with it
        std::panic::catch_unwind(AssertUnwindSafe(|| {
            let book = Arc::clone(lock(&self.shelf).current());
            page::render(&book, &place, query, lang, (self.today)())
        }))
        .unwrap_or_else(|_| Response::text(500, "Internal error"))
    }
}
