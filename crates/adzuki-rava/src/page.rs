//! The report pages: a request's parameters, the reports they ask for, and the rows the template shows.

use std::collections::BTreeSet;

use adzuki_core::data::{Directive, Kind};
use adzuki_core::{Date, Decimal};
use adzuki_diag::Lang;
use adzuki_engine::EntryId;
use adzuki_report::Filtered;
use adzuki_report::filter::{FilterError, Filters};
use adzuki_report::inventory::{Conversion, Totals};
use adzuki_report::tree::TreeNode;
use adzuki_view::figures::{self, Cell, Figures, Gain as Gained, StatKind, shorten};
use adzuki_view::period::chosen_interval;
pub use adzuki_view::period::{interval_name, neighbor, time_of};
use adzuki_view::statement::{self as view, ColumnKind, Mark, Problem, Report, Shown, Statement};
use askama::Template;

use crate::Response;
use crate::book::Book;
use crate::money;
use crate::sheet::{Block, Line, Sheet};
use crate::url;
use crate::words::{self, Words};
use crate::{account, finding, forms, journal, links, lists, overview, plan, queries};
use crate::{history, papers, sheet};

const REPORTS: [Report; 3] = [
    Report::IncomeStatement,
    Report::BalanceSheet,
    Report::TrialBalance,
];

fn report_path(r: Report) -> &'static str {
    match r {
        Report::IncomeStatement => "/income-statement/",
        Report::BalanceSheet => "/balance-sheet/",
        Report::TrialBalance => "/trial-balance/",
    }
}

fn report_at(path: &str) -> Option<Report> {
    REPORTS.into_iter().find(|r| report_path(*r) == path)
}

fn report_name(r: Report, w: &Words) -> &'static str {
    match r {
        Report::IncomeStatement => w.income_statement,
        Report::BalanceSheet => w.balance_sheet,
        Report::TrialBalance => w.trial_balance,
    }
}

/// An amount: rounded for reading, exact in `data-n`.
pub struct Amount {
    pub exact: Decimal,
    pub text: String,
    pub currency: String,
    /// Whether to write the currency too: nothing beside it says it.
    pub named: bool,
    /// The value less the cost, at market value.
    pub gain: Option<Gain>,
}

pub struct Gain {
    pub exact: Decimal,
    pub text: String,
    /// Whether the owner is better off: more in an account kept as debits, less in one kept as credits.
    pub good: bool,
}

pub struct Row {
    pub account: String,
    pub name: String,
    pub href: Option<String>,
    /// How deep it is indented, up to what the styles have.
    pub depth: usize,
    /// The account's own postings, apart from its subaccounts'.
    pub own: bool,
    pub parent: bool,
    /// By main currency.
    pub cells: Vec<Option<Amount>>,
    /// The length of its bar, in percent of the longest.
    pub share: f64,
    /// The color of its bar: a category's place from 1, the accent (0) or grey.
    pub color: usize,
    pub dot: Option<Dot>,
    /// For each level down to its own, whether that account there has another after it: the lines of the tree.
    pub lines: Vec<bool>,
}

/// How an account that asks for it stands: a colored dot, and in words.
pub struct Dot {
    pub class: &'static str,
    pub name: &'static str,
}

/// A root account: its name and total, and the accounts under it.
pub struct Section {
    pub account: String,
    pub title: String,
    pub href: Option<String>,
    /// Whether its currencies share a column.
    pub stacked: bool,
    pub total: Vec<Option<Amount>>,
    pub rows: Vec<Row>,
    pub gains: bool,
}

/// The currencies without a column in the sections: a total for each, and the accounts that make it.
struct Others {
    columns: Vec<String>,
    rows: Vec<OtherRow>,
}

struct OtherRow {
    account: String,
    name: String,
    href: Option<String>,
    currency: String,
    parent: bool,
    cells: Vec<Option<Amount>>,
}

/// A headline number, in each main currency.
pub struct Stat {
    pub key: &'static str,
    pub name: String,
    pub amounts: Vec<Amount>,
    /// Those in other currencies that the first is made of.
    pub parts: Vec<Amount>,
    /// What it holds in currencies it neither shows nor counts in, said beside it so none is lost.
    pub besides: Vec<Amount>,
    /// The change since the period before.
    pub change: Vec<Amount>,
}

impl Stat {
    /// Of more currencies than have a place side by side, the first and those there is something in.
    pub fn short(mut self) -> Self {
        shorten(&mut self.amounts, |a| a.exact);
        shorten(&mut self.change, |a| a.exact);
        self
    }
}

/// What a chart draws, as a table: the script reads the places from it, and shows its text.
pub struct Points {
    pub kind: &'static str,
    pub currency: String,
    pub interval: &'static str,
    /// Whether income is kept as a negative number.
    pub booked: bool,
    pub columns: Vec<Column>,
    pub rows: Vec<Point>,
    /// The categories' and sources' sums over the whole period.
    pub sums: Vec<Amount>,
    /// The income, the expenses and what is left of the whole period.
    pub flow: Vec<Amount>,
}

pub struct Column {
    pub key: &'static str,
    pub name: String,
    pub account: String,
    pub color: usize,
}

pub struct Point {
    pub name: String,
    /// The page of this interval alone.
    pub href: String,
    pub cells: Vec<Amount>,
}

pub struct Link {
    pub name: String,
    pub href: String,
    pub current: bool,
    /// How many there are, when that needs saying.
    pub count: usize,
}

pub struct Group {
    pub name: &'static str,
    pub links: Vec<Link>,
}

pub struct Choice {
    pub value: String,
    pub name: String,
    pub selected: bool,
}

