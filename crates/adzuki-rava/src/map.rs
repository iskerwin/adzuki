//! A statement no importer takes: its columns settled on the page, and the importer that makes written to the TOML file
//! (docs/import.md).

use adzuki_core::data::{Directive, Kind};
use adzuki_core::path;
use adzuki_engine::write::{self, Write};
use adzuki_import::map::{Mapping, Role, Sheet, formats, like, way};
use adzuki_import::{Config, run, xlsx};
use askama::Template;
use serde_json::{Value, json};

use crate::Response;
use crate::book::Book;
use crate::edit::{Desk, Done, No, failed, mark, short, text};
use crate::import::{Proposed, config_path, files, from_ledger, proposed};
use crate::page::{Ask, Shell, html};
use crate::url;
use crate::words::Words;

/// Rows shown of the file, and entries of what they become.
const SHOWN: usize = 6;

pub fn mappable(file: &str) -> bool {
    let end = file.rsplit('.').next().unwrap_or("").to_lowercase();
    ["csv", "tsv", "txt", "xlsx", "xls"].contains(&end.as_str())
}

struct Column {
    name: String,
    role: &'static str,
}

struct Word {
    text: String,
    way: &'static str,
}

#[derive(Template)]
#[template(path = "map.html")]
struct Page<'a> {
    w: &'a Words,
    shell: Shell<'a>,
    file: String,
    name: String,
    /// Why it can't be read, or not saved yet.
    problem: Option<String>,
    roles: Vec<(&'static str, &'static str)>,
    header: usize,
    columns: Vec<Column>,
    rows: Vec<Vec<String>>,
    /// A day as the file has it, and the ways it can be read with the day each gives.
    day: String,
    dates: Vec<(String, String)>,
    date: String,
    words: Vec<Word>,
    /// The column those are of.
    ways: String,
    account: String,
    currency: String,
    given: String,
    like: String,
    entries: Vec<Proposed>,
    count: String,
    ready: bool,
    was: String,
}

/// What the page asks for, and what the file says where it doesn't.
struct Settled {
    sheet: Sheet,
    header: usize,
    roles: Vec<Role>,
    dates: Vec<String>,
    words: Vec<Word>,
    ways: String,
    /// The currency typed; without one, the account's or the ledger's.
    given: String,
    mapping: Mapping,
}

fn settle(book: &Book, w: &Words, file: &str, query: &str) -> Result<Settled, String> {
    let get = |k: &str| url::get(query, k).trim().to_owned();
    let bytes = std::fs::read(file).map_err(|e| format!("{}: {e}", short(book, file)))?;
    let header = get("header").parse::<usize>().ok().filter(|n| *n > 0);
    let sheet = Sheet::read(&bytes, header).map_err(|e| {
        if e == xlsx::OLD {
            w.old_workbook
        } else {
            w.no_rows
        }
        .to_owned()
    })?;
    let header = sheet.skip + 1;
    // what was chosen under another header is about other columns
    let chosen = get("of") == header.to_string();
    let mut roles = sheet.roles();
    if chosen {
        for (i, r) in roles.iter_mut().enumerate() {
            *r = Role::named(&get(&format!("c{i}"))).unwrap_or(Role::None);
        }
    }
    let at = |role: Role| roles.iter().position(|r| *r == role);
    let dates = at(Role::Date).map_or_else(Vec::new, |i| formats(sheet.cells(i)));
    let date = Some(get("date")).filter(|d| dates.contains(d));
    let date = date.or(dates.first().cloned()).unwrap_or_default();
    let way_at = at(Role::Direction).map_or(String::new(), |i| i.to_string());
    // the ways chosen for another column's words aren't these
    let same = get("ways") == way_at;
    let words = at(Role::Direction).map_or_else(Vec::new, |i| sheet.words(i));
    let words: Vec<Word> = (words.into_iter().enumerate())
        .map(|(i, text)| {
            let said = get(&format!("w{i}"));
            let guess = way(&text).map_or("", |out| if out { "out" } else { "in" });
            let way = match said.as_str() {
                _ if !same => guess,
                "out" => "out",
                "in" => "in",
                "none" => "",
                _ => guess,
            };
            Word { text, way }
        })
        .collect();
    let of = |way: &str| {
        let all = words.iter().filter(|x| x.way == way);
        all.map(|x| x.text.clone()).collect::<Vec<_>>()
    };
    let account = get("account");
    let given = get("currency");
    let own = currency_of(book, &account);
    let currency = Some(given.clone()).filter(|c| !c.is_empty()).or(own);
    let currency = currency.or(book.operating_currencies.first().cloned());
    let name = file.rsplit('/').next().unwrap_or(file);
    let files = Some(get("files")).filter(|f| !f.is_empty());
    let files = files.unwrap_or_else(|| like(name));
    let named = files.rsplit_once('.').map_or(&*files, |(stem, _)| stem);
    let mapping = Mapping {
        name: named
            .trim_matches(|c: char| !c.is_alphanumeric())
            .to_owned(),
        files,
        account,
        currency: currency.unwrap_or_else(|| "USD".to_owned()),
        roles: roles.clone(),
        date,
        out: of("out"),
        into: of("in"),
    };
    Ok(Settled {
        sheet,
        header,
        roles,
        dates,
        words,
        ways: way_at,
        given,
        mapping,
    })
}

