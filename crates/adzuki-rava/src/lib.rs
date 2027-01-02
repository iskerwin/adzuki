//! Rava: the web interface (docs/rava.md). [`Rava::respond`] turns a request's path into a page and touches no
//! socket, so tests read the pages without one; [`serve`] puts it on a loopback port.

mod account;
mod accounts;
mod again;
pub mod api;
mod bin;
mod book;
mod dues;
mod edit;
mod editor;
mod finding;
mod forms;
mod grid;
mod history;
mod icons;
mod import;
mod journal;
mod links;
mod lists;
mod map;
pub mod mcp;
mod money;
mod overview;
mod page;
mod papers;
mod pay;
mod plan;
mod queries;
mod quick;
mod rename;
mod server;
mod shared;
pub mod sheet;
mod subs;
mod sync;
pub mod url;
mod words;

use adzuki_report::prices::Prices;
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex};

use adzuki_core::Date;
use adzuki_diag::Lang;
use adzuki_papers::Cache;

use adzuki_engine::EntryId;
use serde_json::json;

use crate::book::{Book, Shelf, lock};
use crate::edit::Desk;
use crate::editor::Editor;
pub use crate::server::{Server, bind};
use crate::sheet::Sheet;

/// A price found: a plain number, and the day it is of.
pub struct Quote {
    pub base: String,
    pub quote: String,
    pub price: String,
    pub date: Date,
}

/// The latest prices of commodities in currencies: those found, and what went wrong with others.
pub type Quotes = Box<
    dyn Fn(&[Arc<adzuki_core::data::Directive>], &[(String, String)]) -> (Vec<Quote>, Vec<String>)
        + Send
        + Sync,
>;

/// A pair's days, each with its first, highest, lowest and last price; or why there are none.
pub type Candles = Box<
    dyn Fn(
            &[Arc<adzuki_core::data::Directive>],
            &(String, String),
        ) -> Result<Vec<(String, [f64; 4])>, String>
        + Send
        + Sync,
>;

pub struct Rava {
    ledgers: Vec<Ledger>,
    /// The language of every page; without one, each request's `Accept-Language` decides.
    lang: Option<Lang>,
    /// The day relative periods (`month-1`) are taken around.
    today: Box<dyn Fn() -> Date + Send + Sync>,
    /// What a request that writes has to bring: only a page of this server has it.
    token: String,
    /// What a program that writes through the API has to bring; without one, none can.
    api_token: Option<String>,
    /// Where the documents' texts are kept.
    cache: Option<Cache>,
    /// Where documents taken away are kept for a while.
    bin: Option<bin::Bin>,
    /// Who is asked for prices; in a browser nobody can be.
    quotes: Option<Quotes>,
    candles: Option<Candles>,
    /// In a browser, how many files are changed and only there.
    kept: Option<usize>,
    /// In a browser, whether they are to be committed to a repository on GitHub.
    github: bool,
}

struct Ledger {
    /// Its file's name.
    name: String,
    /// What its pages' addresses begin with: nothing when it is the only one.
    base: String,
    shelf: Mutex<Shelf>,
    editor: Editor,
    /// The last change written, to be taken back.
    written: Mutex<Option<edit::Written>>,
}

/// How a request wants its page: the language, and whether amounts are shown.
#[derive(Clone, Copy, Default)]
pub struct Wish<'a> {
    /// The one chosen on the options page: before `--lang` and what the ledger says.
    pub chosen: Option<Lang>,
    /// Its `Accept-Language`.
    pub accepts: &'a str,
    /// Whether its pages are to be without amounts.
    pub veiled: bool,
}

impl<'a> From<&'a str> for Wish<'a> {
    fn from(accepts: &'a str) -> Self {
        Self {
            accepts,
            ..Self::default()
        }
    }
}

