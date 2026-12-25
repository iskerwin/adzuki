//! What is on the screen, and what the keys do to it.

use std::cell::Cell;
use std::collections::HashSet;
use std::path::PathBuf;

use adzuki_core::Date;
use adzuki_diag::Lang;
use adzuki_rava::sheet::{Line, Sheet};
use adzuki_rava::{Rava, api, url};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde_json::{Value, json};

use crate::draw;
use crate::input::Input;
use crate::words::{self, Words};

const TABS: [&str; 7] = [
    "/income-statement/",
    "/balance-sheet/",
    "/trial-balance/",
    "/journal/",
    "/holdings/",
    "/query/",
    "/errors/",
];
const JOURNAL: usize = 3;
const QUERY: usize = 5;
/// The filters every page keeps.
const KEPT: [&str; 4] = ["time", "account", "filter", "conversion"];

/// A page's address, taken apart.
#[derive(Clone, PartialEq)]
pub struct Address {
    pub path: String,
    params: Vec<(String, String)>,
}

impl Address {
    fn read(s: &str) -> Self {
        let (path, query) = s.split_once('?').unwrap_or((s, ""));
        Self {
            path: path.to_owned(),
            params: url::all(query),
        }
    }

    pub fn get(&self, key: &str) -> &str {
        let found = self.params.iter().find(|(k, _)| k == key);
        found.map_or("", |(_, v)| v)
    }

    fn set(&mut self, key: &str, value: &str) {
        self.params.retain(|(k, _)| k != key);
        self.params.push((key.to_owned(), value.to_owned()));
    }

    fn write(&self) -> String {
        let all: Vec<(&str, &str)> = self.params.iter().map(|(k, v)| (&**k, &**v)).collect();
        format!("{}{}", self.path, url::query(&all))
    }
}

pub struct View {
    pub at: Address,
    pub sheet: Sheet,
    /// The rows opened: their block and key.
    pub open: HashSet<(usize, String)>,
    /// Which of the rows shown is chosen.
    pub pos: usize,
    /// The first line shown.
    pub top: usize,
    /// How far into the chosen row's opened lines the window is, if they are more than fit.
    pub deep: usize,
}

/// A line under the figures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shown {
    Blank,
    /// A block's title and total, or the names of its columns.
    Title(usize),
    Heads(usize),
    Row(usize, usize),
    /// What an opened row shows: which one of its lines.
    More(usize, usize, usize),
}

impl View {
    pub fn line(&self, block: usize, row: usize) -> &Line {
        &self.sheet.blocks[block].rows[row]
    }

    pub fn opened(&self, block: usize, row: usize) -> bool {
        (self.open).contains(&(block, self.line(block, row).key.clone()))
    }

    /// The lines to show, in order. `width` is the window's.
    pub fn shown(&self, width: usize) -> Vec<Shown> {
        let mut out = Vec::new();
        for (b, block) in self.sheet.blocks.iter().enumerate() {
            if b > 0 {
                out.push(Shown::Blank);
            }
            let title = !block.title.is_empty() && !draw::heads_title(block);
            // over the names of the columns, unless it has a total under them; the only list needs none
            let over = block.total.is_empty();
            if title && over && self.sheet.blocks.len() > 1 {
                out.push(Shown::Title(b));
            }
            if draw::has_heads(block) {
                out.push(Shown::Heads(b));
            }
            if title && !over {
                out.push(Shown::Title(b));
            }
            let mut closed = None;
            for (r, line) in block.rows.iter().enumerate() {
                if closed.is_some_and(|d| line.depth > d) {
                    continue;
                }
                closed = None;
                out.push(Shown::Row(b, r));
                let opened = self.opened(b, r);
                if line.parent && !opened {
                    closed = Some(line.depth);
                }
                if opened && !line.parent {
                    let n = draw::more(block, r, width).len();
                    out.extend((0..n).map(|i| Shown::More(b, r, i)));
                }
            }
        }
        out
    }