impl Settled {
    /// Whether the columns say enough to read an entry.
    fn enough(&self) -> bool {
        let has = |r: Role| self.roles.contains(&r);
        let one = has(Role::Amount) != (has(Role::Out) || has(Role::In));
        let ways = !has(Role::Direction) || self.words.iter().any(|w| !w.way.is_empty());
        has(Role::Date) && !self.mapping.date.is_empty() && one && ways
    }
}

/// The configuration as it is: its file and its text.
fn configured(book: &Book) -> (String, Option<String>) {
    let file = config_path(book).unwrap_or_else(|| from_ledger(book, "import.toml"));
    let text = std::fs::read_to_string(&file).ok();
    (file, text)
}

/// The configuration with one importer more.
fn with(was: Option<&str>, block: &str) -> String {
    match was.map(str::trim_end) {
        None | Some("") => block.to_owned(),
        Some(was) => format!("{was}\n\n{block}"),
    }
}

/// `file` as the importers would read it, and the entries; or why not.
fn tried(book: &Book, file: &str, s: &Settled) -> Result<Vec<adzuki_import::Extracted>, String> {
    let config = Config::parse(&s.mapping.block(&s.sheet))?;
    let mut only = config;
    // the names it will take say nothing about this one
    for i in &mut only.importers {
        "*".clone_into(&mut i.files);
        if i.account.is_empty() {
            i.account = format!("{}:Import", book.ledger.options.root_names()[0]);
        }
    }
    let p = run::propose(&only, &[file.to_owned()], &book.ledger.directives)?;
    match p.failed.into_iter().next() {
        Some(e) => Err(e.replace(file, &short(book, file))),
        None => Ok(p.statements),
    }
}

pub fn render(book: &Book, w: &Words, shell: Shell, ask: &Ask, query: &str) -> Response {
    let file = url::get(query, "map");
    let name = short(book, &file);
    let known = files(book).contains(&file) && mappable(&file);
    let settled = if known {
        settle(book, w, &file, query)
    } else {
        Err(w.not_there.to_owned())
    };
    let (_, was) = configured(book);
    let roles = vec![
        ("", w.not_used),
        ("date", w.date),
        ("payee", w.payee),
        ("narration", w.narration),
        ("amount", w.amount),
        ("out", w.money_out),
        ("in", w.money_in),
        ("direction", w.direction),
        ("currency", w.currency),
        ("balance", w.balance),
    ];
    let mut page = Page {
        w,
        shell,
        name,
        problem: None,
        roles,
        header: 1,
        columns: Vec::new(),
        rows: Vec::new(),
        day: String::new(),
        dates: Vec::new(),
        date: String::new(),
        words: Vec::new(),
        ways: String::new(),
        account: String::new(),
        currency: String::new(),
        given: String::new(),
        like: String::new(),
        entries: Vec::new(),
        count: String::new(),
        ready: false,
        was: mark(was.as_deref().unwrap_or("")),
        file: file.clone(),
    };
    match settled {
        Err(e) => page.problem = Some(e),
        Ok(s) => {
            let tried = s.enough().then(|| tried(book, &file, &s));
            match tried {
                Some(Ok(all)) => {
                    let all: Vec<_> = all
                        .iter()
                        .flat_map(|x| x.entries.iter().map(move |e| (x, e)))
                        .collect();
                    let is_txn = |d: &Directive| matches!(d.kind, Kind::Transaction { .. });
                    let n = all.iter().filter(|(_, (d, _))| is_txn(d)).count();
                    let passed = s.sheet.rows.len().saturating_sub(n);
                    let count = w.read_rows.replacen("{}", &n.to_string(), 1);
                    page.count = count.replacen("{}", &passed.to_string(), 1);
                    page.entries = (all.iter().take(SHOWN))
                        .map(|(x, (d, dup))| proposed(book, ask, d, dup.as_deref(), &x.account))
                        .collect();
                    page.ready = n > 0 && book.has(&s.mapping.account);
                    if !page.ready {
                        page.problem = Some(w.whose_statement.to_owned());
                    }
                }
                Some(Err(e)) => page.problem = Some(e),
                None => page.problem = Some(w.choose_columns.to_owned()),
            }
            let width = s.sheet.width();
            let dated = |r: &&Vec<String>| r.iter().any(|c| adzuki_import::map::looks_dated(c));
            page.rows = (s.sheet.rows.iter().filter(dated).take(SHOWN))
                .map(|r| {
                    (0..width)
                        .map(|i| r.get(i).cloned().unwrap_or_default())
                        .collect()
                })
                .collect();
            page.columns = (0..width)
                .map(|i| Column {
                    name: s.sheet.names.get(i).cloned().unwrap_or_default(),
                    role: s.roles[i].name(),
                })
                .collect();
            page.header = s.header;
            let at = s.roles.iter().position(|r| *r == Role::Date);
            let days: Vec<&str> = at.map_or_else(Vec::new, |i| s.sheet.cells(i).collect());
            let read = |f: &str, d: &str| adzuki_core::pytime::strptime(d, f);
            // one that isn't the same day every way
            let apart = |d: &&&str| {
                let all: Vec<_> = s.dates.iter().map(|f| read(f, d)).collect();
                all.iter().any(|x| *x != all[0])
            };
            let day = days.iter().take(200).find(apart).or(days.first());
            let day = day.map_or("", |d| *d);
            let is = |f: &String| read(f, day).map_or(String::new(), |d| d.to_string());
            page.dates = s.dates.iter().map(|f| (f.clone(), is(f))).collect();
            day.clone_into(&mut page.day);
            page.date = s.mapping.date;
            page.words = s.words;
            page.ways = s.ways;
            page.account = s.mapping.account;
            page.currency = s.mapping.currency;
            page.given = s.given;
            page.like = s.mapping.files;
        }
    }
    html(200, &page)
}

