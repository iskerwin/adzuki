//! The import page (docs/import.md): the statements in the ledger's `import-dirs`, what they propose, and the entries
//! accepted. The importers are adzuki's own, in the TOML file `import-config` names.

use adzuki_core::data::{Directive, Kind};
use adzuki_core::{Date, FileId, path};
use adzuki_engine::EntryId;
use adzuki_import::Config;
use adzuki_import::run::{self, Proposal, TOO_LARGE};
use adzuki_syntax::{parse, parse_date};
use askama::Template;
use serde_json::Value;

use crate::Response;
use crate::book::Book;
use crate::edit::{Desk, Done, No, accounts_of, plain, short, text};
use crate::journal::{Text, parts};
use crate::page::{Ask, Shell, entry_path, html};
use crate::url;
use crate::words::Words;

pub fn from_ledger(book: &Book, p: &str) -> String {
    let root = book.ledger.files.first();
    let top = root.map_or("", |f| path::dirname(&f.path));
    path::normalize(&path::join(top, p))
}

pub fn folders(book: &Book) -> Vec<String> {
    let dirs = book.fava.import_dirs.iter();
    dirs.map(|d| from_ledger(book, d)).collect()
}

/// The statements there are. Only these are ever read or moved.
pub fn files(book: &Book) -> Vec<String> {
    let mut all = run::walk(&folders(book));
    let hidden = |f: &str| f.split('/').any(|part| part.starts_with('.'));
    let tops = run_tops(book);
    all.retain(|f| {
        let below = tops.iter().find_map(|t| f.strip_prefix(&**t)).unwrap_or(f);
        !hidden(below) && std::fs::metadata(f).is_ok_and(|m| m.is_file() && m.len() <= TOO_LARGE)
    });
    let mut seen = std::collections::HashSet::new();
    all.retain(|f| seen.insert(f.clone()));
    all
}

fn run_tops(book: &Book) -> Vec<String> {
    let real =
        |d: String| std::fs::canonicalize(&d).map_or(d, |r| r.to_string_lossy().into_owned());
    folders(book).into_iter().map(real).collect()
}

/// The importers. A ledger Fava reads too names its Python file there: the TOML one beside it is taken.
pub fn config_path(book: &Book) -> Option<String> {
    let named = book.fava.import_config.as_deref().filter(|c| !c.is_empty());
    let named = from_ledger(book, named?);
    Some(match named.strip_suffix(".py") {
        Some(stem) => format!("{stem}.toml"),
        None => named,
    })
}

fn config(book: &Book, w: &Words) -> Result<Config, String> {
    let toml = config_path(book).ok_or(w.no_importers)?;
    if !std::path::Path::new(&toml).is_file() {
        return Err(format!("{} {}", w.no_toml, short(book, &toml)));
    }
    run::config(&toml)
}

pub struct Statement {
    path: String,
    name: String,
    /// Where it is shown.
    href: String,
    importer: String,
    account: String,
    review: String,
}

pub struct Proposed {
    pub date: String,
    pub what: String,
    pub amount: String,
    /// The accounts besides the statement's; one to be named when there is none.
    pub others: String,
    pub open: bool,
    pub text: String,
    pub rows: usize,
    /// The entry it is a duplicate of.
    pub duplicate: Option<Text>,
}

pub struct Reviewed {
    pub name: String,
    pub entries: Vec<Proposed>,
}

#[derive(Template)]
#[template(path = "import.html")]
struct Page<'a> {
    w: &'a Words,
    shell: Shell<'a>,
    /// Why nothing can be imported.
    problems: Vec<String>,
    statements: Vec<Statement>,
    /// Its name, where it is shown, and where its columns are settled.
    unread: Vec<(String, String, Option<String>)>,
    reviewed: Option<Vec<Reviewed>>,
    all: String,
    joined: usize,
    files: Vec<(&'a str, String)>,
}