    /// Where the chosen row is among those lines, and how many it has with what it opened.
    pub fn extent(&self, shown: &[Shown]) -> (usize, usize) {
        let row = |s: &Shown| matches!(s, Shown::Row(..));
        let mut rows = shown.iter().enumerate().filter(|(_, s)| row(s));
        let Some((at, Shown::Row(b, r))) = rows.nth(self.pos) else {
            return (0, 1);
        };
        let depth = self.line(*b, *r).depth;
        let under = shown[at + 1..].iter().take_while(|s| match s {
            Shown::More(..) => true,
            Shown::Row(x, y) => x == b && self.line(*x, *y).depth > depth,
            _ => false,
        });
        (at, 1 + under.count())
    }

    /// The rows among them, which can be chosen.
    pub fn rows(&self, width: usize) -> Vec<(usize, usize)> {
        let rows = self.shown(width).into_iter().filter_map(|s| match s {
            Shown::Row(b, r) => Some((b, r)),
            _ => None,
        });
        rows.collect()
    }
}

/// What a key or the bar below does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Time,
    Period(bool),
    Filter,
    Account,
    Conversion,
    Order,
    Query,
    Add,
    Change,
    Delete,
    Quit,
    // of a review
    Write,
    Force,
    Back,
    Again,
    Drop,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    Time,
    Filter,
    Account,
    Query,
}

/// A new transaction being typed.
pub struct Form {
    /// Date, payee, narration, marks, then an account and an amount for each posting.
    pub fields: Vec<Input>,
    pub on: usize,
    /// The accounts that fit what is typed, and the one chosen.
    pub fits: Vec<String>,
    pub fit: usize,
    pub problem: Option<String>,
}

pub const HEAD: usize = 4;

/// What is to be written, before it is.
pub struct Review {
    pub title: String,
    pub lines: Vec<String>,
    pub errors: Vec<String>,
    pub acts: Vec<Act>,
    pub on: usize,
    /// The first line shown; the drawing holds it to those there are.
    pub top: Cell<usize>,
    pub what: What,
    /// Said over it all: what else to know before it is written.
    pub note: Vec<String>,
}

pub enum What {
    Add(Form),
    Change {
        id: u64,
        was: String,
        before: String,
        file: PathBuf,
    },
    Delete {
        id: u64,
        was: String,
    },
}

pub enum Mode {
    Browse,
    /// The bar below has the keys: which one is chosen.
    Bar(usize),
    Ask(Ask, Input),
    Form(Form),
    Review(Box<Review>),
}

/// What only the terminal's owner can do.
pub enum Outside {
    /// Open a file in the editor, on a line of it.
    Edit(PathBuf, Option<usize>),
}

pub struct App {
    rava: Rava,
    lang: Lang,
    pub w: &'static Words,
    today: Date,
    /// The pages one came through, the present one last.
    pub trail: Vec<View>,
    pub mode: Mode,
    /// Said below until the next key.
    pub said: Option<String>,
    pub size: (u16, u16),
    pub quit: bool,
    pub outside: Option<Outside>,
    /// Something was just written: keys pressed before that was seen are for nothing.
    pub wrote: bool,
    version: usize,
    accounts: Vec<String>,
}

impl App {
    pub fn new(rava: Rava, lang: Lang, today: Date, size: (u16, u16)) -> Self {
        let mut app = Self {
            version: rava.version(0),
            accounts: rava.accounts(0),
            rava,
            lang,
            w: words::of(lang),
            today,
            trail: Vec::new(),
            mode: Mode::Browse,
            said: None,
            size,
            quit: false,
            outside: None,
            wrote: false,
        };
        app.go(Address::read(TABS[0]));
        app
    }

    pub fn view(&self) -> &View {
        self.trail.last().expect("there is always a page")
    }

    fn view_mut(&mut self) -> &mut View {
        self.trail.last_mut().expect("there is always a page")
    }

    pub fn width(&self) -> usize {
        usize::from(self.size.0)
    }

    /// The digit of the page this one was reached from.
    pub fn tab(&self) -> Option<usize> {
        let first = self.trail.first()?;
        TABS.iter().position(|t| *t == first.at.path)
    }

    fn load(&self, at: &Address) -> Sheet {
        self.rava
            .sheet(0, &at.write(), self.lang)
            .unwrap_or_default()
    }

    /// Goes to a page, over the present one.
    fn go(&mut self, at: Address) {
        let sheet = self.load(&at);
        self.trail.push(View {
            at,
            sheet,
            open: HashSet::new(),
            pos: 0,
            top: 0,
            deep: 0,
        });
    }