/// What is around every page: the navigation and the filters.
pub struct Shell<'a> {
    pub today: Date,
    /// Whether the ledger is kept in a browser, where there is no git.
    pub local: bool,
    pub github: bool,
    pub pending: usize,
    pub errors: usize,
    pub currencies: String,
    /// Whether amounts are hidden.
    pub veiled: bool,
    /// Where the page is put if it is wanted without its HTML.
    pub tray: Option<&'a sheet::Tray>,
    pub title: &'a str,
    /// The other ledgers served.
    pub others: Vec<(String, String)>,
    pub base: &'a str,
    pub version: usize,
    /// Whether a changed ledger is shown without asking.
    pub reload: bool,
    pub dot: Option<Dot>,
    /// Where a new entry is written.
    pub add: Option<Link>,
    /// What a request that writes has to bring.
    pub token: &'a str,
    /// The folders documents go in, a line each.
    pub folders: String,
    pub heading: String,
    /// The accounts above the page's own.
    pub above: Vec<Link>,
    pub range: Option<String>,
    pub nav: Vec<Group>,
    pub path: String,
    /// What the form keeps besides its fields.
    pub hidden: Vec<(&'static str, String)>,
    pub time: String,
    /// The period shown while none is asked for.
    pub shown: String,
    pub account: String,
    pub filter: String,
    pub conversions: Vec<Choice>,
    pub intervals: Vec<Choice>,
    /// The periods before and after, when the time is a year, a quarter or a month.
    pub before: Option<String>,
    pub after: Option<String>,
    pub years: Vec<u16>,
    pub accounts: &'a BTreeSet<String>,
    pub problem: Option<String>,
    pub unread: &'a [String],
    /// Whether the time and the filters have a say in what the page shows.
    pub timed: bool,
    pub filtered: bool,
    /// Whether the page is shown for an incomplete ledger too.
    pub always: bool,
}

#[derive(Template)]
#[template(path = "report.html")]
struct Page<'a> {
    w: &'a Words,
    shell: Shell<'a>,
    /// How many of the sections, or which roots, stand in the first column.
    leading: Vec<String>,
    /// The period before, which the changes are since.
    since: Option<String>,
    stats: Vec<Stat>,
    points: Vec<Points>,
    sections: Vec<Section>,
    /// The currencies, where one table over the whole width has a column for each: more than two side by side leave the
    /// names no room in half of it.
    columns: Vec<String>,
    others: Option<Others>,
    budgets: Vec<Budgeted>,
}

/// An account with a budget in the period, and what was spent of it.
struct Budgeted {
    account: String,
    name: String,
    href: Option<String>,
    spent: Amount,
    budget: Amount,
    left: Amount,
    /// What was spent in other currencies with no price to count it in the budget's.
    uncounted: Vec<Amount>,
    /// How much of the bar is full, of 100.
    share: String,
    over: bool,
    /// Whether the budget says its currency: only where the budgets aren't all in one.
    named: bool,
}

impl Shell<'_> {
    /// Whether less than everything is shown, or it is shown at other than cost: what the closed filters say.
    pub fn narrowed(&self) -> bool {
        !self.account.is_empty()
            || !self.filter.is_empty()
            || self.conversions.iter().skip(1).any(|c| c.selected)
    }
}

impl Page<'_> {
    /// Whether the other currencies have too many columns for half the width.
    fn wide_others(&self) -> bool {
        !self.columns.is_empty() || self.others.as_ref().is_some_and(|o| o.columns.len() > 3)
    }

    /// The sections of one of the two columns.
    fn stack(&self, first: bool) -> impl Iterator<Item = &Section> {
        (self.sections.iter()).filter(move |s| self.leading.contains(&s.account) == first)
    }

    fn sheet(&self) -> Sheet {
        let currencies: Vec<String> = match self.stats.first() {
            Some(s) if self.columns.is_empty() => {
                s.amounts.iter().map(|a| a.currency.clone()).collect()
            }
            _ => self.columns.clone(),
        };
        let w = self.w;
        let mut blocks: Vec<Block> = (self.sections.iter())
            .map(|s| sheet::section(s, &currencies, w.gain))
            .collect();
        if !self.budgets.is_empty() {
            let line = |b: &Budgeted| Line {
                cells: vec![
                    b.name.clone(),
                    format!("{} {}", b.spent.text, b.spent.currency),
                    b.budget.text.clone(),
                    b.left.text.clone(),
                ],
                key: format!("{} {}", b.account, b.budget.currency),
                href: b.href.clone(),
                ..Line::default()
            };
            blocks.push(Block {
                title: w.budget.to_owned(),
                heads: vec![
                    sheet::wide(""),
                    sheet::head(w.expenses, true),
                    sheet::head(w.budget, true),
                    sheet::head(w.left, true),
                ],
                rows: self.budgets.iter().map(line).collect(),
                ..Block::default()
            });
        }
        if let Some(o) = &self.others {
            let line = |r: &OtherRow| {
                let cell =
                    |a: &Option<Amount>| a.as_ref().map_or(String::new(), |a| a.text.clone());
                Line {
                    cells: std::iter::once(r.name.clone())
                        .chain(r.cells.iter().map(cell))
                        .collect(),
                    depth: usize::from(!r.parent),
                    parent: r.parent,
                    key: format!("{} {}", r.currency, r.account),
                    href: r.href.clone(),
                    ..Line::default()
                }
            };
            blocks.push(Block {
                title: w.other_currencies.to_owned(),
                heads: std::iter::once(sheet::wide(""))
                    .chain(o.columns.iter().map(|c| sheet::head(c, true)))
                    .collect(),
                rows: o.rows.iter().map(line).collect(),
                ..Block::default()
            });
        }
        Sheet {
            since: self.since.clone(),
            figures: sheet::figures(&self.stats),
            blocks,
            ..Sheet::default()
        }
    }
}

/// What a path shows.
pub enum Place {
    Report(Report),
    Account(String),
    Journal,
    Tool(Tool),
    /// A query's result, as an Excel workbook or as CSV.
    Download {
        xlsx: bool,
    },
    /// A document's file.
    Document,
    /// The entries shown, as a ledger.
    Export,
    /// One entry: its source, and what it did.
    Entry(EntryId),
}

/// The pages that aren't a report or a journal.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Overview,
    Payees,
    Statistics,
    Documents,
    Events,
    Holdings,
    Prices,
    Query,
    Options,
    Errors,
    Add,
    Editor,
    Import,
    Plan,
    History,
    Sync,
    Claims,
    People,
    Accounts,
}

