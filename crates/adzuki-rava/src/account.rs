//! An account's page: its balance over time, its subaccounts, and its entries or its changes or balances by interval.

use adzuki_report::Filtered;
use adzuki_view::account::{self as view, FigureKind, Look};
use askama::Template;

use crate::Response;
use crate::accounts::Own;
use crate::book::Book;
use crate::journal::{List, entry};
use crate::page::{Amount, Asked, Link, Rows, Section, Shell, Stat, View, interval_name};
use crate::sheet::{self, Sheet};
use crate::words::Words;

/// What a chart of the account draws, by currency.
struct Track {
    kind: &'static str,
    interval: &'static str,
    /// The currencies with a budget.
    budgeted: Vec<String>,
    rows: Vec<Step>,
}

struct Step {
    name: String,
    href: String,
    /// By currency; none where the account has none.
    cells: Vec<Option<Amount>>,
    /// What the budgets allow, by the currencies that have one.
    budgets: Vec<Amount>,
}

/// The accounts by interval, the last first.
struct Wide {
    columns: Vec<(String, String)>,
    rows: Vec<WideRow>,
}

struct WideRow {
    account: String,
    name: String,
    href: Option<String>,
    depth: usize,
    own: bool,
    parent: bool,
    cells: Vec<Vec<Cell>>,
}

/// An amount and the budget for it.
struct Cell {
    amount: Option<Amount>,
    budget: Option<Amount>,
    /// Whether more was spent than that.
    over: bool,
}

#[derive(Template)]
#[template(path = "account.html")]
struct Page<'a> {
    w: &'a Words,
    shell: Shell<'a>,
    since: Option<String>,
    stats: Vec<Stat>,
    currencies: Vec<String>,
    tracks: Vec<Track>,
    below: Option<Section>,
    views: Vec<Link>,
    list: Option<List>,
    wide: Option<Wide>,
    own: Option<Own>,
}

impl Page<'_> {
    fn sheet(&self) -> Sheet {
        let w = self.w;
        let below = self
            .below
            .iter()
            .map(|s| sheet::section(s, &self.currencies, w.gain));
        let heads = [w.date, w.description, w.change, w.balance];
        let list = self.list.iter().map(|l| sheet::list(l, w.journal, heads));
        Sheet {
            since: self.since.clone(),
            figures: sheet::figures(&self.stats),
            blocks: below.chain(list).collect(),
            ..Sheet::default()
        }
    }
}

pub fn render<'b>(
    book: &Book,
    name: &str,
    w: &Words,
    shell: Shell,
    mut status: u16,
    seen: Option<(&Filtered, &Asked)>,
    before: &dyn Fn() -> Option<(String, Filtered<'b>)>,
) -> Response {
    let mut page = Page {
        w,
        shell,
        since: None,
        stats: Vec::new(),
        currencies: Vec::new(),
        tracks: Vec::new(),
        below: None,
        views: Vec::new(),
        list: None,
        wide: None,
        own: None,
    };
    if let Some((f, asked)) = seen {
        fill(&mut page, book, name, f, asked, before);
        page.own = Own::read(book, name, w, asked.ask);
        if page.views.is_empty() && !book.known.contains(name) {
            status = 404;
            page.shell.problem = Some(format!("{} {name}", w.no_account));
        }
    }
    crate::sheet::give(status, &page, &page.shell, || page.sheet())
}