    fn turn_to(&mut self, n: usize) {
        let mut at = Address::read(TABS[n]);
        for k in KEPT {
            at.set(k, self.view().at.get(k));
        }
        self.trail.clear();
        self.go(at);
    }

    /// The same page with something else asked for.
    fn ask(&mut self, key: &str, value: &str) {
        let v = self.view_mut();
        v.at.set(key, value);
        v.at.set("page", "");
        self.refresh();
    }

    /// Reads the page again, keeping the row chosen.
    fn refresh(&mut self) {
        let width = self.width();
        let chosen = self
            .chosen()
            .map(|(b, r)| (b, self.view().line(b, r).key.clone()));
        let sheet = self.load(&self.view().at);
        let v = self.view_mut();
        v.sheet = sheet;
        let rows = v.rows(width);
        let same =
            |(b, r): &(usize, usize)| chosen.as_ref() == Some(&(*b, v.line(*b, *r).key.clone()));
        let found = rows.iter().position(same);
        v.pos = found.unwrap_or(v.pos).min(rows.len().saturating_sub(1));
    }

    /// Once in a while: whether the ledger changed on disk, and the page with it.
    pub fn tick(&mut self) -> bool {
        let now = self.rava.version(0);
        if now == self.version {
            return false;
        }
        self.reread(now);
        true
    }

    fn reread(&mut self, version: usize) {
        self.version = version;
        self.accounts = self.rava.accounts(0);
        // the entries' numbers are others now; the pages before are read again when they are gone back to
        self.refresh();
    }

    pub fn chosen(&self) -> Option<(usize, usize)> {
        let v = self.trail.last()?;
        v.rows(self.width()).get(v.pos).copied()
    }

    pub fn chosen_line(&self) -> Option<&Line> {
        self.chosen().map(|(b, r)| self.view().line(b, r))
    }

    /// What can be done here, with its key.
    pub fn acts(&self) -> Vec<(&'static str, &'static str, Act)> {
        let (w, v) = (self.w, self.view());
        let mut out = Vec::new();
        if v.sheet.timed {
            out.push(("t", w.time, Act::Time));
            if v.sheet.before.is_some() || v.sheet.after.is_some() {
                out.push(("[", "‹", Act::Period(false)));
                out.push(("]", "›", Act::Period(true)));
            }
        }
        if v.sheet.filtered {
            out.push(("f", w.filter, Act::Filter));
            out.push(("a", w.account, Act::Account));
        }
        if !v.sheet.conversions.is_empty() {
            out.push(("c", w.value, Act::Conversion));
        }
        if self.lists() {
            out.push(("o", w.order, Act::Order));
        }
        if self.tab() == Some(QUERY) {
            out.push(("s", w.query, Act::Query));
        }
        out.push(("n", w.add, Act::Add));
        if let Some(l) = self.chosen_line() {
            if l.entry.is_some() || l.at.is_some() {
                out.push(("e", w.change, Act::Change));
            }
            if l.entry.is_some() {
                out.push(("d", w.delete, Act::Delete));
            }
        }
        out.push(("q", w.quit, Act::Quit));
        out
    }

    /// Whether the page is a journal or has one.
    fn lists(&self) -> bool {
        let path = &self.view().at.path;
        path == TABS[JOURNAL] || path.starts_with("/account/")
    }

    pub fn paste(&mut self, s: &str) {
        self.said = None;
        match &mut self.mode {
            Mode::Ask(_, i) => i.paste(s),
            Mode::Form(f) => {
                f.fields[f.on].paste(s);
                self.fit();
            }
            // nothing else takes text, and it is no command
            _ => {}
        }
    }

    pub fn key(&mut self, k: KeyEvent) {
        self.said = None;
        let control = k.modifiers.contains(KeyModifiers::CONTROL);
        if control && k.code == KeyCode::Char('c') {
            self.quit = true;
            return;
        }
        if control || k.modifiers.contains(KeyModifiers::ALT) {
            return;
        }
        match &self.mode {
            Mode::Browse => self.browse(k.code),
            Mode::Bar(_) => self.bar(k.code),
            Mode::Ask(..) => self.asked(k.code),
            Mode::Form(_) => self.form(k.code),
            Mode::Review(_) => self.review(k.code),
        }
    }