impl Tool {
    const ALL: [Self; 19] = [
        Self::Overview,
        Self::Payees,
        Self::Statistics,
        Self::Documents,
        Self::Events,
        Self::Holdings,
        Self::Prices,
        Self::Query,
        Self::Options,
        Self::Errors,
        Self::Add,
        Self::Editor,
        Self::Import,
        Self::Plan,
        Self::History,
        Self::Sync,
        Self::Claims,
        Self::People,
        Self::Accounts,
    ];

    fn path(self) -> &'static str {
        match self {
            Self::Overview => "/overview/",
            Self::Payees => "/payees/",
            Self::Statistics => "/statistics/",
            Self::Documents => "/documents/",
            Self::Events => "/events/",
            Self::Holdings => "/holdings/",
            Self::Prices => "/prices/",
            Self::Query => "/query/",
            Self::Options => "/options/",
            Self::Errors => "/errors/",
            Self::Add => "/add/",
            Self::Editor => "/editor/",
            Self::Import => "/import/",
            Self::Plan => "/planning/",
            Self::History => "/history/",
            Self::Sync => "/sync/",
            Self::Claims => "/claims/",
            Self::People => "/people/",
            Self::Accounts => "/accounts/",
        }
    }

    fn name(self, w: &Words) -> &'static str {
        match self {
            Self::Overview => w.overview,
            Self::Payees => w.payees,
            Self::Statistics => w.statistics,
            Self::Documents => w.documents,
            Self::Events => w.events,
            Self::Holdings => w.holdings,
            Self::Prices => w.prices,
            Self::Query => w.query,
            Self::Options => w.options,
            Self::Errors => w.errors_page,
            Self::Add => w.add,
            Self::Editor => w.editor,
            Self::Import => w.import,
            Self::Plan => w.planning,
            Self::History => w.history,
            Self::Sync => w.sync,
            Self::Claims => w.claims,
            Self::People => w.people,
            Self::Accounts => w.accounts,
        }
    }
}

impl Place {
    pub fn at(path: &str) -> Option<Self> {
        match path {
            JOURNAL => return Some(Self::Journal),
            queries::CSV => return Some(Self::Download { xlsx: false }),
            queries::XLSX => return Some(Self::Download { xlsx: true }),
            "/document/" => return Some(Self::Document),
            journal::EXPORT => return Some(Self::Export),
            _ => {}
        }
        if let Some(t) = Tool::ALL.into_iter().find(|t| t.path() == path) {
            return Some(Self::Tool(t));
        }
        if let Some(name) = path.strip_prefix("/account/") {
            let name = url::path_part(name.strip_suffix('/')?);
            return (!name.is_empty()).then_some(Self::Account(name));
        }
        if let Some(id) = path.strip_prefix("/entry/") {
            return Some(Self::Entry(EntryId(id.strip_suffix('/')?.parse().ok()?)));
        }
        report_at(path).map(Self::Report)
    }

    pub fn path(&self) -> String {
        match self {
            Self::Report(r) => report_path(*r).to_owned(),
            Self::Account(a) => account_path(a),
            Self::Journal => JOURNAL.to_owned(),
            Self::Tool(t) => t.path().to_owned(),
            Self::Entry(id) => entry_path(*id),
            Self::Download { .. } | Self::Document | Self::Export => String::new(),
        }
    }
}

pub const JOURNAL: &str = "/journal/";

pub fn entry_path(id: EntryId) -> String {
    format!("/entry/{}/", id.0)
}

pub fn account_path(name: &str) -> String {
    format!("/account/{}/", url::encode(name))
}

/// What a request asks for: the filters every page keeps, and what one page shows of its own.
#[derive(Clone)]
pub struct Ask {
    /// What the ledger's addresses begin with.
    pub base: String,
    pub today: Date,
    pub time: String,
    pub account: String,
    pub filter: String,
    /// The journal's own search.
    pub search: String,
    /// The month its calendar shows, if it is open.
    pub month: String,
    pub conversion: String,
    pub interval: String,
    pub view: View,
    /// Whether a journal starts with the oldest entry.
    pub oldest: bool,
    pub page: usize,
    /// The query page's query.
    pub query: String,
    /// What the holdings are grouped by.
    pub by: String,
    /// The prices charted, `BASE/QUOTE`.
    pub pair: String,
}

/// What an account's page lists.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum View {
    Journal,
    Changes,
    Balances,
}

impl View {
    pub fn key(self) -> &'static str {
        match self {
            Self::Journal => "",
            Self::Changes => "changes",
            Self::Balances => "balances",
        }
    }
}

impl Ask {
    fn new(query: &str, base: &str, today: Date) -> Self {
        let get = |k| url::get(query, k);
        let conversion = get("conversion");
        Self {
            base: base.to_owned(),
            today,
            time: get("time"),
            account: get("account"),
            filter: get("filter"),
            search: get("search"),
            month: get("month"),
            conversion: if conversion.is_empty() {
                "at_cost".to_owned()
            } else {
                conversion
            },
            interval: get("interval"),
            view: match &*get("view") {
                "changes" => View::Changes,
                "balances" => View::Balances,
                _ => View::Journal,
            },
            oldest: get("order") == "asc",
            page: get("page").parse().unwrap_or(1),
            query: get("query_string"),
            by: get("by"),
            pair: get("pair"),
        }
    }

    /// A page with these filters, and what it shows of its own.
    pub fn link(&self, path: &str, own: &[(&str, &str)]) -> String {
        self.link_at(path, &self.time, &self.filter, own)
    }

    pub fn link_at(&self, path: &str, time: &str, filter: &str, own: &[(&str, &str)]) -> String {
        let mut all = vec![
            ("time", time),
            ("account", &*self.account),
            ("filter", filter),
            ("conversion", self.conversion_asked()),
            ("interval", &self.interval),
        ];
        if path.starts_with(JOURNAL) && !own.iter().any(|(k, _)| *k == "search") {
            all.push(("search", &self.search));
        }
        all.extend(own);
        format!("{}{path}{}", self.base, url::query(&all))
    }

