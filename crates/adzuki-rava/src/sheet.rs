//! A page without its HTML, for the terminal: the same figures, rows and signs, already worded and rounded.

use std::cell::RefCell;

use askama::Template;

use crate::Response;
use crate::grid::{self, Grid};
use crate::journal::{Entry, List, Text};
use crate::page::{Amount, Row, Section, Shell, Stat, html};

/// Where a page that is asked for as a sheet is put.
pub type Tray = RefCell<Option<Sheet>>;

#[derive(Clone, Debug, Default)]
pub struct Sheet {
    pub heading: String,
    /// The accounts above the page's own: their names and addresses.
    pub above: Vec<(String, String)>,
    pub range: Option<String>,
    /// What is wrong with what was asked.
    pub problem: Option<String>,
    /// Files that couldn't be read: no totals are shown.
    pub unread: Vec<String>,
    /// The addresses of the periods before and after.
    pub before: Option<String>,
    pub after: Option<String>,
    /// The ways to value what is shown: what an address says, and its name.
    pub conversions: Vec<(String, String)>,
    /// The period the changes are since.
    pub since: Option<String>,
    pub figures: Vec<Figure>,
    pub blocks: Vec<Block>,
    pub errors: usize,
    /// Whether the time and the filters have a say here.
    pub timed: bool,
    pub filtered: bool,
}