    fn browse(&mut self, k: KeyCode) {
        let (width, height) = (self.width(), draw::room(self));
        let rows = self.view().rows(width).len();
        let last = rows.saturating_sub(1);
        let pos = self.view().pos;
        // an entry longer than the window is read before the next one
        let shown = self.view().shown(width);
        let (at, lines) = self.view().extent(&shown);
        let long = matches!(shown.get(at + 1), Some(Shown::More(..)));
        let deep = self.view().deep;
        match k {
            KeyCode::Down | KeyCode::Char('j') if long && deep + height < lines => {
                self.view_mut().deep += 1;
                return;
            }
            KeyCode::Up | KeyCode::Char('k') if deep > 0 => {
                self.view_mut().deep -= 1;
                return;
            }
            _ => self.view_mut().deep = 0,
        }
        match k {
            KeyCode::Down | KeyCode::Char('j') if pos >= last => self.further(true),
            KeyCode::Up | KeyCode::Char('k') if pos == 0 => self.further(false),
            KeyCode::Down | KeyCode::Char('j') => self.view_mut().pos += 1,
            KeyCode::Up | KeyCode::Char('k') => self.view_mut().pos -= 1,
            KeyCode::PageDown | KeyCode::Char(' ') => {
                self.view_mut().pos = (pos + height).min(last);
            }
            KeyCode::PageUp => self.view_mut().pos = pos.saturating_sub(height),
            KeyCode::Home => self.view_mut().pos = 0,
            KeyCode::End => self.view_mut().pos = last,
            KeyCode::Tab => self.mode = Mode::Bar(0),
            KeyCode::BackTab => self.mode = Mode::Bar(self.acts().len() - 1),
            KeyCode::Char(c @ '1'..='7') => self.turn_to(c as usize - '1' as usize),
            KeyCode::Enter => self.enter(),
            KeyCode::Right | KeyCode::Char('l') => self.unfold(true),
            KeyCode::Left | KeyCode::Char('h') => self.unfold(false),
            KeyCode::Esc if self.trail.len() > 1 => {
                self.trail.pop();
                self.refresh();
            }
            KeyCode::Esc => self.mode = Mode::Bar(0),
            // the brackets a Chinese keyboard gives
            KeyCode::Char('【') => self.act(Act::Period(false)),
            KeyCode::Char('】') => self.act(Act::Period(true)),
            KeyCode::Char(c) => {
                let found = self.acts().into_iter().find(|(key, ..)| key.starts_with(c));
                if let Some((.., act)) = found {
                    self.act(act);
                }
            }
            _ => {}
        }
    }

    /// Past the end of a list that goes on: its next part.
    fn further(&mut self, down: bool) {
        let oldest = self.view().at.get("order") == "asc";
        let Some(block) = self.view().sheet.blocks.last() else {
            return;
        };
        let to = if down == oldest {
            &block.newer
        } else {
            &block.older
        };
        let Some(to) = to.clone() else { return };
        let at = Address::read(&to);
        let sheet = self.load(&at);
        let width = self.width();
        let v = self.view_mut();
        (v.at, v.sheet, v.top) = (at, sheet, 0);
        v.open.clear();
        v.pos = if down {
            0
        } else {
            v.rows(width).len().saturating_sub(1)
        };
    }

    fn enter(&mut self) {
        let Some((b, r)) = self.chosen() else { return };
        let line = self.view().line(b, r);
        if let Some(to) = line.href.clone() {
            let mut at = Address::read(&to);
            if at.path == self.view().at.path && at.path != TABS[QUERY] {
                return;
            }
            at.set("order", self.view().at.get("order"));
            self.go(at);
        } else {
            let opened = self.view().opened(b, r);
            self.unfold(!opened);
        }
    }

    fn unfold(&mut self, open: bool) {
        let Some((b, r)) = self.chosen() else { return };
        let width = self.width();
        let v = self.view_mut();
        let key = (b, v.line(b, r).key.clone());
        if open {
            let block = &v.sheet.blocks[b];
            if v.line(b, r).parent || !draw::more(block, r, width).is_empty() {
                v.open.insert(key);
            }
        } else if !v.open.remove(&key) {
            // already closed: to the one it is under
            let depth = v.line(b, r).depth;
            let above = v.rows(width);
            let above = above[..v.pos].iter();
            if let Some(i) = above
                .clone()
                .rposition(|(x, y)| *x == b && v.line(*x, *y).depth < depth)
            {
                v.pos = i;
            }
        }
    }