    /// The filters every page keeps.
    pub fn params(&self) -> Vec<(&'static str, String)> {
        vec![
            ("time", self.time.clone()),
            ("account", self.account.clone()),
            ("filter", self.filter.clone()),
            ("conversion", self.conversion_asked().to_owned()),
            ("interval", self.interval.clone()),
        ]
    }

    /// The conversion, unless it is the usual one.
    pub fn conversion_asked(&self) -> &str {
        if self.conversion == "at_cost" {
            ""
        } else {
            &self.conversion
        }
    }

    pub fn to_account(&self, name: &str) -> String {
        self.link(&account_path(name), &[])
    }

    pub fn order(&self) -> &'static str {
        if self.oldest { "asc" } else { "" }
    }

    /// This page's own parameters, but for where in the list it is.
    pub fn own(&self, place: &Place) -> Vec<(&'static str, String)> {
        let mut own = Vec::new();
        if matches!(place, Place::Account(_)) && self.view != View::Journal {
            own.push(("view", self.view.key().to_owned()));
        }
        let one = match place {
            Place::Tool(Tool::Query) => ("query_string", &self.query),
            Place::Tool(Tool::Holdings) => ("by", &self.by),
            Place::Tool(Tool::Prices) => ("pair", &self.pair),
            _ => ("", &self.query),
        };
        if !one.0.is_empty() && !one.1.is_empty() {
            own.push((one.0, one.1.clone()));
        }
        if matches!(place, Place::Journal) && !self.month.is_empty() {
            own.push(("month", self.month.clone()));
        }
        if matches!(place, Place::Account(_) | Place::Journal) && self.oldest {
            own.push(("order", self.order().to_owned()));
        }
        own
    }
}

pub fn html(status: u16, page: &impl Template) -> Response {
    match page.render() {
        Ok(html) if money::veiled() => {
            let html = money::without_figures(&html);
            Response::new(status, "text/html; charset=utf-8", html)
        }
        Ok(html) => Response::new(status, "text/html; charset=utf-8", html),
        Err(_) => Response::text(500, "Internal error"),
    }
}

/// Where a ledger's pages are among the server's.
pub struct Site<'a> {
    /// Whether amounts are hidden.
    pub veiled: bool,
    pub kept: Option<usize>,
    /// Whether prices can be asked for.
    pub quotes: bool,
    pub github: bool,
    pub tray: Option<&'a sheet::Tray>,
    pub base: &'a str,
    /// The other ledgers' names and first pages.
    pub others: Vec<(String, String)>,
    /// Changes when the ledger does.
    pub version: usize,
    pub cache: Option<&'a adzuki_papers::Cache>,
    /// The documents taken away, and the ledger they are of.
    pub bin: Option<(&'a crate::bin::Bin, String)>,
    pub token: &'a str,
    /// The language the browser keeps, if one was chosen.
    pub chosen: Option<Lang>,
}

