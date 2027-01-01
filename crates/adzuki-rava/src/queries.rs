//! The query page and its downloads, and the holdings, which are queries too.

use std::sync::Arc;

use adzuki_core::Decimal;
use adzuki_core::data::{Directive, Kind};
use adzuki_query::compile::compile;
use adzuki_query::exec::{Scope, Table, run_over};
use adzuki_query::{Type, Value, render};
use adzuki_report::Filtered;
use adzuki_report::inventory::Totals;
use askama::Template;

use crate::Response;
use crate::book::Book;
use crate::grid::{self, Cell, Grid, head, held};
use crate::page::{Amount, Ask, Asked, Link, Rows, Shell, Stat, find};
use crate::sheet::{self, Block, Line, Sheet};
use crate::words::Words;

/// How many rows of a result a page shows; a download has them all.
const MOST: usize = 5000;
/// The longest query run, in bytes, and how many brackets deep: past that, reading one takes seconds.
const LONGEST: usize = 8000;
const DEEPEST: usize = 200;
/// Enough for the deepest query that long.
const STACK: usize = 1 << 29;

pub enum Answer {
    Table(Table),
    /// What a PRINT writes.
    Text(String),
}

pub fn run(
    entries: &[Arc<Directive>],
    book: &Book,
    query: &str,
    w: &Words,
) -> Result<Answer, String> {
    placed(entries, book, query, w).map_err(|(e, _)| e)
}

/// As [`run`], with the character of the query where it can't be read or compiled, when the engine says.
fn placed(
    entries: &[Arc<Directive>],
    book: &Book,
    query: &str,
    w: &Words,
) -> Result<Answer, (String, Option<usize>)> {
    let (mut depth, mut deepest) = (0_usize, 0);
    for c in query.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ => {}
        }
        deepest = deepest.max(depth);
    }
    if query.len() > LONGEST || deepest > DEEPEST {
        return Err((w.long_query.to_owned(), None));
    }
    let work = || {
        let plan = compile(query).map_err(|e| (e.message, e.span.map(|s| s.start)))?;
        let options = &book.ledger.options;
        let t = run_over(
            Scope {
                directives: entries,
                options,
            },
            &plan,
        );
        if !plan.prints_entries() {
            return Ok(Answer::Table(t));
        }
        let entries = t.rows.iter().flatten().filter_map(|v| match v {
            Value::Entry(d) => Some(&**d),
            _ => None,
        });
        let commas = options.truthy("render_commas");
        Ok(Answer::Text(adzuki_edit::print::entries(entries, commas)))
    };
    // in a browser there are no threads, and one that nests too deep ends the run, which begins anew
    if cfg!(target_family = "wasm") {
        return work();
    }
    // a query may nest deeper than a server's thread can follow
    std::thread::scope(|s| {
        let thread = std::thread::Builder::new().stack_size(STACK);
        let failed = || (w.failed_query.to_owned(), None);
        thread
            .spawn_scoped(s, work)
            .map_err(|_| failed())?
            .join()
            .unwrap_or_else(|_| Err(failed()))
    })
}

fn saved(book: &Book) -> impl Iterator<Item = (&str, &str)> {
    book.ledger.directives.iter().filter_map(|d| match &d.kind {
        Kind::Query { name, query_string } => Some((&**name, &**query_string)),
        _ => None,
    })
}

/// Where in a query its `at`th character is: `line 2, column 7`, counted from 1.
fn place(query: &str, at: usize, w: &Words) -> String {
    let before: String = query.chars().take(at).collect();
    let line = before.matches('\n').count() + 1;
    let column = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
    w.at_line
        .replace("{line}", &line.to_string())
        .replace("{column}", &column.to_string())
}

/// The query itself, or the saved one that `run NAME` asks for, and its name.
fn asked_for<'a>(book: &'a Book, text: &'a str, w: &Words) -> Result<(&'a str, &'a str), String> {
    let text = text.trim();
    let word = text.split_whitespace().next().unwrap_or("");
    if !word.trim_start_matches('.').eq_ignore_ascii_case("run") {
        return Ok(("query_result", text));
    }
    let name = text[word.len()..].trim_matches(|c: char| c.is_whitespace() || c == ';');
    let quoted = |q| name.strip_prefix(q).and_then(|n| n.strip_suffix(q));
    let name = quoted('"').or_else(|| quoted('\'')).unwrap_or(name);
    let found = saved(book).find(|(n, _)| *n == name);
    found.ok_or_else(|| format!("{} {name}", w.no_query))
}