    fn act(&mut self, act: Act) {
        self.mode = Mode::Browse;
        let at = &self.view().at;
        let ask = |a, key| Mode::Ask(a, Input::new(at.get(key)));
        match act {
            Act::Time => self.mode = ask(Ask::Time, "time"),
            Act::Filter => self.mode = ask(Ask::Filter, "filter"),
            Act::Account => self.mode = ask(Ask::Account, "account"),
            Act::Query => self.mode = ask(Ask::Query, "query_string"),
            Act::Period(after) => {
                let s = &self.view().sheet;
                if let Some(to) = if after { &s.after } else { &s.before } {
                    let time = Address::read(to).get("time").to_owned();
                    self.ask("time", &time);
                }
            }
            Act::Conversion => {
                let all = &self.view().sheet.conversions;
                let now = match at.get("conversion") {
                    "" => "at_cost",
                    c => c,
                };
                let i = all.iter().position(|(v, _)| v == now).unwrap_or(0);
                if let Some((next, _)) = all.get((i + 1) % all.len().max(1)) {
                    let next = next.clone();
                    self.ask("conversion", &next);
                }
            }
            Act::Order => {
                let next = if at.get("order") == "asc" { "" } else { "asc" };
                self.ask("order", next);
                self.view_mut().pos = 0;
            }
            Act::Add => {
                let mut fields = vec![Input::default(); HEAD + 4];
                fields[0].set(&self.today.to_string());
                self.mode = Mode::Form(Form {
                    fields,
                    on: 1,
                    fits: Vec::new(),
                    fit: 0,
                    problem: None,
                });
            }
            Act::Change => self.change(),
            Act::Delete => {
                let Some((id, (text, was))) = self.entry() else {
                    return;
                };
                self.mode = Mode::Review(Box::new(Review {
                    title: self.w.delete.to_owned(),
                    lines: text.lines().map(str::to_owned).collect(),
                    errors: Vec::new(),
                    acts: vec![Act::Back, Act::Delete],
                    on: 0,
                    top: Cell::default(),
                    what: What::Delete { id, was },
                    note: Vec::new(),
                }));
            }
            Act::Quit => self.quit = true,
            Act::Write | Act::Force | Act::Back | Act::Again | Act::Drop => {}
        }
    }

    /// The entry chosen: its number, its text and its mark.
    fn entry(&mut self) -> Option<(u64, (String, String))> {
        let id = self.chosen_line()?.entry?;
        let found = self.rava.source(0, id);
        if found.is_none() {
            self.said = Some(self.w.gone.to_owned());
        }
        Some((id, found?))
    }

    fn change(&mut self) {
        if let Some((file, line)) = self.chosen_line().and_then(|l| l.at.clone()) {
            self.outside = Some(Outside::Edit(file.into(), Some(line)));
            return;
        }
        let Some((id, (before, was))) = self.entry() else {
            return;
        };
        let name = format!("adzuki-{}-{id}.beancount", std::process::id());
        let file = std::env::temp_dir().join(name);
        if let Err(e) = private(&file, &before) {
            self.said = Some(e.to_string());
            return;
        }
        self.mode = Mode::Review(Box::new(Review {
            title: self.w.change.to_owned(),
            lines: before.lines().map(str::to_owned).collect(),
            errors: Vec::new(),
            acts: vec![Act::Write, Act::Again, Act::Drop],
            on: 0,
            top: Cell::default(),
            what: What::Change {
                id,
                was,
                before,
                file: file.clone(),
            },
            note: Vec::new(),
        }));
        self.outside = Some(Outside::Edit(file, None));
    }

    /// Called when the editor is back, or never came.
    pub fn edited(&mut self, done: Result<(), String>) {
        if let Err(e) = done {
            self.said = Some(format!("{} {e}", self.w.no_editor));
        }
        self.look_again();
        self.tick();
    }