fn fill<'b>(
    page: &mut Page,
    book: &Book,
    name: &str,
    f: &Filtered,
    asked: &Asked,
    before: &dyn Fn() -> Option<(String, Filtered<'b>)>,
) {
    let (w, ask) = (page.w, asked.ask);
    let mut rows = Rows {
        end: f.range.map(|r| r.end),
        sorted: true,
        ..Rows::plain(book, w, ask)
    };
    let path = crate::page::account_path(name);
    let look = match ask.view {
        View::Journal => Look::Journal,
        View::Changes => Look::Changes,
        View::Balances => Look::Balances,
    };
    let of = view::Asked {
        name,
        shown: &asked.shown,
        look,
    };
    let range = |total| List::page(asked, &path, total, true).1;
    let Some(all) = view::account(&rows.figures(), f, &of, &range, before) else {
        return;
    };
    rows.main = all.main;
    page.since = all.since;
    let figure = |x: view::Figure| {
        let (key, name) = match x.kind {
            FigureKind::Total => ("total", w.total),
            FigureKind::Balance => ("balance", w.balance),
            FigureKind::Up => ("up", w.increases),
            FigureKind::Down => ("down", w.decreases),
            FigureKind::Change => ("change", w.change),
            FigureKind::Budget => ("budget", w.budget),
            FigureKind::Left => ("left", w.left),
        };
        Stat {
            key,
            name: name.to_owned(),
            amounts: match x.kind {
                FigureKind::Change => rows.write_signed(x.amounts),
                _ => rows.write_all(x.amounts),
            },
            parts: Vec::new(),
            besides: rows.write_named(x.besides),
            change: rows.write_signed(x.change),
        }
    };
    page.stats = all.figures.into_iter().map(figure).collect();
    let interval = interval_name(asked.shown.interval);
    let step = |s: view::Step, href: String| Step {
        name: s.name,
        href,
        cells: (s.cells.into_iter())
            .map(|c| c.map(|a| rows.write(a)))
            .collect(),
        budgets: rows.write_all(s.budgets),
    };
    if !all.balances.is_empty() {
        page.tracks.push(Track {
            kind: "balance",
            interval,
            budgeted: Vec::new(),
            rows: (all.balances.into_iter())
                .map(|s| step(s, String::new()))
                .collect(),
        });
        let linked = |s: view::Step| {
            let href = (asked.href)(&s.name);
            step(s, href)
        };
        page.tracks.push(Track {
            kind: "change",
            interval,
            rows: all.changes.into_iter().map(linked).collect(),
            budgeted: all.budgeted,
        });
    }
    page.below = all.below.map(|s| rows.section(s));
    if let Some(s) = &mut page.below {
        w.subaccounts.clone_into(&mut s.title);
        s.stacked = true;
        // the page is this account's own: its title and its row lead nowhere else
        s.href = None;
        for r in s.rows.iter_mut().filter(|r| r.account == name) {
            r.href = None;
        }
    }
    page.views = [
        (View::Journal, w.journal),
        (View::Changes, w.changes_by),
        (View::Balances, w.balances_by),
    ]
    .into_iter()
    .map(|(v, name)| Link {
        name: name.to_owned(),
        href: ask.link(&path, &[("view", v.key()), ("order", ask.order())]),
        current: v == ask.view,
        count: 0,
    })
    .collect();
    if look == Look::Journal {
        let (mut list, _) = List::page(asked, &path, all.total, true);
        for x in all.found {
            let mut e = entry(&rows, x.index, x.entry, true);
            e.change = rows.write_all(x.change);
            e.balance = rows.write_all(x.balance);
            list.entries.push(e);
        }
        if !ask.oldest {
            list.entries.reverse();
        }
        page.list = (all.total > 0).then_some(list);
    } else {
        page.wide = all.wide.map(|x| wide(&rows, asked, x));
    }
    page.currencies = rows.main;
}

fn wide(rows: &Rows, asked: &Asked, all: view::Wide) -> Wide {
    let cell = |c: view::WideCell| Cell {
        amount: c.amount.map(|a| rows.write(a)),
        budget: c.budget.map(|a| rows.write(a)),
        over: c.over,
    };
    let row = |r: view::WideRow| WideRow {
        name: if r.own { rows.w.own.to_owned() } else { r.name },
        href: if r.known { rows.href(&r.account) } else { None },
        account: r.account,
        depth: r.depth,
        own: r.own,
        parent: r.parent,
        cells: (r.cells.into_iter())
            .map(|c| c.into_iter().map(cell).collect())
            .collect(),
    };
    Wide {
        columns: (all.columns.into_iter())
            .map(|t| {
                let href = (asked.href)(&t);
                (t, href)
            })
            .collect(),
        rows: all.rows.into_iter().map(row).collect(),
    }
}