pub fn render(
    book: &Book,
    place: &Place,
    query: &str,
    lang: Lang,
    today: Date,
    site: Site,
) -> Response {
    let w = words::of(lang);
    let mut ask = Ask::new(query, site.base, today);
    if !matches!(place, Place::Journal | Place::Export) {
        ask.search.clear();
    }
    let ask = ask;
    let chosen = || {
        let all = filters(&ask.account, &ask.filter, w)?;
        Ok(all.with_search(finding::search(book, &ask.search, today)))
    };
    match place {
        Place::Document => {
            let name = url::get(query, "name");
            // the ledger's own documents, by the whole path it has for them: no other path is ever read
            let known = book.documents.iter().any(|(_, f)| *f == name)
                || crate::import::files(book).contains(&name);
            let page = url::get(query, "page");
            return if known && !page.is_empty() {
                Response::pictured(&name, &page)
            } else if known {
                Response::document(&name)
            } else {
                Response::text(404, "Not found")
            };
        }
        Place::Download { .. } | Place::Export => {
            if !book.ledger.unread.is_empty() {
                return Response::text(400, w.incomplete);
            }
            return match filtered(book, &ask.time, chosen(), (w, today)) {
                Ok(f) => match place {
                    Place::Download { xlsx } => queries::download(book, w, &f, &ask, *xlsx),
                    _ => journal::export(book, &f),
                },
                Err(e) => Response::text(400, &e),
            };
        }
        _ => {}
    }
    let _veil = money::Veil::new(site.veiled);
    let path = place.path();
    let own = ask.own(place);
    let own_refs: Vec<(&str, &str)> = own.iter().map(|(k, v)| (*k, &**v)).collect();
    let here = |time: &str| ask.link_at(&path, time, &ask.filter, &own_refs);
    // the overview is of this month unless told
    let shown = if ask.time.is_empty() && matches!(place, Place::Tool(Tool::Overview)) {
        format!("{:04}-{:02}", today.year, today.month)
    } else {
        ask.time.clone()
    };
    let near = |step| neighbor(&shown, step).map(|t| here(&t));
    let reports = REPORTS.into_iter().map(|r| Link {
        name: report_name(r, w).to_owned(),
        href: ask.link(report_path(r), &[]),
        current: matches!(place, Place::Report(x) if *x == r),
        count: 0,
    });
    let journal = Link {
        name: w.journal.to_owned(),
        href: ask.link(JOURNAL, &[]),
        current: matches!(place, Place::Journal),
        count: 0,
    };
    let over_time = match place {
        Place::Report(r) => *r != Report::TrialBalance,
        Place::Account(_) => true,
        _ => false,
    };
    let tool = match place {
        Place::Tool(t) => Some(*t),
        _ => None,
    };
    let tools = |all: &[Tool]| -> Vec<Link> {
        let link = |t: &Tool| Link {
            name: t.name(w).to_owned(),
            href: ask.link(t.path(), &[]),
            current: tool == Some(*t),
            count: match t {
                Tool::Errors => book.ledger.errors.len(),
                Tool::Events => upcoming(book, today),
                Tool::Plan => plan::due(book, today),
                _ => 0,
            },
        };
        all.iter().map(link).collect()
    };
    let dues: Vec<Tool> = crate::dues::kept(book);
    let writes = matches!(
        tool,
        Some(
            Tool::Add
                | Tool::Editor
                | Tool::Import
                | Tool::Plan
                | Tool::Claims
                | Tool::People
                | Tool::Accounts
        )
    ) || matches!(place, Place::Entry(_));
    let whole = writes
        || matches!(
            tool,
            Some(Tool::Errors | Tool::Options | Tool::History | Tool::Sync)
        );
    let by_entry = !whole && tool != Some(Tool::Prices);
    let mut hidden = own.clone();
    if !ask.search.is_empty() {
        hidden.push(("search", ask.search.clone()));
    }
    let sums = matches!(tool, Some(Tool::Overview | Tool::Payees));
    if !sums && (tool.is_some() || writes) {
        // these pages show amounts as they are, but the next one may not
        let kept = [
            ("conversion", ask.conversion_asked()),
            ("interval", &ask.interval),
            ("time", if whole { &ask.time } else { "" }),
            ("account", if by_entry { "" } else { &ask.account }),
            ("filter", if by_entry { "" } else { &ask.filter }),
        ];
        let kept = kept.into_iter().filter(|(_, v)| !v.is_empty());
        hidden.extend(kept.map(|(k, v)| (k, v.to_owned())));
    }
    let mut shell = Shell {
        today,
        local: site.kept.is_some(),
        github: site.github,
        pending: site.kept.unwrap_or_default(),
        errors: book.ledger.errors.len(),
        currencies: book.operating_currencies.join(", "),
        veiled: site.veiled,
        tray: site.tray,
        title: &book.title,
        heading: match place {
            Place::Report(r) => report_name(*r, w).to_owned(),
            Place::Account(a) => book.label(a, w).to_owned(),
            Place::Journal => w.journal.to_owned(),
            Place::Entry(_) => w.entry.to_owned(),
            _ => tool.map_or("", |t| t.name(w)).to_owned(),
        },
        above: match place {
            Place::Account(a) => a
                .match_indices(':')
                .map(|(i, _)| Link {
                    name: book.label(&a[..i], w).to_owned(),
                    href: ask.to_account(&a[..i]),
                    current: false,
                    count: 0,
                })
                .collect(),
            _ => Vec::new(),
        },
        range: None,
        nav: vec![
            Group {
                name: w.reports,
                links: (tools(&[Tool::Overview]).into_iter())
                    .chain(reports)
                    .chain(tools(&[Tool::Payees, Tool::Statistics]))
                    .collect(),
            },
            Group {
                name: w.entries,
                links: std::iter::once(journal)
                    .chain(tools(&[
                        Tool::Accounts,
                        Tool::Plan,
                        Tool::Documents,
                        Tool::Events,
                    ]))
                    .chain(tools(&dues))
                    .chain(tools(&[Tool::Import]))
                    .collect(),
            },
            Group {
                name: w.investments,
                links: tools(&[Tool::Holdings, Tool::Prices]),
            },
            Group {
                name: w.tools,
                links: tools(&[
                    Tool::Editor,
                    Tool::Query,
                    Tool::History,
                    Tool::Sync,
                    Tool::Options,
                    Tool::Errors,
                ]),
            },
        ],
        path: format!("{}{path}", ask.base),
        others: site.others,
        base: site.base,
        version: site.version,
        reload: book.fava.auto_reload,
        dot: None,
        add: tools(&[Tool::Add]).pop(),
        token: site.token,
        folders: crate::edit::document_folders(book).join("\n"),
        hidden,
        conversions: if !sums && (tool.is_some() || writes) {
            Vec::new()
        } else {
            conversions(book, &ask.conversion, w)
        },
        intervals: if over_time {
            intervals(&ask.interval, w)
        } else {
            Vec::new()
        },
        before: near(-1),
        after: near(1),
        years: book.years(),
        accounts: &book.accounts,
        problem: None,
        unread: &book.ledger.unread,
        timed: !whole,
        filtered: by_entry,
        always: whole && tool != Some(Tool::Plan),
        time: ask.time.clone(),
        shown: if shown.is_empty() {
            w.time.to_owned()
        } else {
            shown.clone()
        },
        account: ask.account.clone(),
        filter: ask.filter.clone(),
    };
    if let Some(count) = site.kept {
        // the ledger is in the browser: there is no git there
        let tools = shell.nav.last_mut().expect("there are groups");
        let git = [Tool::History.name(w), Tool::Sync.name(w)];
        tools.links.retain(|l| !git.contains(&&*l.name));
        tools.links.push(Link {
            name: if site.github { w.sync } else { w.kept_here }.to_owned(),
            href: "/open/".to_owned(),
            current: false,
            count,
        });
    }
    let own_links = links::sidebar(&book.links, &ask, place);
    if !own_links.is_empty() {
        shell.nav.push(Group {
            name: w.links,
            links: own_links,
        });
    }
    if let Place::Account(a) = place {
        shell.dot = Rows::plain(book, w, &ask).dot(a);
    }
    if site.veiled && place.is_covered() {
        shell.timed = false;
        shell.filtered = false;
        shell.conversions.clear();
        shell.always = true;
        return html(200, &Covered { w, shell });
    }
    let filtered_at = |time: &str| filtered(book, time, chosen(), (w, today));
    let mut status = 200;
    // an incomplete ledger's totals are wrong: none is shown (deviation 21)
    let f = if book.ledger.unread.is_empty() {
        match filtered_at(&shown) {
            Ok(f) => {
                let range = f.range.map(|r| (r.begin, r.end_inclusive()));
                shell.range = range.map(|(a, b)| format!("{a} – {b}"));
                Some(f)
            }
            Err(problem) => {
                shell.problem = Some(problem);
                status = 400;
                None
            }
        }
    } else {
        None
    };
    let before = || {
        let t = neighbor(&ask.time, -1)?;
        let f = filtered_at(&t).ok()?;
        Some((t, f))
    };
    let conversion = Conversion::parse(&ask.conversion);
    let asked = f.as_ref().map(|f| Asked {
        ask: &ask,
        shown: Shown {
            conversion,
            interval: chosen_interval(&ask.interval, f),
        },
        href: &here,
    });
    let seen = f.as_ref().zip(asked.as_ref());
    match place {
        Place::Report(report) => {
            let mut page = Page {
                w,
                shell,
                leading: Vec::new(),
                since: None,
                stats: Vec::new(),
                points: Vec::new(),
                sections: Vec::new(),
                columns: Vec::new(),
                others: None,
                budgets: Vec::new(),
            };
            if let Some((f, asked)) = seen {
                let s = view::of(&book.facts, *report, f, &asked.shown, before, (lang, today));
                let rows = Rows {
                    book,
                    end: None,
                    w,
                    ask: &ask,
                    main: s.main.clone(),
                    sorted: false,
                };
                fill(&mut page, &rows, asked, s);
            }
            sheet::give(status, &page, &page.shell, || page.sheet())
        }
        Place::Account(name) => account::render(book, name, w, shell, status, seen, &|| before()),
        Place::Journal => {
            let of = chosen().ok();
            journal::render(book, w, shell, status, seen, of.as_ref())
        }
        Place::Entry(id) => forms::entry(book, *id, w, shell, &ask),
        Place::Tool(tool) => match tool {
            Tool::Overview => {
                overview::render(book, w, shell, status, seen, (&shown, &filtered_at))
            }
            Tool::Payees => overview::payees(book, w, shell, status, seen),
            Tool::Statistics => lists::statistics(book, w, shell, status, seen, today),
            Tool::Documents => {
                papers::render(book, w, shell, status, seen, query, (site.cache, site.bin))
            }
            Tool::Events => lists::events(w, shell, status, f.as_ref()),
            Tool::Prices => lists::prices(book, w, shell, status, f.as_ref(), &ask, site.quotes),
            Tool::Holdings => queries::holdings(book, w, shell, status, seen, &ask),
            Tool::Query => queries::query(book, w, shell, status, seen, &ask),
            Tool::Options => lists::options(book, w, shell, site.chosen, ask.today),
            Tool::Errors => lists::errors(book, w, shell, &ask, lang),
            Tool::Add => {
                let mut response = forms::add(book, w, shell, today);
                response.framed = url::get(query, "panel") == "1";
                response
            }
            Tool::Editor => forms::editor(book, w, shell, query),
            Tool::Import => crate::import::render(book, w, shell, &ask, query),
            Tool::Plan => plan::render(book, w, shell, &ask, lang),
            Tool::History => history::render(book, w, shell, &ask, query),
            Tool::Sync => crate::sync::render(book, w, shell, &ask),
            Tool::Claims => crate::dues::claims(book, w, shell, &ask, query),
            Tool::People => crate::dues::people(book, w, shell, &ask),
            Tool::Accounts => crate::accounts::render(book, w, shell, &ask),
        },
        Place::Download { .. } | Place::Document | Place::Export => {
            Response::text(404, "Not found")
        }
    }
}