    /// Shows an edited entry as its file has it now: some editors come back before they are done. Whether it changed.
    pub fn look_again(&mut self) -> bool {
        let Mode::Review(r) = &mut self.mode else {
            return false;
        };
        let What::Change { file, .. } = &r.what else {
            return false;
        };
        let now = std::fs::read_to_string(file).unwrap_or_default();
        let now: Vec<String> = now.lines().map(str::to_owned).collect();
        let changed = now != r.lines;
        if changed {
            r.lines = now;
            r.errors.clear();
            if r.acts.contains(&Act::Again) {
                r.acts = vec![Act::Write, Act::Again, Act::Drop];
                r.on = r.on.min(2);
            }
        }
        changed
    }

    fn bar(&mut self, k: KeyCode) {
        let Mode::Bar(on) = self.mode else { return };
        let acts = self.acts();
        match k {
            KeyCode::Left | KeyCode::BackTab => {
                self.mode = Mode::Bar((on + acts.len() - 1) % acts.len());
            }
            KeyCode::Right | KeyCode::Tab => self.mode = Mode::Bar((on + 1) % acts.len()),
            KeyCode::Enter => {
                if let Some((.., act)) = acts.get(on) {
                    self.act(*act);
                }
            }
            KeyCode::Esc => self.mode = Mode::Browse,
            KeyCode::Up | KeyCode::Down | KeyCode::Char(_) => {
                self.mode = Mode::Browse;
                self.browse(k);
            }
            _ => {}
        }
    }

    fn asked(&mut self, k: KeyCode) {
        let Mode::Ask(ask, input) = &mut self.mode else {
            return;
        };
        match k {
            KeyCode::Enter => {
                let (key, value) = (
                    match ask {
                        Ask::Time => "time",
                        Ask::Filter => "filter",
                        Ask::Account => "account",
                        Ask::Query => "query_string",
                    },
                    input.text.trim().to_owned(),
                );
                self.mode = Mode::Browse;
                self.ask(key, &value);
                let v = self.view_mut();
                (v.pos, v.top) = (0, 0);
            }
            KeyCode::Esc => self.mode = Mode::Browse,
            k => {
                input.key(k);
            }
        }
    }

    /// The accounts that fit what is typed in an account's field: each of its words somewhere in the name.
    fn fit(&mut self) {
        let Mode::Form(f) = &mut self.mode else {
            return;
        };
        (f.fits, f.fit) = (Vec::new(), 0);
        if f.on < HEAD || !(f.on - HEAD).is_multiple_of(2) {
            return;
        }
        let typed = f.fields[f.on].text.to_lowercase();
        let words: Vec<&str> = typed.split_whitespace().collect();
        if words.is_empty() || self.accounts.contains(&f.fields[f.on].text) {
            return;
        }
        let mut fits: Vec<&String> = (self.accounts.iter())
            .filter(|a| {
                let a = a.to_lowercase();
                words.iter().all(|w| a.contains(w))
            })
            .collect();
        // the shorter the name, the more of it was typed
        fits.sort_by_key(|a| (a.len(), a.as_str()));
        f.fits = fits.into_iter().take(5).cloned().collect();
    }

    fn form(&mut self, k: KeyCode) {
        let Mode::Form(f) = &mut self.mode else {
            return;
        };
        let last = f.fields.len();
        match k {
            KeyCode::Esc if !f.fits.is_empty() => f.fits.clear(),
            KeyCode::Esc => self.mode = Mode::Browse,
            KeyCode::Down if !f.fits.is_empty() => f.fit = (f.fit + 1) % f.fits.len(),
            KeyCode::Up if !f.fits.is_empty() => f.fit = (f.fit + f.fits.len() - 1) % f.fits.len(),
            KeyCode::Enter | KeyCode::Tab | KeyCode::Down => {
                if let Some(a) = f.fits.get(f.fit) {
                    let a = a.clone();
                    f.fields[f.on].set(&a);
                }
                // an empty account after two postings: that is all of them
                let done = f.on >= HEAD + 4
                    && (f.on - HEAD).is_multiple_of(2)
                    && f.fields[f.on].text.trim().is_empty();
                if k == KeyCode::Enter && (f.on == last || done) {
                    self.look();
                    return;
                }
                if f.on == 1 {
                    self.recall();
                }
                let Mode::Form(f) = &mut self.mode else {
                    return;
                };
                // a posting begun asks for another after it
                if f.on + 1 == f.fields.len() && !f.fields[f.on - 1].text.trim().is_empty() {
                    f.fields.extend([Input::default(), Input::default()]);
                }
                f.on = if f.on >= f.fields.len() { 0 } else { f.on + 1 };
                self.fit();
            }
            KeyCode::Up | KeyCode::BackTab => {
                f.on = if f.on == 0 { last } else { f.on - 1 };
                self.fit();
            }
            k if f.on < last => {
                f.problem = None;
                if f.fields[f.on].key(k) {
                    self.fit();
                }
            }
            _ => {}
        }
    }