/// The first currency an account is opened with.
fn currency_of(book: &Book, account: &str) -> Option<String> {
    book.ledger.directives.iter().find_map(|d| match &d.kind {
        Kind::Open {
            account: a,
            currencies,
            ..
        } if a == account => currencies.as_ref()?.first().cloned(),
        _ => None,
    })
}

impl Desk<'_> {
    /// The importer the page settled, after those there are. The ledger says where they are when it didn't yet.
    pub fn importer(&self, v: &Value) -> Done {
        let (book, w) = (self.book(), self.w());
        let query = text(v, "query");
        let file = url::get(query, "map");
        let all = files(&book);
        if !all.contains(&file) || !mappable(&file) {
            return Err(No::NotThere);
        }
        let s = settle(&book, w, &file, query).map_err(No::Wrong)?;
        if !s.enough() {
            return Err(No::Wrong(w.choose_columns.to_owned()));
        }
        if !book.has(&s.mapping.account) {
            return Err(No::Wrong(w.whose_statement.to_owned()));
        }
        tried(&book, &file, &s).map_err(No::Wrong)?;
        let (to, was) = configured(&book);
        if mark(was.as_deref().unwrap_or("")) != text(v, "was") {
            return Err(No::Changed(short(&book, &to)));
        }
        let now = with(was.as_deref(), &s.mapping.block(&s.sheet));
        let config =
            run::parse(&now).map_err(|e| No::Wrong(format!("{}: {e}", short(&book, &to))))?;
        // it takes this file, and none another importer takes
        if config.identify(&file).map_err(No::Wrong)?.is_none() {
            return Err(No::Wrong(format!(
                "{} {}",
                w.names_miss,
                short(&book, &file)
            )));
        }
        for f in &all {
            if config.identify(f).is_err() {
                return Err(No::Wrong(format!("{} {}", w.names_taken, short(&book, f))));
            }
        }
        let new = was.is_none();
        let write = Write {
            path: to.clone(),
            was,
            now,
        };
        write::others(&[write]).map_err(|e| failed(&book, e))?;
        if config_path(&book).is_none() {
            let done = self.set_option("import-config", "import.toml");
            if done.is_err() && new {
                let _ = std::fs::remove_file(&to);
            }
            done?;
        }
        Ok(json!({"version": self.version(), "file": file}))
    }

    /// A `fava-option` written in the ledger's first file.
    pub fn set_option(&self, key: &str, value: &str) -> Done {
        let book = self.book();
        let first = book.ledger.files.first().ok_or(No::NotThere)?;
        let line = format!(
            "{} custom \"fava-option\" \"{key}\" \"{value}\"\n",
            self.today
        );
        let placed = adzuki_edit::intent::place_dated(&first.text, self.today, &line);
        let now = adzuki_edit::apply(&first.text, &placed.edits);
        self.write(&book, vec![(first.path.clone(), now)], Some(false))
    }
}

/// Where statements go in a ledger that names no folder for them.
pub fn first_folder(book: &Book) -> String {
    let top = book.ledger.files.first();
    path::normalize(&path::join(
        top.map_or("", |f| path::dirname(&f.path)),
        FOLDER,
    ))
}

pub const FOLDER: &str = "statements";