#[derive(Template)]
#[template(path = "query.html")]
struct Page<'a> {
    w: &'a Words,
    shell: Shell<'a>,
    query: String,
    /// The filters, which the query's form keeps.
    kept: Vec<(&'static str, String)>,
    saved: Vec<Link>,
    problem: Option<String>,
    /// Where in the query the problem is, as its line and column.
    place: Option<String>,
    printed: Option<String>,
    grid: Option<Grid>,
    /// How many rows there are, and whether they are all shown.
    total: usize,
    cut: bool,
    /// What the script draws of it: `tiles` or `steps`.
    chart: &'static str,
    csv: String,
    xlsx: String,
}

impl Page<'_> {
    fn sheet(&self) -> Sheet {
        let printed = self.printed.iter().map(|text| Block {
            heads: vec![sheet::wide("")],
            rows: (text.lines().enumerate())
                .map(|(i, l)| Line {
                    cells: vec![l.to_owned()],
                    key: i.to_string(),
                    ..Line::default()
                })
                .collect(),
            ..Block::default()
        });
        let result = self.grid.iter().map(|g| Block {
            place: self
                .cut
                .then(|| format!("{} / {}", g.rows.len(), self.total)),
            ..sheet::of_grid(g, "")
        });
        // before anything is asked, what the ledger keeps
        let saved = (self.query.trim().is_empty() && !self.saved.is_empty()).then(|| Block {
            heads: vec![sheet::wide("")],
            rows: (self.saved.iter())
                .map(|l| Line {
                    cells: vec![l.name.clone()],
                    key: l.name.clone(),
                    href: Some(l.href.clone()),
                    ..Line::default()
                })
                .collect(),
            ..Block::default()
        });
        Sheet {
            problem: self.problem.clone(),
            blocks: printed.chain(result).chain(saved).collect(),
            ..Sheet::default()
        }
    }
}

pub fn query(
    book: &Book,
    w: &Words,
    shell: Shell,
    status: u16,
    seen: Option<(&Filtered, &Asked)>,
    ask: &Ask,
) -> Response {
    let text = ask.query.trim();
    let own = |name: &str| ask.link(name, &[("query_string", text)]);
    let mut page = Page {
        w,
        query: ask.query.clone(),
        kept: vec![
            ("time", ask.time.clone()),
            ("account", ask.account.clone()),
            ("filter", ask.filter.clone()),
            ("conversion", ask.conversion_asked().to_owned()),
            ("interval", ask.interval.clone()),
        ],
        saved: saved(book)
            .map(|(name, q)| Link {
                name: name.to_owned(),
                href: ask.link("/query/", &[("query_string", q)]),
                current: q.trim() == text || asked_for(book, text, w).is_ok_and(|(n, _)| n == name),
                count: 0,
            })
            .collect(),
        problem: None,
        place: None,
        printed: None,
        grid: None,
        total: 0,
        cut: false,
        chart: "",
        csv: own(CSV),
        xlsx: own(XLSX),
        shell,
    };
    page.kept.retain(|(_, v)| !v.is_empty());
    let mut status = status;
    if let Some((f, asked)) = seen
        && !text.is_empty()
    {
        let named = asked_for(book, text, w);
        let answer = named.clone().map_err(|e| (e, None)).and_then(|(_, q)| {
            placed(&f.with_prices(), book, q, w)
                .map_err(|(e, at)| (e, at.map(|at| place(q, at, w))))
        });
        match answer {
            Err((e, at)) => {
                page.place = at;
                page.problem = Some(e);
                status = 400;
            }
            Ok(Answer::Text(s)) => page.printed = Some(s),
            Ok(Answer::Table(t)) => {
                let rows = Rows::plain(book, w, asked.ask);
                page.chart = match t.columns.as_slice() {
                    [(_, Type::Str), (_, Type::Inventory)] => "tiles",
                    [(_, Type::Date), (_, Type::Inventory)] => "steps",
                    _ => "",
                };
                page.total = t.rows.len();
                page.cut = page.total > MOST;
                page.grid = Some(grid::of(&rows, &t, MOST));
            }
        }
    }
    sheet::give(status, &page, &page.shell, || page.sheet())
}

pub const WORKBOOK: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
pub const CSV: &str = "/query/result.csv";
pub const XLSX: &str = "/query/result.xlsx";

/// The result as a file: `adzuki query`'s CSV or workbook.
pub fn download(book: &Book, w: &Words, f: &Filtered, ask: &Ask, xlsx: bool) -> Response {
    let answer = asked_for(book, &ask.query, w)
        .and_then(|(name, q)| Ok((name, run(&f.with_prices(), book, q, w)?)));
    let (name, t) = match answer {
        Ok((name, Answer::Table(t))) => (name, t),
        Ok(_) => return Response::text(400, w.no_table),
        Err(e) => return Response::text(400, &e),
    };
    let display = &book.ledger.display;
    if !xlsx {
        let csv = render::csv(&t, display);
        return Response::new(200, "text/csv; charset=utf-8", csv).named(&format!("{name}.csv"));
    }
    let commas = book.ledger.options.truthy("render_commas");
    match adzuki_xlsx::workbook(&t, display, commas) {
        Ok(b) => Response::new(200, WORKBOOK, b).named(&format!("{name}.xlsx")),
        Err(_) => Response::text(500, "Internal error"),
    }
}