    /// Begins from what was last noted of the payee, if nothing else is typed yet.
    fn recall(&mut self) {
        let Mode::Form(f) = &mut self.mode else {
            return;
        };
        if f.fields[2..].iter().any(|i| !i.text.is_empty()) {
            return;
        }
        let Some(last) = self.rava.last_of(0, f.fields[1].text.trim()) else {
            return;
        };
        let text = |v: &Value| v.as_str().unwrap_or("").to_owned();
        let Some(postings) = last["postings"].as_array() else {
            return;
        };
        f.fields[2].set(&text(&last["narration"]));
        f.fields.truncate(HEAD);
        for p in postings {
            f.fields.push(Input::new(&text(&p["account"])));
            f.fields.push(Input::new(&text(&p["amount"])));
        }
        f.fields.extend([Input::default(), Input::default()]);
    }

    fn call(&self, op: &str, v: &Value) -> (u16, Value) {
        let op = api::find(op).expect("the operation is there");
        let done = self.rava.call_in(self.lang, 0, op, v);
        (
            done.status,
            serde_json::from_str(&done.json).unwrap_or_default(),
        )
    }

    /// What the form would write.
    fn look(&mut self) {
        let Mode::Form(f) = &self.mode else { return };
        let mut v = asked_for(f);
        v["look"] = true.into();
        let (status, answer) = self.call("add", &v);
        let Mode::Form(mut f) = std::mem::replace(&mut self.mode, Mode::Browse) else {
            return;
        };
        if status != 200 {
            f.problem = Some(problem(&answer));
            self.mode = Mode::Form(f);
            return;
        }
        let errors = strings(&answer["errors"]);
        let write = if errors.is_empty() {
            Act::Write
        } else {
            Act::Force
        };
        let mut acts = vec![write, Act::Back];
        if !errors.is_empty() {
            // the first one is what an Enter too many does
            acts.reverse();
        }
        let text = answer["text"].as_str().unwrap_or("");
        self.mode = Mode::Review(Box::new(Review {
            title: format!(
                "{} {}",
                self.w.goes_in,
                answer["file"].as_str().unwrap_or("")
            ),
            lines: text.lines().map(str::to_owned).collect(),
            errors,
            acts,
            on: 0,
            top: Cell::default(),
            what: What::Add(f),
            note: Vec::new(),
        }));
    }

    fn review(&mut self, k: KeyCode) {
        // what is written is what is shown
        if self.look_again() {
            return;
        }
        let Mode::Review(r) = &mut self.mode else {
            return;
        };
        match k {
            KeyCode::Left | KeyCode::BackTab => r.on = (r.on + r.acts.len() - 1) % r.acts.len(),
            KeyCode::Right | KeyCode::Tab => r.on = (r.on + 1) % r.acts.len(),
            KeyCode::Down => r.top.set(r.top.get() + 1),
            KeyCode::Up => r.top.set(r.top.get().saturating_sub(1)),
            KeyCode::Esc => {
                let act = r.acts.iter().find(|a| matches!(a, Act::Back | Act::Drop));
                let act = act.copied().unwrap_or(Act::Back);
                self.decide(act);
            }
            KeyCode::Enter => {
                let act = r.acts[r.on];
                self.decide(act);
            }
            _ => {}
        }
    }