impl<'a> Wish<'a> {
    /// `cookies` are the request's, where a choice is kept.
    pub fn new(cookies: &str, accepts: &'a str) -> Self {
        let mut each = cookies.split(';').map(str::trim);
        let veiled = each.clone().any(|c| c == "rava-veil=on");
        let kept = each.find_map(|c| c.strip_prefix("rava-language="));
        Self {
            veiled,
            ..Self::of(kept.unwrap_or(""), accepts)
        }
    }

    /// `chosen` is `zh`, `en` or anything else for none.
    pub fn of(chosen: &str, accepts: &'a str) -> Self {
        Self {
            chosen: words::named(chosen),
            accepts,
            veiled: false,
        }
    }
}

/// Keeps a choice in the browser, for every ledger: the language, which `auto` forgets, or that amounts are hidden.
fn choose(what: &str, v: &serde_json::Value) -> Response {
    let choice = match v[what].as_str() {
        Some("on") if what == "veil" => {
            "rava-veil=on; Path=/; Max-Age=31536000; SameSite=Strict; HttpOnly"
        }
        Some("off") if what == "veil" => "rava-veil=; Path=/; Max-Age=0; SameSite=Strict; HttpOnly",
        _ if what == "veil" => return Response::text(400, "Neither on nor off"),
        Some("zh") => "rava-language=zh; Path=/; Max-Age=31536000; SameSite=Strict; HttpOnly",
        Some("en") => "rava-language=en; Path=/; Max-Age=31536000; SameSite=Strict; HttpOnly",
        Some("auto") => "rava-language=; Path=/; Max-Age=0; SameSite=Strict; HttpOnly",
        _ => return Response::text(400, "Not a language"),
    };
    Response {
        choice: Some(choice),
        ..Response::new(200, "application/json", "{}")
    }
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
    /// The language chosen for later pages, for the browser to keep.
    pub choice: Option<&'static str>,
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
            choice: None,
        }
    }

    /// What every answer says to the browser, besides its length.
    pub fn headers(&self) -> Vec<(&'static str, &str)> {
        let policy = if self.framed && self.content_type == "text/html; charset=utf-8" {
            // Only the floating entry form can be embedded by another ledger page.
            "default-src 'none'; style-src 'self'; font-src 'self'; script-src 'self'; connect-src 'self'; img-src 'self'; \
             form-action 'self'; base-uri 'none'; frame-ancestors 'self'"
        } else if self.framed {
            // a document, which a page of ours shows beside its list
            "default-src 'none'; img-src 'self'; object-src 'self'; style-src 'unsafe-inline'; \
             base-uri 'none'; form-action 'none'; frame-ancestors 'self'"
        } else {
            "default-src 'none'; style-src 'self'; font-src 'self'; script-src 'self'; connect-src 'self'; frame-src 'self'; img-src 'self'; \
             form-action 'self'; base-uri 'none'; frame-ancestors 'none'"
        };
        // Only the bundled, versioned fonts are reusable across ledger pages.
        let cache = match self.content_type {
            "font/woff2" | "font/ttf" if self.disposition.is_none() => {
                "private, max-age=31536000, immutable"
            }
            _ => "no-store",
        };
        let mut all = vec![
            ("Content-Type", self.content_type),
            ("Cache-Control", cache),
            ("X-Content-Type-Options", "nosniff"),
            ("Referrer-Policy", "no-referrer"),
            ("Content-Security-Policy", policy),
        ];
        all.extend(self.location.as_deref().map(|l| ("Location", l)));
        all.extend(self.choice.map(|c| ("Set-Cookie", c)));
        let disposition = self.disposition.as_deref();
        all.extend(disposition.map(|d| ("Content-Disposition", d)));
        // a line break in a value would begin a header of its own
        all.retain(|(_, v)| !v.contains(|c: char| c.is_control()));
        all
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

    /// A document as pictures, to print: how many they are (`0`), or one of them.
    fn pictured(path: &str, page: &str) -> Self {
        let done = match page.parse() {
            Ok(0) => adzuki_papers::pages(path).map(|n| Self::text(200, &n.to_string())),
            Ok(n) => adzuki_papers::page(path, n).map(|b| Self::new(200, "image/jpeg", b)),
            Err(_) => return Self::text(400, "Not a page"),
        };
        done.unwrap_or_else(|e| Self::text(415, &e.to_string()))
    }

    fn text(status: u16, body: &str) -> Self {
        Self::new(status, "text/plain; charset=utf-8", body)
    }
}