/// In place of a page that is mostly amounts, or a form to be sent back with them, while they are hidden.
#[derive(Template)]
#[template(path = "covered.html")]
struct Covered<'a> {
    w: &'a Words,
    shell: Shell<'a>,
}

impl Place {
    /// Whether it isn't shown at all while amounts are hidden.
    fn is_covered(&self) -> bool {
        match self {
            Self::Entry(_) => true,
            Self::Tool(t) => matches!(
                t,
                Tool::Query
                    | Tool::Errors
                    | Tool::Editor
                    | Tool::Import
                    | Tool::Plan
                    | Tool::History
                    | Tool::Sync
                    | Tool::Claims
                    | Tool::People
            ),
            _ => false,
        }
    }
}

/// How many events the next days have.
fn upcoming(book: &Book, today: Date) -> usize {
    let days = |d: Date| d.ordinal() - today.ordinal();
    let soon = |d: &&std::sync::Arc<Directive>| {
        matches!(d.kind, Kind::Event { .. })
            && (0..i64::from(book.fava.upcoming_events)).contains(&days(d.date))
    };
    book.ledger.directives.iter().filter(soon).count()
}

/// The entries the page is about, or what is wrong with what was asked.
pub fn filtered<'a>(
    book: &'a Book,
    time: &str,
    filters: Result<Filters, String>,
    (w, today): (&Words, Date),
) -> Result<Filtered<'a>, String> {
    view::filtered(&book.ledger, &book.facts, time, &filters?, today).map_err(|e| said(e, w))
}

/// The entries a request asks for, of any time.
pub fn filters(account: &str, filter: &str, w: &Words) -> Result<Filters, String> {
    view::filters(account, filter).map_err(|e| said(e, w))
}

fn said(problem: Problem, w: &Words) -> String {
    match problem {
        Problem::Incomplete(_) => w.incomplete.to_owned(),
        Problem::Time => w.bad_time.to_owned(),
        Problem::Filter(FilterError::Unexpected(t)) => format!("{} {t}", w.bad_filter),
        Problem::Filter(FilterError::End) => w.filter_end.to_owned(),
        Problem::Filter(FilterError::Pattern(p)) => format!("{} {p}", w.bad_pattern),
    }
}

fn conversions(book: &Book, chosen: &str, w: &Words) -> Vec<Choice> {
    let named = [
        ("at_cost", w.at_cost),
        ("at_value", w.at_value),
        ("units", w.units),
    ];
    let mut all: Vec<(String, String)> = named
        .iter()
        .map(|(v, n)| ((*v).to_owned(), (*n).to_owned()))
        .collect();
    let currencies = if book.fava.conversion_currencies.is_empty() {
        &book.operating_currencies
    } else {
        &book.fava.conversion_currencies
    };
    all.extend(currencies.iter().map(|c| (c.clone(), c.clone())));
    if !all.iter().any(|(v, _)| v == chosen) {
        all.push((chosen.to_owned(), chosen.to_owned()));
    }
    all.into_iter()
        .map(|(value, name)| Choice {
            selected: value == chosen,
            value,
            name,
        })
        .collect()
}

fn intervals(chosen: &str, w: &Words) -> Vec<Choice> {
    let all = [
        ("", w.auto),
        ("year", w.by_year),
        ("quarter", w.by_quarter),
        ("month", w.by_month),
        ("week", w.by_week),
        ("day", w.by_day),
    ];
    let choice = |(value, name): (&str, &str)| Choice {
        value: value.to_owned(),
        name: name.to_owned(),
        selected: value == chosen,
    };
    all.into_iter().map(choice).collect()
}