    fn decide(&mut self, act: Act) {
        let Mode::Review(r) = std::mem::replace(&mut self.mode, Mode::Browse) else {
            return;
        };
        let mut r = *r;
        if act == Act::Again {
            if let What::Change { file, .. } = &r.what {
                self.outside = Some(Outside::Edit(file.clone(), None));
            }
            self.mode = Mode::Review(Box::new(r));
            return;
        }
        if act == Act::Back || act == Act::Drop {
            match r.what {
                What::Add(f) => self.mode = Mode::Form(f),
                What::Change { file, .. } if act == Act::Drop => drop(std::fs::remove_file(file)),
                What::Change { .. } => {}
                What::Delete { .. } => {}
            }
            return;
        }
        let force = act == Act::Force;
        let (op, v, done) = match &r.what {
            What::Add(f) => {
                let mut v = asked_for(f);
                v["force"] = force.into();
                ("add", v, self.w.written)
            }
            What::Change {
                id, was, before, ..
            } => {
                let text = r.lines.join("\n") + "\n";
                if text.trim() == before.trim() {
                    self.said = Some(self.w.same.to_owned());
                    self.mode = Mode::Review(Box::new(r));
                    return;
                }
                let v = json!({"id": id.to_string(), "was": was, "text": text, "force": force});
                ("change", v, self.w.written)
            }
            What::Delete { id, was } => {
                let v = json!({"id": id.to_string(), "was": was, "force": force});
                ("delete", v, self.w.deleted)
            }
        };
        let (status, answer) = self.call(op, &v);
        match status {
            200 => {
                self.wrote = true;
                self.said = Some(format!("{done} {}", answer["file"].as_str().unwrap_or("")));
                if let What::Change { file, .. } = &r.what {
                    drop(std::fs::remove_file(file));
                }
                let version = self.rava.version(0);
                self.reread(version);
            }
            422 => {
                r.errors = strings(&answer["errors"]);
                let back = match &r.what {
                    What::Change { .. } => vec![Act::Again, Act::Drop, Act::Force],
                    _ => vec![Act::Back, Act::Force],
                };
                (r.acts, r.on) = (back, 0);
                self.mode = Mode::Review(Box::new(r));
            }
            404 | 409 => {
                self.said = Some(self.w.changed.to_owned());
                let id = match &r.what {
                    What::Add(_) => None,
                    What::Change { id, .. } | What::Delete { id, .. } => Some(*id),
                };
                let now = id.and_then(|id| self.rava.source(0, id));
                self.tick();
                match (&mut r.what, now) {
                    (What::Add(_), _) => {
                        let What::Add(f) = r.what else { return };
                        self.mode = Mode::Form(f);
                    }
                    (What::Delete { .. }, _) => {}
                    // what was typed stands, against the entry as it is now, and that is shown over it
                    (What::Change { was, before, .. }, Some((text, mark))) => {
                        r.note = vec![self.w.is_now.to_owned()];
                        r.note.extend(text.lines().map(str::to_owned));
                        r.note.extend([String::new(), self.w.yours.to_owned()]);
                        (*was, *before) = (mark, text);
                        (r.acts, r.on) = (vec![Act::Again, Act::Write, Act::Drop], 0);
                        r.top.set(0);
                        self.mode = Mode::Review(Box::new(r));
                    }
                    // nowhere to put it: the file stays
                    (What::Change { file, .. }, None) => {
                        r.note = vec![format!("{} {}", self.w.kept, file.display())];
                        r.note.push(String::new());
                        (r.acts, r.on) = (vec![Act::Back, Act::Drop], 0);
                        r.top.set(0);
                        self.mode = Mode::Review(Box::new(r));
                    }
                }
            }
            _ => {
                self.said = Some(problem(&answer));
                self.mode = Mode::Review(Box::new(r));
            }
        }
    }
}

/// Only the user can read it: it is a part of the ledger.
fn private(file: &std::path::Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    drop(std::fs::remove_file(file));
    let mut options = std::fs::OpenOptions::new();
    let mut f = options
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(file)?;
    f.write_all(text.as_bytes())
}

fn strings(v: &Value) -> Vec<String> {
    let all = v.as_array().into_iter().flatten();
    all.filter_map(|e| Some(e.as_str()?.to_owned())).collect()
}

fn problem(v: &Value) -> String {
    v["error"].as_str().unwrap_or("").to_owned()
}

fn asked_for(f: &Form) -> Value {
    let field = |i: usize| f.fields[i].text.trim();
    let postings = f.fields[HEAD..].chunks(2).filter_map(|p| {
        let (account, amount) = (p[0].text.trim(), p[1].text.trim());
        (!account.is_empty() || !amount.is_empty())
            .then(|| json!({"account": account, "amount": amount}))
    });
    json!({
        "date": field(0),
        "payee": field(1),
        "narration": field(2),
        "marks": field(3),
        "postings": postings.collect::<Vec<_>>(),
    })
}