/// Compared without telling by the time taken how much of it was right.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |x, (a, b)| x | (a ^ b)) == 0
}

/// Unguessable: from the system's random source, which this can't do without.
fn token() -> String {
    let mut bytes = [0_u8; 16];
    getrandom::fill(&mut bytes).expect("the system gives random bytes");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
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
                editor: Editor::default(),
                written: Mutex::default(),
            });
        }
        Self {
            ledgers: all,
            lang,
            today: Box::new(today),
            token: token(),
            quotes: None,
            candles: None,
            kept: None,
            github: false,
            api_token: None,
            cache: Cache::user(),
            bin: bin::Bin::user(),
        }
    }

    /// Asks `quotes` for prices when the prices page is told to.
    pub fn with_quotes(mut self, quotes: Quotes) -> Self {
        self.quotes = Some(quotes);
        self
    }

    /// Asks `candles` for a pair's days when its chart is told to.
    pub fn with_candles(mut self, candles: Candles) -> Self {
        self.candles = Some(candles);
        self
    }

    /// The days of a pair the prices page lists. Nothing is written.
    fn candles(&self, book: &Book, v: &serde_json::Value) -> edit::Done {
        let ask = self.candles.as_ref().ok_or(edit::No::NotThere)?;
        let text = |k: &str| v[k].as_str().unwrap_or("").to_owned();
        let pair = (text("base"), text("quote"));
        let prices = Prices::new(book.ledger.directives.iter().map(|d| &**d));
        let listed = prices.pairs(&book.operating_currencies);
        let known = listed.contains(&(&*pair.0, &*pair.1));
        if !known {
            return Err(edit::No::NotThere);
        }
        let days = ask(&book.ledger.directives, &pair).map_err(edit::No::Wrong)?;
        Ok(json!({ "days": days }))
    }

    /// Prices for what the prices page lists. Nothing is written: they go in the page's fields.
    fn quotes(&self, book: &Book) -> edit::Done {
        let ask = self.quotes.as_ref().ok_or(edit::No::NotThere)?;
        let pairs = adzuki_view::lists::pairs(&book.ledger, &book.facts)
            .into_iter()
            .map(|p| (p.base, p.quote));
        let (found, errors) = ask(&book.ledger.directives, &pairs.collect::<Vec<_>>());
        let found = found.into_iter();
        let found = found.map(|q| {
            json!({"base": q.base, "quote": q.quote, "price": q.price, "date": q.date.to_string()})
        });
        Ok(json!({"prices": found.collect::<Vec<_>>(), "errors": errors}))
    }

    /// Keeps the documents taken away in `dir` instead of where the user's are.
    pub fn with_data(mut self, dir: &std::path::Path) -> Self {
        self.bin = Some(bin::Bin::at(dir));
        self
    }

    /// Keeps the documents' texts in `dir` instead of the user's cache folder.
    pub fn with_cache(mut self, dir: &std::path::Path) -> Self {
        self.cache = Some(Cache::at(dir));
        self
    }

    /// The answer to a GET of `target` (a path and its query).
    pub fn respond<'a>(&self, target: &str, wish: impl Into<Wish<'a>>) -> Response {
        let wish = wish.into();
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        match path {
            "/static/inter.woff2" => {
                return Response::new(
                    200,
                    "font/woff2",
                    include_bytes!("../static/inter.woff2").as_slice(),
                );
            }
            "/static/han.ttf" => {
                return Response::new(
                    200,
                    "font/ttf",
                    include_bytes!("../static/han.ttf").as_slice(),
                );
            }
            "/static/fonts-LICENSE" => {
                return Response::new(
                    200,
                    "text/plain; charset=utf-8",
                    include_str!("../static/fonts-LICENSE"),
                );
            }
            "/static/design.css" => {
                return Response::new(
                    200,
                    "text/css; charset=utf-8",
                    include_str!("../static/design.css"),
                );
            }
            "/static/controls.js" => {
                return Response::new(
                    200,
                    "text/javascript; charset=utf-8",
                    include_str!("../static/controls.js"),
                );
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
            "/static/card.js" => {
                return Response::new(
                    200,
                    "text/javascript; charset=utf-8",
                    include_str!("../static/card.js"),
                );
            }
            "/static/card.css" => {
                return Response::new(
                    200,
                    "text/css; charset=utf-8",
                    include_str!("../static/card.css"),
                );
            }
            "/static/edit.js" => {
                return Response::new(
                    200,
                    "text/javascript; charset=utf-8",
                    include_str!("../static/edit.js"),
                );
            }
            _ => {}
        }
        let found = self.ledger_at(path);
        let (ledger, path) = match (found, self.ledgers.first()) {
            (Some(f), _) => f,
            (None, Some(first)) if path == "/" => (first, path),
            _ => return Response::text(404, "Not found"),
        };
        // a bug in one page mustn't take the server down with it
        std::panic::catch_unwind(AssertUnwindSafe(|| self.answer(ledger, path, query, wish)))
            .unwrap_or_else(|_| Response::text(500, "Internal error"))
    }

    /// The ledger an address is of, and the rest of it.
    fn ledger_at<'a>(&self, path: &'a str) -> Option<(&Ledger, &'a str)> {
        self.ledgers.iter().find_map(|l| {
            let rest = path.strip_prefix(&*l.base)?;
            rest.starts_with('/').then_some((l, rest))
        })
    }

    fn lang_of(&self, book: &Book, wish: Wish) -> Lang {
        let said = book.fava.language.as_deref().and_then(words::named);
        let lang = wish.chosen.or(self.lang).or(said);
        lang.unwrap_or_else(|| words::accepted(wish.accepts))
    }

    /// Goes on from an earlier run, whose pages may still be open: its token, and its last version of the first
    /// ledger. `kept` files are changed and only here, in a browser, whose page `/open/` gives them.
    pub fn resume(mut self, token: String, version: usize, kept: usize) -> Self {
        self.token = token;
        self.kept = Some(kept);
        if let Some(l) = self.ledgers.first() {
            lock(&l.shelf).after(version);
        }
        self
    }

    /// What the run before this one of the same ledger wrote can still be undone.
    pub fn after(self, before: &Self) -> Self {
        if self.token == before.token {
            for (l, old) in self.ledgers.iter().zip(&before.ledgers) {
                *lock(&l.written) = lock(&old.written).take();
            }
        }
        self
    }

    /// The ledger came from GitHub, where `/open/` commits it.
    pub fn from_github(mut self) -> Self {
        self.github = true;
        self
    }

    /// How many files are changed and only here now.
    pub fn keep(&mut self, files: usize) {
        self.kept = Some(files);
    }

    /// Lets programs with this token write through the API.
    pub fn with_api_token(mut self, token: String) -> Self {
        self.api_token = Some(token);
        self
    }

    /// Does an API operation on the `nth` ledger.
    pub fn call(&self, nth: usize, op: &api::Operation, v: &serde_json::Value) -> api::Answered {
        self.call_in(Lang::En, nth, op, v)
    }

    /// The same, with what is wrong said in `lang`.
    pub fn call_in(
        &self,
        lang: Lang,
        nth: usize,
        op: &api::Operation,
        v: &serde_json::Value,
    ) -> api::Answered {
        let failed = |status, why: &str| api::Answered {
            status,
            json: json!({ "error": why }).to_string(),
        };
        let Some(ledger) = self.ledgers.get(nth) else {
            return failed(404, "there is no such ledger");
        };
        let desk = Desk {
            ledger,
            lang,
            today: (self.today)(),
            asks: false,
        };
        std::panic::catch_unwind(AssertUnwindSafe(|| api::call(&desk, op, v)))
            .unwrap_or_else(|_| failed(500, "a bug in adzuki"))
    }

    /// A page of the `nth` ledger without its HTML: `target` is its address, as a sheet's own links have it.
    pub fn sheet(&self, nth: usize, target: &str, lang: Lang) -> Option<Sheet> {
        let ledger = self.ledgers.get(nth)?;
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let place = page::Place::at(path.strip_prefix(&*ledger.base)?)?;
        let book = self.book(nth)?;
        let tray = sheet::Tray::default();
        let site = page::Site {
            veiled: false,
            tray: Some(&tray),
            base: &ledger.base,
            others: Vec::new(),
            version: 0,
            token: "",
            chosen: None,
            kept: None,
            quotes: false,
            github: false,
            cache: None,
            bin: None,
        };
        page::render(&book, &place, query, lang, (self.today)(), site);
        tray.into_inner()
    }

    fn book(&self, nth: usize) -> Option<Arc<Book>> {
        Some(Arc::clone(lock(&self.ledgers.get(nth)?.shelf).current()))
    }

    /// The text of an entry, and what stands for it in a change (`was`).
    pub fn source(&self, nth: usize, id: u64) -> Option<(String, String)> {
        let book = self.book(nth)?;
        let (_, _, _, text) = edit::entry_source(&book, EntryId(id))?;
        let was = edit::mark(&text);
        Some((text, was))
    }

    /// A number that changes when the `nth` ledger does.
    pub fn version(&self, nth: usize) -> usize {
        (self.ledgers.get(nth)).map_or(0, |l| lock(&l.shelf).version())
    }

    /// The accounts of the `nth` ledger that are open, by name.
    pub fn accounts(&self, nth: usize) -> Vec<String> {
        self.book(nth).map_or_else(Vec::new, |b| {
            let open = b.accounts.iter().filter(|a| !b.closed.contains_key(*a));
            open.cloned().collect()
        })
    }

    /// What was last noted of a payee: a transaction to begin from, as JSON.
    pub fn last_of(&self, nth: usize, payee: &str) -> Option<serde_json::Value> {
        let ledger = self.ledgers.get(nth)?;
        let desk = Desk {
            ledger,
            lang: Lang::En,
            today: (self.today)(),
            asks: false,
        };
        Some(desk.last_of(payee))
    }

    /// The language given, or else the one the ledger asks for.
    pub fn lang(&self, nth: usize) -> Option<Lang> {
        let said = self
            .book(nth)?
            .fava
            .language
            .as_deref()
            .and_then(words::named);
        self.lang.or(said)
    }

    /// Whether `target` is of the API.
    pub fn api_path(&self, target: &str) -> bool {
        let rest = |l: &Ledger| Some(target.strip_prefix(&*l.base)?.starts_with(api::PATH));
        self.ledgers.iter().any(|l| rest(l) == Some(true))
    }

    /// The answer to a request of the API, or `None` when `target` isn't of it. `bearer` is the token it came with.
    pub fn api(&self, method: &str, target: &str, bearer: &str, body: &[u8]) -> Option<Response> {
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let (nth, name) = self.ledgers.iter().enumerate().find_map(|(i, l)| {
            let name = path.strip_prefix(&*l.base)?.strip_prefix(api::PATH)?;
            Some((i, name))
        })?;
        let no = |status, why: &str| {
            let body = json!({ "error": why }).to_string();
            Some(Response::new(status, "application/json", body))
        };
        // `report/NAME` is `report` with its name
        let (name, report) = match name.split_once('/') {
            Some(("report", r)) => ("report", Some(r)),
            _ => (name, None),
        };
        let Some(op) = api::find(name) else {
            return no(404, "there is no such operation");
        };
        let given = match (op.writes, method) {
            (false, "GET" | "HEAD") => api::from_query(op, query),
            (true, "POST") => {
                let right = |t: &String| same(t.as_bytes(), bearer.as_bytes());
                if !self.api_token.as_ref().is_some_and(right) {
                    let why =
                        "writing needs the token in ADZUKI_API_TOKEN of the server (docs/api.md)";
                    return no(403, why);
                }
                if !query.is_empty() {
                    return no(400, "the arguments go in the body");
                }
                serde_json::from_slice(body).map_err(|_| "the body is not JSON".to_owned())
            }
            _ => return no(405, if op.writes { "POST it" } else { "GET it" }),
        };
        let mut given = match given {
            Ok(v) => v,
            Err(e) => return no(400, &e),
        };
        if let Some(r) = report {
            given["name"] = r.into();
        }
        let a = self.call(nth, op, &given);
        Some(Response::new(a.status, "application/json", a.json))
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    /// The answer to a POST: the only requests that write, each with the server's token.
    pub fn post<'a>(
        &self,
        target: &str,
        token: &str,
        body: &[u8],
        wish: impl Into<Wish<'a>>,
    ) -> Response {
        let wish = wish.into();
        if token != self.token {
            return Response::text(403, "This page is of another run of Rava: load it again");
        }
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let Some((ledger, path)) = self.ledger_at(path) else {
            return Response::text(404, "Not found");
        };
        std::panic::catch_unwind(AssertUnwindSafe(|| {
            let (book, version, root) = {
                let mut shelf = lock(&ledger.shelf);
                let book = Arc::clone(shelf.current());
                (book, shelf.version(), shelf.root().to_owned())
            };
            let lang = self.lang_of(&book, wish);
            let desk = Desk {
                ledger,
                lang,
                today: (self.today)(),
                asks: true,
            };
            let w = words::of(lang);
            match path {
                "/edit/document" => return edit::reply(desk.upload(query, body), w),
                "/edit/statement" => return edit::reply(desk.upload_statement(query, body), w),
                _ => {}
            }
            let Ok(v) = serde_json::from_slice(body) else {
                return Response::text(400, "Not JSON");
            };
            if path == "/edit/language" {
                return choose("language", &v);
            }
            if path == "/edit/veil" {
                return choose("veil", &v);
            }
            let done = match path {
                "/edit/entry" => desk.change_entry(&v),
                "/edit/delete" => desk.delete_entry(&v),
                "/edit/add" => desk.add(&v),
                "/edit/import" => desk.import(&v),
                "/edit/importer" => desk.importer(&v),
                "/edit/source" => desk.save_source(&v),
                "/edit/others" => desk.save_others(&v),
                "/edit/move" => desk.move_document(&v),
                "/edit/link" => desk.link_document(&v),
                "/edit/unlink" => desk.unlink_document(&v),
                "/edit/discard" => desk.discard_document(self.bin.as_ref(), &v),
                "/edit/restore" => desk.restore_document(self.bin.as_ref(), &v),
                "/edit/sync" => desk.sync(&v),
                "/edit/batch" => desk.batch(&v),
                "/edit/claim" => desk.claim(&v),
                "/edit/loan" => desk.loan(&v),
                "/edit/wages" => desk.wages(&v),
                "/edit/payslip" => desk.payslip(&v),
                "/edit/order" => desk.order(&v),
                "/edit/undo" => desk.undo(&v),
                "/edit/settings" => desk.settings(&v),
                "/edit/account" => desk.account(&v),
                "/edit/subscription" => desk.subscription(&v),
                "/edit/budget" => desk.budget(&v),
                "/edit/check" => desk.check(&v),
                "/edit/card" => desk.card(&v),
                "/edit/prices" => desk.prices(&v),
                "/edit/quotes" => self.quotes(&book),
                "/edit/candles" => self.candles(&book, &v),
                "/edit/read" => {
                    papers::read(&book, self.cache.as_ref(), &v).map_err(edit::No::Wrong)
                }
                "/edit/ask" => {
                    let answer = ledger.editor.ask(&book, &root, version, lang, &v);
                    answer.ok_or(edit::No::NotThere)
                }
                _ => return Response::text(404, "Not found"),
            };
            edit::reply(done, w)
        }))
        .unwrap_or_else(|_| Response::text(500, "Internal error"))
    }

    fn answer(&self, ledger: &Ledger, path: &str, query: &str, wish: Wish) -> Response {
        if path == "/version" {
            return Response::text(200, &lock(&ledger.shelf).version().to_string());
        }
        let (book, version, root) = {
            let mut shelf = lock(&ledger.shelf);
            (
                Arc::clone(shelf.current()),
                shelf.version(),
                shelf.root().to_owned(),
            )
        };
        if path == "/" {
            let page = book.fava.default_page.as_deref().and_then(links::page);
            let page = page.unwrap_or_else(|| "/overview/".to_owned());
            return Response {
                location: Some(format!("{}{page}", ledger.base)),
                ..Response::text(302, "")
            };
        }
        let desk = |lang| Desk {
            ledger,
            lang,
            today: (self.today)(),
            asks: false,
        };
        let w = |lang| words::of(lang);
        let lang = self.lang_of(&book, wish);
        match path {
            history::BACKUP => return history::download(&book, (self.today)()),
            "/source" => {
                let file = url::get(query, "file");
                return edit::reply(desk(lang).read_source(&file), w(lang));
            }
            "/last" => {
                let (kind, payee) = (url::get(query, "kind"), url::get(query, "payee"));
                let last = if kind.is_empty() {
                    let mut last = desk(lang).last_of(&payee);
                    if wish.veiled {
                        for p in last["postings"].as_array_mut().into_iter().flatten() {
                            p["amount"] = "".into();
                        }
                    }
                    last
                } else {
                    quick::last(&book, &kind, &payee, &url::get(query, "narration"))
                };
                return edit::reply(Ok(last), w(lang));
            }
            "/sum" => {
                let is = quick::sum(&book, &url::get(query, "of"), &url::get(query, "in"));
                return edit::reply(Ok(json!({ "is": is })), w(lang));
            }
            "/like" => {
                let id = url::get(query, "id").parse().ok().map(EntryId);
                let refund = url::get(query, "refund") == "1";
                let draft = id.and_then(|id| again::draft(&book, id, refund, w(lang)));
                return edit::reply(draft.ok_or(edit::No::NotThere), w(lang));
            }
            "/was" => {
                let id = url::get(query, "id").parse().ok().map(EntryId);
                let found = id.and_then(|id| edit::entry_source(&book, id));
                let was = found.map(|(_, _, _, text)| json!({"was": edit::mark(&text)}));
                return edit::reply(was.ok_or(edit::No::NotThere), w(lang));
            }
            _ => {}
        }
        let Some(place) = page::Place::at(path) else {
            return Response::text(404, "Not found");
        };
        let others = self.ledgers.iter().filter(|l| l.base != ledger.base);
        let site = page::Site {
            tray: None,
            base: &ledger.base,
            others: others
                .map(|l| (l.name.clone(), format!("{}/", l.base)))
                .collect(),
            version,
            token: &self.token,
            chosen: wish.chosen,
            veiled: wish.veiled,
            kept: self.kept,
            quotes: self.quotes.is_some(),
            github: self.github,
            cache: self.cache.as_ref(),
            bin: self.bin.as_ref().map(|b| (b, root)),
        };
        page::render(&book, &place, query, lang, (self.today)(), site)
    }
}