/// What the holdings are grouped by.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum By {
    Account,
    Currency,
    CostCurrency,
    Lot,
}

impl By {
    const ALL: [Self; 4] = [Self::Account, Self::Currency, Self::CostCurrency, Self::Lot];

    pub fn key(self) -> &'static str {
        match self {
            Self::Account => "",
            Self::Currency => "currency",
            Self::CostCurrency => "cost-currency",
            Self::Lot => "lot",
        }
    }

    pub fn of(key: &str) -> Self {
        let found = Self::ALL.into_iter().find(|b| b.key() == key);
        found.unwrap_or(Self::Account)
    }

    /// Fava's query for it, valued on the period's last day when there is one.
    fn query(self, f: &Filtered) -> String {
        let on = f.price_date().map_or(String::new(), |d| format!(", {d}"));
        let price = format!("first(getprice(currency, cost_currency{on})) AS price");
        let worth = format!(
            "cost(sum(position)) AS book_value, value(sum(position){on}) AS market_value, \
             safediv((abs(sum(number(value(position{on})))) - abs(sum(number(cost(position))))), \
             sum(number(cost(position)))) * 100 AS unrealized_profit_pct"
        );
        let held = "units(sum(position)) AS units";
        let only = "WHERE account_sortkey(account) ~ \"^[01]\"";
        match self {
            Self::Lot => format!(
                "SELECT account, {held}, cost_number AS cost, {price}, {worth}, cost_date AS acquisition_date {only} \
                 GROUP BY account, cost_date, currency, cost_currency, cost_number, account_sortkey(account) \
                 ORDER BY account_sortkey(account), currency, cost_date"
            ),
            Self::Account => format!(
                "SELECT account, {held}, {worth} {only} \
                 GROUP BY account, cost_currency, account_sortkey(account), currency \
                 ORDER BY account_sortkey(account), currency"
            ),
            Self::Currency => format!(
                "SELECT {held}, safediv(number(only(first(cost_currency), cost(sum(position)))), \
                 number(only(first(currency), units(sum(position))))) AS average_cost, {price}, {worth} {only} \
                 GROUP BY currency, cost_currency ORDER BY currency, cost_currency"
            ),
            Self::CostCurrency => format!(
                "SELECT {held}, {worth} {only} GROUP BY cost_currency ORDER BY cost_currency"
            ),
        }
    }
}

#[derive(Template)]
#[template(path = "holdings.html")]
struct Holdings<'a> {
    w: &'a Words,
    shell: Shell<'a>,
    since: Option<String>,
    stats: Vec<Stat>,
    views: Vec<Link>,
    grid: Option<Grid>,
    /// Whether each row is one thing held, which the charts compare.
    drawn: bool,
    query: String,
    csv: String,
    xlsx: String,
}

pub fn holdings(
    book: &Book,
    w: &Words,
    shell: Shell,
    status: u16,
    seen: Option<(&Filtered, &Asked)>,
    ask: &Ask,
) -> Response {
    let by = By::of(&ask.by);
    let mut page = Holdings {
        w,
        shell,
        since: None,
        stats: Vec::new(),
        views: By::ALL
            .into_iter()
            .map(|b| Link {
                name: match b {
                    By::Account => w.by_account,
                    By::Currency => w.by_commodity,
                    By::CostCurrency => w.by_cost_currency,
                    By::Lot => w.by_lot,
                }
                .to_owned(),
                href: ask.link("/holdings/", &[("by", b.key())]),
                current: b == by,
                count: 0,
            })
            .collect(),
        grid: None,
        drawn: matches!(by, By::Account | By::Currency),
        query: String::new(),
        csv: String::new(),
        xlsx: String::new(),
    };
    if let Some((f, asked)) = seen {
        let q = by.query(f);
        let to = |path| ask.link(path, &[("query_string", &q)]);
        (page.query, page.csv, page.xlsx) = (to("/query/"), to(CSV), to(XLSX));
        match run(&f.with_prices(), book, &q, w) {
            Ok(Answer::Table(t)) => fill(&mut page, book, asked, &t),
            _ => return Response::text(500, "Internal error"),
        }
    }
    sheet::give(status, &page, &page.shell, || Sheet {
        figures: sheet::figures(&page.stats),
        blocks: (page.grid.iter()).map(|g| sheet::of_grid(g, "")).collect(),
        ..Sheet::default()
    })
}