pub struct Asked<'a> {
    pub ask: &'a Ask,
    pub shown: Shown,
    /// The page with another time.
    pub href: &'a dyn Fn(&str) -> String,
}

/// The page of a report: what it says, in words and with links.
fn fill(page: &mut Page, rows: &Rows, asked: &Asked, s: Statement) {
    if s.is_wide() {
        page.columns.clone_from(&s.main);
    }
    page.stats = s.stats.into_iter().map(|x| rows.said(x)).collect();
    page.points = s
        .points
        .into_iter()
        .map(|p| rows.points(p, asked))
        .collect();
    page.sections = s.sections.into_iter().map(|x| rows.section(x)).collect();
    page.others = s.others.map(|o| rows.others(o, s.report));
    page.budgets = rows.budgets(s.budgets);
    page.since = s.since;
    page.leading = s.leading;
}

/// The currencies with a column of their own ([`figures::main_currencies`]).
pub fn main_currencies(book: &Book, roots: &[TreeNode]) -> Vec<String> {
    figures::main_currencies(&book.facts, roots)
}

pub struct Rows<'a> {
    pub book: &'a Book,
    /// The day after the period's last.
    pub end: Option<Date>,
    pub w: &'a Words,
    pub ask: &'a Ask,
    /// The currencies with a column of their own.
    pub main: Vec<String>,
    /// Whether the largest come first, or the accounts in their own order.
    pub sorted: bool,
}

pub use adzuki_view::figures::{find, node, place};

impl<'a> Rows<'a> {
    /// For links and amounts alone, each amount with its currency.
    pub fn plain(book: &'a Book, w: &'a Words, ask: &'a Ask) -> Self {
        Self {
            book,
            end: None,
            w,
            ask,
            main: Vec::new(),
            sorted: false,
        }
    }