pub fn proposed(
    book: &Book,
    ask: &Ask,
    d: &Directive,
    dup: Option<&Directive>,
    own: &str,
) -> Proposed {
    let text = adzuki_edit::print::entry(d, false);
    let (mut what, mut amount, mut others, mut open) = (String::new(), None, String::new(), false);
    match &d.kind {
        Kind::Transaction {
            payee,
            narration,
            postings,
            ..
        } => {
            let said = [payee.as_deref().unwrap_or(""), narration];
            let said: Vec<&str> = said.into_iter().filter(|s| !s.is_empty()).collect();
            what = said.join(" · ");
            let mine = postings.iter().find(|p| p.account == own);
            let mine = mine.or(postings.first());
            amount = mine.and_then(|p| p.units.as_ref()).and_then(parts);
            let rest = postings
                .iter()
                .filter(|p| !mine.is_some_and(|m| std::ptr::eq(m, *p)));
            others = rest.map(|p| &*p.account).collect::<Vec<_>>().join(", ");
            open = postings.len() == 1;
        }
        Kind::Balance { account, .. } => what = account.clone(),
        _ => {}
    }
    if let Kind::Balance { amount: a, .. } = &d.kind {
        amount = parts(a);
    }
    let duplicate = dup.map(|x| {
        let id: Option<EntryId> = book.id(x);
        Text {
            text: format!("{}:{}", short(book, &x.meta.file), x.meta.line),
            href: id.map(|id| ask.link(&entry_path(id), &[])),
        }
    });
    Proposed {
        date: d.date.to_string(),
        what,
        amount: amount.map_or(String::new(), |(n, c)| format!("{n} {c}")),
        others,
        open,
        rows: text.lines().count() + 1,
        text,
        duplicate,
    }
}

pub fn render(book: &Book, w: &Words, shell: Shell, ask: &Ask, query: &str) -> Response {
    if !url::get(query, "map").is_empty() {
        return crate::map::render(book, w, shell, ask, query);
    }
    let mut problems = Vec::new();
    let dirs = folders(book);
    let all = files(book);
    // without any, a statement's columns can be settled here
    let mut config = config(book, w).map_err(|e| problems.push(e)).ok();
    if config_path(book).is_none()
        && (dirs.is_empty() || all.iter().any(|f| crate::map::mappable(f)))
    {
        problems.clear();
        config = Config::parse("").ok();
    }
    let (mut statements, mut unread) = (Vec::new(), Vec::new());
    for f in &all {
        let name = short(book, f);
        let href = ask.link("/document/", &[("name", f)]);
        match config.as_ref().map(|c| c.identify(f)) {
            Some(Ok(Some(i))) => statements.push(Statement {
                review: ask.link("/import/", &[("file", f)]),
                path: f.clone(),
                name,
                href,
                importer: i.name.clone(),
                account: i.account.clone(),
            }),
            Some(Err(e)) => {
                problems.push(e);
                unread.push((name, href, None));
            }
            _ => {
                let map = crate::map::mappable(f).then(|| ask.link("/import/", &[("map", f)]));
                unread.push((name, href, map));
            }
        }
    }
    let asked: Vec<String> = url::all(query)
        .into_iter()
        .filter(|(k, _)| k == "file")
        .map(|(_, v)| v)
        .filter(|f| all.contains(f))
        .collect();
    let mut joined = 0;
    let mut reviewed = None;
    if let Some(c) = config.as_ref().filter(|_| !asked.is_empty()) {
        // what the ledger has decides what is a duplicate
        if !book.ledger.unread.is_empty() {
            problems.push(w.incomplete.to_owned());
        } else {
            match run::propose(c, &asked, &book.ledger.directives) {
                Ok(p) => {
                    let Proposal {
                        statements,
                        failed,
                        joined: n,
                    } = p;
                    joined = n;
                    if failed.is_empty() {
                        let one = |x: &adzuki_import::Extracted| Reviewed {
                            name: short(book, &x.path),
                            entries: x
                                .entries
                                .iter()
                                .map(|(d, dup)| proposed(book, ask, d, dup.as_deref(), &x.account))
                                .collect(),
                        };
                        reviewed = Some(statements.iter().map(one).collect());
                    }
                    problems.extend(failed);
                }
                Err(e) => problems.push(e),
            }
        }
    }
    let every: Vec<(&str, &str)> = statements.iter().map(|s| ("file", &*s.path)).collect();
    let ledger_files = book.ledger.files.iter();
    html(
        200,
        &Page {
            w,
            shell,
            problems,
            all: ask.link("/import/", &every),
            statements,
            unread,
            reviewed,
            joined,
            files: ledger_files
                .map(|f| (&*f.path, short(book, &f.path)))
                .collect(),
        },
    )
}