fn fill(page: &mut Holdings, book: &Book, asked: &Asked, t: &Table) {
    let w = page.w;
    let mut rows = Rows::plain(book, w, asked.ask);
    let at = |name: &str| t.columns.iter().position(|(n, _)| n == name);
    let (Some(units), Some(cost), Some(value)) =
        (at("units"), at("book_value"), at("market_value"))
    else {
        return;
    };
    let mut kept: Vec<Vec<Value>> = t
        .rows
        .iter()
        .filter(|r| !held(&r[units]).is_empty())
        .cloned()
        .collect();
    if kept.is_empty() {
        return;
    }
    let (mut worth, mut paid) = (Totals::default(), Totals::default());
    for r in &kept {
        held(&r[value]).iter().for_each(|(c, n)| worth.add(c, *n));
        held(&r[cost]).iter().for_each(|(c, n)| paid.add(c, *n));
    }
    let has = |c: &str| find(&worth, c).is_some() || find(&paid, c).is_some();
    for c in &book.operating_currencies {
        if has(c) && !rows.main.contains(c) {
            rows.main.push(c.clone());
        }
    }
    if rows.main.is_empty() {
        // the one most is priced in
        let in_it = |c: &str| {
            let holds = |r: &&Vec<Value>| find(&held(&r[value]), c).is_some();
            kept.iter().filter(holds).count()
        };
        let most = worth.iter().map(|(c, _)| (in_it(c), c)).max();
        rows.main.extend(most.map(|(_, c)| c.clone()));
    }
    if page.drawn
        && let Some(c) = rows.main.first()
    {
        // the largest first, as on the reports
        let size = |r: &Vec<Value>| find(&held(&r[value]), c).map_or(Decimal::ZERO, Decimal::abs);
        kept.sort_by_key(|r| std::cmp::Reverse(size(r)));
    }
    let less = |a: &Totals, b: &Totals| {
        let mut t = a.clone();
        b.iter().for_each(|(c, n)| t.add(c, -*n));
        t
    };
    let gain = less(&worth, &paid);
    // a holding in another currency is said beside the figure, with its own gain
    let stat = |key, name: &str, amounts: Vec<Amount>, of: &Totals| Stat {
        key,
        name: name.to_owned(),
        besides: rows.besides(of, false, &amounts, &[]),
        amounts,
        parts: Vec::new(),
        change: Vec::new(),
    };
    page.stats = vec![
        stat("value", w.market_value, rows.whole(&worth, false), &worth),
        stat("cost", w.book_value, rows.whole(&paid, false), &paid),
        stat("gain", w.gain, rows.changes(&gain, false), &gain),
    ];
    let names: Vec<String> = kept
        .iter()
        .map(|r| match &r[0] {
            Value::Str(s) => s.clone(),
            v => held(v)
                .iter()
                .map(|(c, _)| c.clone())
                .collect::<Vec<_>>()
                .join(" "),
        })
        .collect();
    let gains: Vec<Cell> = kept
        .iter()
        .map(|r| grid::signed(&rows, &less(&held(&r[value]), &held(&r[cost]))))
        .collect();
    let table = Table {
        columns: t.columns.clone(),
        rows: kept,
    };
    let mut g = grid::of(&rows, &table, usize::MAX);
    g.class = "holds";
    if let Some(units) = t.columns.iter().position(|c| c.0 == "units") {
        for (line, r) in g.rows.iter_mut().zip(&table.rows) {
            let much = held(&r[units]);
            for i in [cost, value] {
                if less(&held(&r[i]), &much).iter().all(|(_, n)| n.is_zero()) {
                    line.cells[i].tone = "same";
                }
            }
        }
    }
    for ((line, name), gain) in g.rows.iter_mut().zip(names).zip(gains) {
        line.name = name;
        line.cells.insert(value + 1, gain);
        let percent = &mut line.cells[value + 2];
        if let Some((n, shown)) = &mut percent.number {
            let n = Decimal::from_python_str(n).unwrap_or(Decimal::ZERO);
            if n.is_zero() {
                *percent = Cell::default();
            } else {
                *shown = format!("{}%", rows.signed(n, ""));
                percent.tone = grid::tone(n);
            }
        }
    }
    g.columns.insert(value + 1, head("gain", w.gain, true));
    if let Some(i) = g.columns.iter().position(|c| c.key == "account") {
        for line in &mut g.rows {
            let cell = &mut line.cells[i];
            if let Some(t) = cell.text.first() {
                cell.label = book.label(&t.text, w).to_owned();
            }
        }
    }
    for c in &mut g.columns {
        c.name = match &*c.key {
            "account" => w.account,
            "units" => w.quantity,
            "cost" => w.unit_cost,
            "average_cost" => w.average_cost,
            "price" => w.price,
            "book_value" => w.book_value,
            "market_value" => w.market_value,
            "unrealized_profit_pct" => w.gain_percent,
            "acquisition_date" => w.bought,
            _ => continue,
        }
        .to_owned();
    }
    page.grid = Some(g);
}