    fn figures(&self) -> Figures<'_> {
        Figures {
            ledger: &self.book.ledger,
            facts: &self.book.facts,
            lang: self.w.lang(),
            today: self.ask.today,
            end: self.end,
            main: &self.main,
            sorted: self.sorted,
        }
    }

    /// The account's page, if a posting or an opening names it.
    pub fn href(&self, account: &str) -> Option<String> {
        self.link(account, self.figures().known(account))
    }

    fn link(&self, account: &str, known: bool) -> Option<String> {
        known.then(|| self.ask.to_account(account))
    }

    pub fn dot(&self, account: &str) -> Option<Dot> {
        self.figures().mark(account).map(|m| self.marked(m))
    }

    fn marked(&self, mark: Mark) -> Dot {
        let w = self.w;
        let (class, name) = match mark {
            Mark::Late => ("late", w.out_of_date),
            Mark::Passed => ("good", w.passed),
            Mark::Failed => ("bad", w.failed),
            Mark::Unchecked => ("open", w.unchecked),
        };
        Dot { class, name }
    }

    fn root_name(&self, account: &str) -> String {
        let names = self.book.ledger.options.root_names();
        let w = self.w;
        let ours = [w.assets, w.liabilities, w.equity, w.income, w.expenses];
        let i = names.iter().position(|n| *n == account);
        i.map_or(account, |i| ours[i]).to_owned()
    }

    /// A root account with the accounts under it, its bars on their own scale.
    pub fn section_of(&self, root: &TreeNode) -> Option<Section> {
        self.figures().section(root).map(|s| self.section(s))
    }

    fn section(&self, s: view::Section) -> Section {
        let row = |r: view::Row| Row {
            name: if r.own { self.w.own.to_owned() } else { r.name },
            href: self.link(&r.account, r.known),
            depth: r.depth,
            own: r.own,
            parent: r.parent,
            cells: self.written(r.cells),
            share: r.share,
            color: r.color,
            dot: r.mark.map(|m| self.marked(m)),
            lines: r.lines,
            account: r.account,
        };
        Section {
            title: self.root_name(&s.account),
            href: self.link(&s.account, s.known),
            stacked: false,
            total: self.written(s.total),
            rows: s.rows.into_iter().map(row).collect(),
            gains: s.gains,
            account: s.account,
        }
    }

    /// Whether the account's balance is usually negative ([`Figures::credit`]).
    pub fn credit(&self, account: &str) -> bool {
        self.figures().credit(account)
    }

    pub fn turned(&self, credit: bool) -> bool {
        self.figures().turned(credit)
    }

    fn written(&self, cells: Vec<Option<Cell>>) -> Vec<Option<Amount>> {
        let gain = |g: Gained| Gain {
            text: money::text(&g.amount, true),
            exact: g.amount.exact,
            good: g.good,
        };
        let amount = |c: Cell| Amount {
            gain: c.gain.map(gain),
            ..self.write(c.amount)
        };
        cells.into_iter().map(|c| c.map(amount)).collect()
    }

    fn write(&self, a: figures::Amount) -> Amount {
        Amount {
            exact: a.exact,
            text: money::text(&a, false),
            currency: a.currency,
            named: self.main.len() > 1,
            gain: None,
        }
    }

    fn write_all(&self, all: Vec<figures::Amount>) -> Vec<Amount> {
        all.into_iter().map(|a| self.write(a)).collect()
    }

    fn write_named(&self, all: Vec<figures::Amount>) -> Vec<Amount> {
        let named = |a| Amount {
            named: true,
            ..self.write(a)
        };
        all.into_iter().map(named).collect()
    }

    fn write_signed(&self, all: Vec<figures::Amount>) -> Vec<Amount> {
        let signed = |a: figures::Amount| Amount {
            text: money::text(&a, true),
            ..self.write(a)
        };
        all.into_iter().map(signed).collect()
    }

    pub fn amount(&self, n: Decimal, currency: &str) -> Amount {
        self.write(self.figures().amount(n, currency))
    }

    /// An amount beside others in other currencies.
    pub fn named(&self, n: Decimal, currency: &str) -> Amount {
        Amount {
            named: true,
            ..self.amount(n, currency)
        }
    }

    pub fn signed(&self, n: Decimal, currency: &str) -> String {
        money::text(&self.figures().amount(n, currency), true)
    }

    /// An amount in every main currency, zero where there is none.
    pub fn whole(&self, t: &Totals, credit: bool) -> Vec<Amount> {
        self.write_all(self.figures().whole(t, credit))
    }

    /// The currencies of `t` that neither `shown` nor `parts` has, each with its own amount, the largest first.
    pub fn besides(
        &self,
        t: &Totals,
        credit: bool,
        shown: &[Amount],
        parts: &[Amount],
    ) -> Vec<Amount> {
        let seen = |c: &str| shown.iter().chain(parts).any(|a| a.currency == c);
        self.write_named(self.figures().besides(t, credit, seen))
    }

    pub fn changes(&self, t: &Totals, credit: bool) -> Vec<Amount> {
        self.write_signed(self.figures().whole(t, credit))
    }

    fn said(&self, s: figures::Stat) -> Stat {
        let w = self.w;
        let (key, name) = match s.kind {
            StatKind::Net => ("net", w.net_profit),
            StatKind::Income => ("income", w.income),
            StatKind::Expenses => ("expenses", w.expenses),
            StatKind::Worth => ("worth", w.net_worth),
            StatKind::Assets => ("assets", w.assets),
            StatKind::Liabilities => ("liabilities", w.liabilities),
            StatKind::Gain => ("gain", w.gain),
            StatKind::Total => ("total", w.balance_diff),
        };
        Stat {
            key,
            name: name.to_owned(),
            amounts: if s.kind == StatKind::Gain {
                self.write_signed(s.amounts)
            } else {
                self.write_all(s.amounts)
            },
            parts: Vec::new(),
            besides: self.write_named(s.besides),
            change: self.write_signed(s.change),
        }
    }

    pub fn stat(&self, kind: StatKind, n: &TreeNode, old: Option<&TreeNode>) -> Stat {
        self.said(self.figures().stat(kind, n, old))
    }

    /// The other currencies: each root's total of one in a column, then the accounts' own balances.
    fn others(&self, o: view::Others, report: Report) -> Others {
        let row = |r: view::OtherRow| {
            let parent = r.account.is_empty();
            let name = if parent {
                &r.currency
            } else {
                r.account.split_once(':').map_or(&*r.account, |(_, n)| n)
            };
            OtherRow {
                name: name.to_owned(),
                href: self.link(&r.account, r.known),
                parent,
                cells: (r.cells.into_iter())
                    .map(|c| c.map(|a| self.write(a)))
                    .collect(),
                currency: r.currency,
                account: r.account,
            }
        };
        let last = match report {
            Report::IncomeStatement => self.w.net_profit,
            _ => self.w.total,
        };
        let roots = o.roots.iter().map(|r| self.root_name(r));
        Others {
            columns: roots.chain(o.total.then(|| last.to_owned())).collect(),
            rows: o.rows.into_iter().map(row).collect(),
        }
    }

    /// Income, expenses and the net profit in each interval, the expenses by category and the income by source.
    pub fn flow(
        &self,
        f: &Filtered,
        asked: &Asked,
        income: &TreeNode,
        expenses: &TreeNode,
    ) -> Vec<Points> {
        let all = self.figures().flow(f, &asked.shown, income, expenses);
        all.into_iter().map(|p| self.points(p, asked)).collect()
    }

    /// A chart's numbers, each point leading to the page of its interval alone.
    fn points(&self, p: view::Points, asked: &Asked) -> Points {
        let w = self.w;
        let worth = p.columns.iter().any(|c| c.kind == ColumnKind::Worth);
        let column = |c: view::Column| {
            let (key, name) = match c.kind {
                ColumnKind::Income => ("income", w.income),
                ColumnKind::Expenses => ("expenses", w.expenses),
                ColumnKind::Net => ("net", w.net_profit),
                ColumnKind::Category => ("category", self.book.label(&c.account, w)),
                ColumnKind::OtherExpenses => ("rest", w.other),
                ColumnKind::Source => ("source", self.book.label(&c.account, w)),
                ColumnKind::OtherIncome => ("other-income", w.other),
                ColumnKind::Budget => ("budget", w.budget),
                ColumnKind::Worth => ("worth", w.net_worth),
            };
            Column {
                key,
                name: name.to_owned(),
                color: c.color,
                account: c.account,
            }
        };
        let point = |x: view::Point| {
            let time = time_of(x.range, p.interval);
            Point {
                href: (asked.href)(&time),
                // what there is at the end of it, not in it
                name: if worth {
                    x.range.end_inclusive().to_string()
                } else {
                    time
                },
                cells: self.write_all(x.cells),
            }
        };
        Points {
            kind: if worth { "worth" } else { "flow" },
            interval: interval_name(p.interval),
            booked: p.booked,
            columns: p.columns.into_iter().map(column).collect(),
            rows: p.rows.into_iter().map(point).collect(),
            sums: self.write_all(p.sums),
            flow: self.write_all(p.flow),
            currency: p.currency,
        }
    }

    fn budgets(&self, all: Vec<view::Budgeted>) -> Vec<Budgeted> {
        // one currency is said once, by the page, not on every row
        let one = all
            .windows(2)
            .all(|w| w[0].budget.currency == w[1].budget.currency);
        let root = self.book.ledger.options.root_names()[4];
        let row = |b: view::Budgeted| {
            let name = b.account.strip_prefix(root).unwrap_or("");
            let name = name.trim_start_matches(':');
            Budgeted {
                name: if name.is_empty() {
                    self.w.expenses
                } else {
                    name
                }
                .to_owned(),
                href: self.link(&b.account, b.known),
                spent: self.write(b.spent),
                left: self.write(b.left),
                budget: Amount {
                    named: true,
                    ..self.write(b.budget)
                },
                uncounted: self.write_named(b.uncounted),
                share: format!("{:.1}", b.share),
                over: b.over,
                named: !one,
                account: b.account,
            }
        };
        all.into_iter().map(row).collect()
    }
}