/// One entry as the page sends it: exactly one, as Beancount reads it.
fn accepted(sent: &str, w: &Words) -> Result<(Date, String, Vec<String>), String> {
    let mut text = plain(sent).trim_matches('\n').to_owned();
    text.push('\n');
    let read = parse(FileId(0), "", &text);
    let mut wrong = read
        .errors
        .iter()
        .filter(|e| !e.message.starts_with("Invalid account name"));
    if let Some(e) = wrong.next() {
        return Err(format!("{}: {}\n{text}", w.not_an_entry, e.message));
    }
    match read.directives.as_slice() {
        [d] if text.starts_with(|c: char| c.is_ascii_digit()) => {
            let accounts = accounts_of(d).into_iter().map(str::to_owned).collect();
            Ok((d.date, text, accounts))
        }
        _ => Err(format!("{}\n{text}", w.not_an_entry)),
    }
}

impl Desk<'_> {
    /// The entries accepted, in the page's order: into the file chosen as `adzuki import --write` puts them there, or
    /// each where a new entry goes.
    pub fn import(&self, v: &Value) -> Done {
        let book = self.book();
        if !book.ledger.unread.is_empty() {
            return Err(No::Wrong(self.w().incomplete.to_owned()));
        }
        let sent = v["entries"].as_array().into_iter().flatten();
        let sent = sent.map(|t| accepted(t.as_str().unwrap_or(""), self.w()));
        let all = sent.collect::<Result<Vec<_>, _>>().map_err(No::Wrong)?;
        if all.is_empty() {
            return Err(No::Wrong(self.w().nothing_chosen.to_owned()));
        }
        let force = v["force"] == true;
        // what was a duplicate is as the ledger was then
        let seen = v["version"].as_str();
        if !force && seen.is_some_and(|s| s != self.version()) {
            return Err(No::Errors(vec![self.w().since_review.to_owned()]));
        }
        let put = self.put(&book, text(v, "file"), &all)?;
        let written: Vec<_> = put
            .iter()
            .map(|p| (short(&book, &p.file), p.entries))
            .collect();
        let new = put.into_iter().map(|p| (p.file, p.now)).collect();
        let mut done = self.write(&book, new, Some(force))?;
        done["written"] = serde_json::json!(written);
        Ok(done)
    }

    /// A statement put in the first of the import folders.
    pub fn upload_statement(&self, query: &str, body: &[u8]) -> Done {
        let book = self.book();
        let top = folders(&book).into_iter().next();
        let name = self.file_name(&url::get(query, "name"))?;
        let Some(top) = top else {
            // the first statement of all: from now on they are looked for there
            let to = format!("{}/{name}", crate::map::first_folder(&book));
            self.create(&book, &to, body)?;
            return self
                .set_option("import-dirs", crate::map::FOLDER)
                .inspect_err(|_| {
                    let _ = std::fs::remove_file(&to);
                });
        };
        self.create(&book, &format!("{top}/{name}"), body)
    }
}

/// The day a statement's name starts with, if it does.
pub fn dated(name: &str) -> Option<&str> {
    name.get(..10).filter(|d| iso_date(d))
}

/// Whether `text` is exactly a real date written as `YYYY-MM-DD`, and
/// nothing else: a date that goes into a file name must not carry a `/`.
pub fn iso_date(text: &str) -> bool {
    let b = text.as_bytes();
    b.len() == 10
        && b.iter().enumerate().all(|(i, c)| {
            if i == 4 || i == 7 {
                *c == b'-'
            } else {
                c.is_ascii_digit()
            }
        })
        && parse_date(text).is_some()
}