/// A headline number.
#[derive(Clone, Debug)]
pub struct Figure {
    pub name: String,
    /// With their currencies.
    pub amounts: Vec<String>,
    pub change: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Block {
    pub title: String,
    pub heads: Vec<Head>,
    /// By column; empty when there is none.
    pub total: Vec<String>,
    pub rows: Vec<Line>,
    /// Where the rows before and after these are, of a list that goes on.
    pub newer: Option<String>,
    pub older: Option<String>,
    /// Which rows these are of how many, of such a list.
    pub place: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Head {
    pub name: String,
    /// Numbers: on the right, and never cut.
    pub number: bool,
    /// The one that gives way when there isn't room.
    pub wide: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Line {
    pub cells: Vec<String>,
    pub depth: usize,
    /// Whether deeper rows follow that belong to it.
    pub parent: bool,
    /// What tells it from the others when the ledger is read again.
    pub key: String,
    /// The page it leads to.
    pub href: Option<String>,
    /// The entry it is.
    pub entry: Option<u64>,
    /// What it shows when it is opened: a text and a number beside it.
    pub more: Vec<(String, String)>,
    /// A file and a line of it.
    pub at: Option<(String, usize)>,
}

/// The page as a sheet if one is asked for, or else as HTML.
pub fn give(
    status: u16,
    page: &impl Template,
    shell: &Shell,
    sheet: impl FnOnce() -> Sheet,
) -> Response {
    let Some(tray) = shell.tray else {
        return html(status, page);
    };
    let made = sheet();
    let link = |l: &crate::page::Link| (l.name.clone(), l.href.clone());
    let errors = shell.nav.iter().flat_map(|g| &g.links);
    *tray.borrow_mut() = Some(Sheet {
        heading: shell.heading.clone(),
        above: shell.above.iter().map(link).collect(),
        range: shell.range.clone(),
        problem: made.problem.or_else(|| shell.problem.clone()),
        unread: if shell.always {
            Vec::new()
        } else {
            shell.unread.to_vec()
        },
        before: shell.before.clone(),
        after: shell.after.clone(),
        conversions: (shell.conversions.iter())
            .map(|c| (c.value.clone(), c.name.clone()))
            .collect(),
        errors: errors
            .filter(|l| l.href.contains("/errors/"))
            .map(|l| l.count)
            .sum(),
        timed: shell.timed,
        filtered: shell.filtered,
        ..made
    });
    Response::text(status, "")
}

/// With its currency.
fn full(a: &Amount) -> String {
    format!("{} {}", a.text, a.currency)
}

fn all(v: &[Amount]) -> String {
    v.iter().map(full).collect::<Vec<_>>().join("  ")
}

pub fn figures(stats: &[Stat]) -> Vec<Figure> {
    (stats.iter())
        .map(|s| Figure {
            name: s.name.clone(),
            amounts: s.amounts.iter().map(full).collect(),
            change: s.change.iter().map(full).collect(),
        })
        .collect()
}

pub fn head(name: &str, number: bool) -> Head {
    Head {
        name: name.to_owned(),
        number,
        wide: false,
    }
}

pub fn wide(name: &str) -> Head {
    Head {
        name: name.to_owned(),
        number: false,
        wide: true,
    }
}

/// A root account and those under it, a column for each currency, and beside it the gain where there is any.
pub fn section(s: &Section, currencies: &[String], gain: &str) -> Block {
    let cells = |all: &[Option<Amount>]| -> Vec<String> {
        (0..currencies.len())
            .flat_map(|i| {
                let a = all.get(i).and_then(Option::as_ref);
                let value = a.map_or(String::new(), |a| a.text.clone());
                let gain = a.and_then(|a| a.gain.as_ref());
                let gain = gain.map_or(String::new(), |g| g.text.clone());
                std::iter::once(value).chain(s.gains.then_some(gain))
            })
            .collect()
    };
    let named = |name: &str, mut v: Vec<String>| {
        v.insert(0, name.to_owned());
        v
    };
    let line = |r: &Row| Line {
        cells: named(&r.name, cells(&r.cells)),
        depth: r.depth,
        parent: r.parent,
        key: format!("{}{}", r.account, if r.own { "/" } else { "" }),
        href: r.href.clone(),
        ..Line::default()
    };
    let mut heads = vec![wide("")];
    for c in currencies {
        heads.push(head(c, true));
        heads.extend(s.gains.then(|| head(gain, true)));
    }
    Block {
        title: s.title.clone(),
        heads,
        total: named(&s.title, cells(&s.total)),
        rows: s.rows.iter().map(line).collect(),
        ..Block::default()
    }
}

fn joined(all: &[Text]) -> String {
    all.iter().map(|t| &*t.text).collect::<Vec<_>>().join(" ")
}

fn entry(e: &Entry, account: bool) -> Line {
    let marks = e.marks.iter().map(|m| m.text.clone());
    let payee = e.payee.as_ref().map(|p| p.text.clone());
    let accounts = Some(joined(&e.accounts)).filter(|a| !a.is_empty());
    let text = Some(e.text.clone()).filter(|t| !t.is_empty());
    let said: Vec<String> = payee.into_iter().chain(accounts).chain(text).collect();
    let said: Vec<String> = std::iter::once(said.join(" · ")).chain(marks).collect();
    let mut cells = vec![e.date.clone(), e.flag.clone(), said.join(" ")];
    let mut moved = all(&e.change);
    if let Some(a) = &e.checked
        && moved.is_empty()
    {
        moved = full(a);
    }
    cells.push(moved);
    if account {
        cells.push(all(&e.balance));
    }
    let mut more = Vec::new();
    for p in &e.postings {
        let mut name = p.account.text.clone();
        if !p.flag.is_empty() {
            name = format!("{} {name}", p.flag);
        }
        let mut n = p
            .units
            .as_ref()
            .map_or(String::new(), |(n, c)| format!("{n} {c}"));
        if !p.cost.is_empty() {
            n += &format!(" {{{}}}", p.cost);
        }
        if !p.price.is_empty() {
            n += &format!(" @ {}", p.price);
        }
        more.push((name, n));
        more.extend((p.meta.iter()).map(|(k, v)| (format!("  {k}: {}", v.text), String::new())));
    }
    more.extend((e.meta.iter()).map(|(k, v)| (format!("{k}: {}", v.text), String::new())));
    Line {
        cells,
        key: e.id.as_ref().map_or_else(
            || format!("{} {}", e.date, e.index),
            |(id, _)| id.to_string(),
        ),
        entry: e.id.as_ref().map(|(id, _)| *id),
        more,
        ..Line::default()
    }
}

/// `heads` are the names of the date, the text, the amount and the balance.
pub fn list(l: &List, title: &str, heads: [&str; 4]) -> Block {
    let [date, text, amount, balance] = heads;
    let mut columns = vec![head(date, false), head("", false), wide(text)];
    columns.push(head(amount, true));
    if l.account {
        columns.push(head(balance, true));
    }
    Block {
        title: title.to_owned(),
        heads: columns,
        rows: l.entries.iter().map(|e| entry(e, l.account)).collect(),
        newer: l.newer.clone(),
        older: l.older.clone(),
        place: (l.newer.is_some() || l.older.is_some())
            .then(|| format!("{}–{} / {}", l.first, l.last, l.total)),
        ..Block::default()
    }
}

pub fn of_grid(g: &Grid, title: &str) -> Block {
    let cell = |c: &grid::Cell| -> String {
        let mut parts: Vec<String> = Vec::new();
        if let Some((_, shown)) = &c.number {
            parts.push(shown.clone());
        }
        if !c.amounts.is_empty() {
            parts.push(all(&c.amounts));
        }
        let text: String = c.text.iter().map(|t| &*t.text).collect();
        if !text.is_empty() {
            parts.push(text.split_whitespace().collect::<Vec<_>>().join(" "));
        }
        parts.join(" ")
    };
    // the longest text gives way
    let long = (g.columns.iter().enumerate())
        .filter(|(_, h)| !h.number)
        .max_by_key(|(i, _)| {
            let size = |l: &grid::Line| l.cells.get(*i).map_or(0, |c| cell(c).len());
            g.rows.iter().map(size).max().unwrap_or(0)
        })
        .map(|(i, _)| i);
    Block {
        title: title.to_owned(),
        heads: (g.columns.iter().enumerate())
            .map(|(i, h)| Head {
                name: h.name.clone(),
                number: h.number,
                wide: Some(i) == long,
            })
            .collect(),
        rows: (g.rows.iter().enumerate())
            .map(|(i, l)| Line {
                cells: l.cells.iter().map(cell).collect(),
                key: format!("{} {i}", l.name),
                href: (l.cells.iter())
                    .flat_map(|c| &c.text)
                    .find_map(|t| t.href.clone())
                    .filter(|h| h.contains("/account/")),
                ..Line::default()
            })
            .collect(),
        ..Block::default()
    }
}
