//! The report pages: a request's parameters, the reports they ask for, and the rows the template shows.

use std::collections::{BTreeMap, BTreeSet};

use adzuki_core::data::{Directive, Kind};
use adzuki_core::{Date, Decimal};
use adzuki_diag::Lang;
use adzuki_engine::EntryId;
use adzuki_report::budgets::Sums;
use adzuki_report::charts::{interval_points, net_worth_points};
use adzuki_report::filter::{FilterError, Filters};
use adzuki_report::inventory::{Conversion, Totals};
use adzuki_report::period::{DateRange, Interval};
use adzuki_report::stats::Standing;
use adzuki_report::tree::{TreeNode, is_under};
use adzuki_report::{Filtered, NET_PROFIT, balance_sheet, income_statement, period, trial_balance};
use askama::Template;

use crate::Response;
use crate::book::Book;
use crate::money;
use crate::sheet::{Block, Line, Sheet};
use crate::url;
use crate::words::{self, Words};
use crate::{account, finding, forms, journal, links, lists, overview, plan, queries};
use crate::{history, papers, sheet};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Report {
    IncomeStatement,
    BalanceSheet,
    TrialBalance,
}

impl Report {
    const ALL: [Self; 3] = [
        Self::IncomeStatement,
        Self::BalanceSheet,
        Self::TrialBalance,
    ];

    fn path(self) -> &'static str {
        match self {
            Self::IncomeStatement => "/income-statement/",
            Self::BalanceSheet => "/balance-sheet/",
            Self::TrialBalance => "/trial-balance/",
        }
    }

    pub fn at(path: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|r| r.path() == path)
    }

    fn name(self, w: &Words) -> &'static str {
        match self {
            Self::IncomeStatement => w.income_statement,
            Self::BalanceSheet => w.balance_sheet,
            Self::TrialBalance => w.trial_balance,
        }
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
        for all in [&mut self.amounts, &mut self.change] {
            if all.len() > 2 {
                let mut first = true;
                all.retain(|a| std::mem::take(&mut first) || !a.exact.is_zero());
            }
        }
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
        Report::at(path).map(Self::Report)
    }

    pub fn path(&self) -> String {
        match self {
            Self::Report(r) => r.path().to_owned(),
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
    let reports = Report::ALL.into_iter().map(|r| Link {
        name: r.name(w).to_owned(),
        href: ask.link(r.path(), &[]),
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
            Place::Report(r) => r.name(w).to_owned(),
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
        conversion,
        interval: chosen_interval(&ask.interval, f),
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
                let before = before().filter(|_| *report == Report::IncomeStatement);
                fill(&mut page, book, *report, asked, f, before.as_ref());
                // the table has each currency's; a figure says how the first changed
                if !page.columns.is_empty() {
                    page.stats.iter_mut().for_each(|s| s.change.truncate(1));
                }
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
    let range = if time.is_empty() {
        None
    } else {
        let r = period::parse(time, book.fava.fiscal_year_end, today);
        Some(r.map_err(|_| w.bad_time.to_owned())?)
    };
    Ok(Filtered::with(&book.ledger, &filters?, range))
}

/// The entries a request asks for, of any time.
pub fn filters(account: &str, filter: &str, w: &Words) -> Result<Filters, String> {
    Filters::new(Some(account), Some(filter)).map_err(|e| match e {
        FilterError::Unexpected(t) => format!("{} {t}", w.bad_filter),
        FilterError::End => w.filter_end.to_owned(),
        FilterError::Pattern(p) => format!("{} {p}", w.bad_pattern),
    })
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

/// The interval asked for, or one that gives the period a readable number of points.
fn chosen_interval(asked: &str, f: &Filtered) -> Interval {
    let days = || {
        let (begin, end) = match f.range {
            Some(r) => (r.begin, r.end),
            None => {
                // an account may have been opened long before it was used
                let mut txns = f
                    .entries
                    .iter()
                    .filter(|d| matches!(d.kind, Kind::Transaction { .. }));
                let first = txns.next()?.date;
                (first, txns.next_back().map_or(first, |d| d.date))
            }
        };
        Some(
            i64::from(end.year) * 372 + i64::from(end.month) * 31 + i64::from(end.day)
                - i64::from(begin.year) * 372
                - i64::from(begin.month) * 31
                - i64::from(begin.day),
        )
    };
    match asked {
        "year" => Interval::Year,
        "quarter" => Interval::Quarter,
        "month" => Interval::Month,
        "week" => Interval::Week,
        "day" => Interval::Day,
        _ => match days().unwrap_or(0) {
            ..=62 => Interval::Day,
            63..=1116 => Interval::Month,
            1117..=4464 => Interval::Quarter,
            _ => Interval::Year,
        },
    }
}

pub fn interval_name(i: Interval) -> &'static str {
    match i {
        Interval::Year | Interval::FiscalYear(_) => "year",
        Interval::Quarter | Interval::FiscalQuarter(_) => "quarter",
        Interval::Month => "month",
        Interval::Week => "week",
        Interval::Day => "day",
    }
}

/// The interval as the time filter writes it; a part of one, or a week, by its days.
pub fn time_of(r: DateRange, i: Interval) -> String {
    let d = r.begin;
    let whole = i.prev(d) == d && i.next(d) == r.end;
    match i {
        Interval::Year if whole => format!("{:04}", d.year),
        Interval::Quarter if whole => format!("{:04}-Q{}", d.year, (d.month - 1) / 3 + 1),
        Interval::Month if whole => format!("{:04}-{:02}", d.year, d.month),
        Interval::Day => d.to_string(),
        _ => format!("{d} - {}", r.end_inclusive()),
    }
}

/// The year, quarter or month `step` after the one `time` names.
pub fn neighbor(time: &str, step: i32) -> Option<String> {
    let number = |s: &str, digits: usize| {
        (s.len() == digits && s.bytes().all(|b| b.is_ascii_digit()))
            .then(|| s.parse::<i32>().ok())?
    };
    let time = time.trim();
    let Some((year, part)) = time.split_once('-') else {
        let y = number(time, 4)? + step;
        return (1..=9999).contains(&y).then(|| format!("{y:04}"));
    };
    let year = number(year, 4)?;
    let (n, count, mark) = match part.strip_prefix(['Q', 'q']) {
        Some(q) => (number(q, 1)?, 4, "Q"),
        None => (number(part, 2)?, 12, ""),
    };
    if !(1..=count).contains(&n) {
        return None;
    }
    let at = year * count + n - 1 + step;
    let (y, n) = (at / count, at % count + 1);
    let n = if mark.is_empty() {
        format!("{n:02}")
    } else {
        format!("Q{n}")
    };
    (1..=9999).contains(&y).then(|| format!("{y:04}-{n}"))
}

pub struct Asked<'a> {
    pub ask: &'a Ask,
    pub conversion: Conversion,
    pub interval: Interval,
    /// The page with another time.
    pub href: &'a dyn Fn(&str) -> String,
}

fn fill(
    page: &mut Page,
    book: &Book,
    report: Report,
    asked: &Asked,
    f: &Filtered,
    before: Option<&(String, Filtered)>,
) {
    let (w, conversion) = (page.w, &asked.conversion);
    // what is shown, each root in Fava's order; the net profit isn't an account
    let mut profit = None;
    let roots: Vec<TreeNode> = match report {
        Report::IncomeStatement => {
            let [income, net, expenses] = income_statement(f, conversion);
            profit = Some(net);
            vec![income, expenses]
        }
        Report::BalanceSheet => balance_sheet(f, conversion).into(),
        Report::TrialBalance => {
            let mut root = trial_balance(f, conversion);
            let roots = std::mem::take(&mut root.children);
            profit = Some(root);
            roots
        }
    };
    let rows = Rows {
        book,
        end: f.range.map(|r| r.end),
        w,
        ask: asked.ask,
        main: main_currencies(book, &roots),
        sorted: report != Report::TrialBalance,
    };
    let sections = roots.iter().filter_map(|n| rows.section(n));
    page.sections = sections.collect();
    // the bars of one page share one scale: a small debt isn't drawn as long as a large worth;
    // in decimals, so that the same ledger at another scale draws the same bars, as hidden amounts need
    let size = |r: &Row| {
        let first = r.cells.first().and_then(Option::as_ref);
        first.map_or(Decimal::ZERO, |a| a.exact.abs())
    };
    let longest = (page.sections.iter())
        .flat_map(|s| s.rows.iter().map(size))
        .max()
        .unwrap_or(Decimal::ZERO);
    let hundredth = Decimal::new(false, 1, -2);
    if !longest.is_zero() {
        for r in page.sections.iter_mut().flat_map(|s| s.rows.iter_mut()) {
            let share = size(r).scaleb(2).checked_div(longest);
            if let Ok(n) = share.and_then(|n| n.quantize(hundredth)) {
                r.share = place(n);
            }
        }
    }
    page.others = rows.others(&roots, profit.as_ref(), report);
    if page.sections.iter().all(|s| s.rows.is_empty()) && page.others.is_none() {
        page.sections.clear();
        return;
    }
    if report == Report::IncomeStatement {
        // the longer list first, the other currencies under the shorter
        page.sections.reverse();
    }
    // what is owned and spent on one side, where it comes from on the other
    page.leading = match report {
        Report::TrialBalance => {
            let [assets, _, _, _, expenses] = book.ledger.options.root_names();
            vec![assets.to_string(), expenses.to_string()]
        }
        _ => (page.sections.iter().take(1))
            .map(|s| s.account.clone())
            .collect(),
    };
    if rows.main.len() > 2 {
        page.columns.clone_from(&rows.main);
    } else {
        let leading = &page.leading;
        (page.sections).sort_by_key(|s| !leading.contains(&s.account));
    }
    match (report, roots.as_slice(), profit) {
        (Report::IncomeStatement, [income, expenses], Some(net)) => {
            let old = before.map(|(_, f)| income_statement(f, conversion));
            let old = |i: usize| old.as_ref().map(|o| &o[i]);
            page.since = before.map(|(t, _)| t.clone());
            page.stats = vec![
                rows.stat("net", w.net_profit, &net, old(1)),
                rows.stat("income", w.income, income, old(0)),
                rows.stat("expenses", w.expenses, expenses, old(2)),
            ];
            page.points = rows.flow(f, asked, income, expenses);
            page.budgets = rows.budgets(f, expenses);
        }
        (Report::BalanceSheet, [assets, liabilities, _], _) => {
            let mut net = assets.balance_children.clone();
            for (c, n) in liabilities.balance_children.iter() {
                net.add(c, *n);
            }
            page.stats = vec![
                Stat {
                    key: "worth",
                    name: w.net_worth.to_owned(),
                    amounts: rows.whole(&net, false),
                    parts: Vec::new(),
                    besides: rows.besides(&net, false, &rows.whole(&net, false), &[]),
                    change: Vec::new(),
                }
                .short(),
                rows.stat("assets", w.assets, assets, None),
                rows.stat("liabilities", w.liabilities, liabilities, None),
            ];
            if let Some((_, cost)) = &assets.cost {
                let mut gain = assets.balance_children.clone();
                for (c, n) in cost.iter() {
                    gain.add(c, -*n);
                }
                let gain = Stat {
                    key: "gain",
                    name: w.gain.to_owned(),
                    amounts: rows.changes(&gain, false),
                    parts: Vec::new(),
                    besides: rows.besides(&gain, false, &rows.whole(&gain, false), &[]),
                    change: Vec::new(),
                };
                page.stats.push(gain.short());
            }
            page.points = rows.worth(f, asked);
        }
        (_, _, Some(total)) => page.stats = vec![rows.stat("total", w.balance_diff, &total, None)],
        _ => {}
    }
}

/// The currencies with a column of their own: the operating ones there are amounts in; in a ledger without any, the
/// one most accounts have.
pub fn main_currencies(book: &Book, roots: &[TreeNode]) -> Vec<String> {
    fn count<'a>(n: &'a TreeNode, out: &mut BTreeMap<&'a str, usize>) {
        let cost = n.cost.iter().flat_map(|c| c.0.iter());
        for (c, _) in n.balance.iter().chain(cost) {
            *out.entry(c).or_default() += 1;
        }
        n.children.iter().for_each(|c| count(c, out));
    }
    let mut counts = BTreeMap::new();
    roots.iter().for_each(|n| count(n, &mut counts));
    let mut main: Vec<String> = Vec::new();
    for c in &book.operating_currencies {
        if counts.contains_key(c.as_str()) && !main.contains(c) {
            main.push(c.clone());
        }
    }
    if main.is_empty() {
        // the first of the most used
        let most = counts.iter().rev().max_by_key(|(_, n)| **n);
        main.extend(most.map(|(c, _)| (*c).to_owned()));
    }
    main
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

const DEEPEST: usize = 8;
/// How many categories have a color; the rest share one.
const COLORS: usize = 7;
const GREY: usize = COLORS + 1;

/// Which of `parts` an account is in, if that one has a color.
fn part(parts: &[String], account: &str) -> Option<usize> {
    let i = parts.iter().position(|c| is_under(account, c));
    i.filter(|i| *i < COLORS)
}

pub fn find(t: &Totals, currency: &str) -> Option<Decimal> {
    t.iter().find(|(k, _)| *k == currency).map(|(_, n)| *n)
}

/// Where to draw a number; the page's text never comes from it.
pub fn place(n: Decimal) -> f64 {
    n.to_string().parse().unwrap_or(0.0)
}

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

    pub fn section(&self, root: &TreeNode) -> Option<Section> {
        let mut rows = Vec::new();
        for c in self.ordered(root) {
            self.add(c, 0, &mut rows);
        }
        if self.own(root).iter().any(Option::is_some) {
            rows.insert(0, self.row(root, 0, true));
        }
        // a level that only holds everything else says nothing: its accounts are the root's
        let tops = rows.iter().filter(|r| r.depth == 0).count();
        if tops == 1 && rows.len() > 2 && !rows[1].own {
            rows.remove(0);
            rows.iter_mut().for_each(|r| r.depth -= 1);
        }
        let total = self.cells(
            &root.balance_children,
            root.cost.as_ref().map(|c| &c.1),
            self.credit(&root.account),
        );
        if rows.is_empty() && total.iter().all(Option::is_none) {
            return None;
        }
        let size = |r: &Row| {
            let first = r.cells.first().and_then(Option::as_ref);
            first.map_or(0.0, |a| place(a.exact).abs())
        };
        // the one row's name can do without a level the others would share (`US:Chase:Slate`)
        if let [row] = rows.as_mut_slice()
            && row.name.matches(':').count() > 1
            && let Some((_, rest)) = row.name.split_once(':')
        {
            row.name = rest.to_owned();
        }
        let longest = rows.iter().map(size).fold(0.0, f64::max);
        let [_, liabilities, equity, _, expenses] = self.book.ledger.options.root_names();
        for r in &mut rows {
            r.share = if longest > 0.0 {
                size(r) / longest * 100.0
            } else {
                0.0
            };
            r.color = if is_under(&root.account, expenses) {
                self.color(&r.account)
            } else if [liabilities, equity]
                .iter()
                .any(|r| is_under(&root.account, r))
            {
                GREY
            } else {
                0
            };
            r.depth = r.depth.min(DEEPEST);
        }
        let mut more: Vec<bool> = Vec::new();
        for r in rows.iter_mut().rev() {
            more.resize(r.depth + 1, false);
            r.lines.clone_from(&more);
            more[r.depth] = true;
        }
        Some(Section {
            title: self.root_name(&root.account),
            href: self.href(&root.account),
            stacked: false,
            gains: rows
                .iter()
                .flat_map(|r| &r.cells)
                .chain(&total)
                .flatten()
                .any(|a| a.gain.is_some()),
            account: root.account.clone(),
            total,
            rows,
        })
    }

    /// The account's page, if a posting or an opening names it.
    pub fn href(&self, account: &str) -> Option<String> {
        let known = self.book.known.contains(account);
        known.then(|| self.ask.to_account(account))
    }

    pub fn dot(&self, account: &str) -> Option<Dot> {
        let (standing, last) = self.book.standing.get(account)?;
        let days = last.map(|d| self.ask.today.ordinal() - d.ordinal());
        let w = self.w;
        let (class, name) = if days.is_some_and(|n| n > self.book.fava.lookback_days.into()) {
            ("late", w.out_of_date)
        } else {
            match standing {
                Standing::Passed => ("good", w.passed),
                Standing::Failed => ("bad", w.failed),
                Standing::Unchecked => ("open", w.unchecked),
            }
        };
        Some(Dot { class, name })
    }

    fn root_name(&self, account: &str) -> String {
        let names = self.book.ledger.options.root_names();
        let w = self.w;
        let ours = [w.assets, w.liabilities, w.equity, w.income, w.expenses];
        let i = names.iter().position(|n| *n == account);
        i.map_or(account, |i| ours[i]).to_owned()
    }

    fn ordered<'n>(&self, n: &'n TreeNode) -> Vec<&'n TreeNode> {
        let mut v: Vec<&TreeNode> = n.children.iter().collect();
        if self.sorted
            && let Some(c) = self.main.first()
        {
            let size =
                |n: &TreeNode| find(&n.balance_children, c).map_or(Decimal::ZERO, Decimal::abs);
            v.sort_by_key(|n| std::cmp::Reverse(size(n)));
        }
        v
    }

    /// Adds the account's rows, and says whether there are any: one with nothing in the main currencies in it or under
    /// it is left out unless Fava's options show it. An account that only holds one other is joined to it
    /// (`Life:Insurance`), as the two rows would say the same.
    fn add(&self, n: &TreeNode, depth: usize, out: &mut Vec<Row>) -> bool {
        let at = out.len();
        out.push(self.row(n, depth, false));
        let mut shown = 0;
        for c in self.ordered(n) {
            shown += usize::from(self.add(c, depth + 1, out));
        }
        if shown == 0 {
            let cost = n.cost.as_ref();
            let any = self.has(&n.balance)
                || self.has(&n.balance_children)
                || cost.is_some_and(|(own, all)| self.has(own) || self.has(all));
            // one with only other currencies is with them
            let empty = n.balance_children.is_empty() && n.balance.is_empty();
            if any || (empty && self.shows_empty(n)) {
                return true;
            }
            out.truncate(at);
            return false;
        }
        if self.own(n).iter().any(Option::is_some) {
            out.insert(at + 1, self.row(n, depth + 1, true));
        } else if shown == 1 {
            let joined = out.remove(at);
            // `Wise:Personal`, both called Wise, is Wise
            if joined.name != out[at].name {
                out[at].name = format!("{}:{}", joined.name, out[at].name);
            }
            for r in &mut out[at..] {
                r.depth -= 1;
            }
            return true;
        }
        out[at].parent = true;
        true
    }

    fn has(&self, t: &Totals) -> bool {
        t.iter().any(|(c, _)| self.main.contains(c))
    }

    /// Whether Fava's options show an account with nothing in it.
    fn shows_empty(&self, n: &TreeNode) -> bool {
        let closed = self
            .book
            .closed
            .get(&n.account)
            .is_some_and(|d| self.end.is_none_or(|end| *d < end));
        let fava = &self.book.fava;
        self.book.accounts.contains(&n.account)
            && (fava.show_closed || !closed)
            && fava.show_zero_balance.unwrap_or(false)
            && (fava.show_zero_transactions || n.has_txns)
    }

    pub fn own(&self, n: &TreeNode) -> Vec<Option<Amount>> {
        self.cells(
            &n.balance,
            n.cost.as_ref().map(|c| &c.0),
            self.credit(&n.account),
        )
    }

    fn row(&self, n: &TreeNode, depth: usize, own: bool) -> Row {
        let cells = if own {
            self.own(n)
        } else {
            let cost = n.cost.as_ref().map(|c| &c.1);
            self.cells(&n.balance_children, cost, self.credit(&n.account))
        };
        let name = if own {
            self.w.own
        } else {
            self.book.label(&n.account, self.w)
        };
        Row {
            name: name.to_owned(),
            href: self.href(&n.account),
            depth,
            own,
            parent: false,
            cells,
            share: 0.0,
            color: 0,
            dot: self.dot(&n.account).filter(|_| !own),
            lines: Vec::new(),
            account: n.account.clone(),
        }
    }

    /// Whether the account's balance is usually negative. Its sign is turned, so that a profit is a positive number,
    /// unless the ledger sets Fava's `invert-income-liabilities-equity` to false.
    pub fn credit(&self, account: &str) -> bool {
        let [_, liabilities, equity, income, _] = self.book.ledger.options.root_names();
        [liabilities, equity, income, NET_PROFIT]
            .iter()
            .any(|r| account.starts_with(r))
    }

    pub fn turned(&self, credit: bool) -> bool {
        credit && self.book.fava.invert.unwrap_or(true)
    }

    /// The main currencies' amounts.
    fn cells(&self, balance: &Totals, cost: Option<&Totals>, credit: bool) -> Vec<Option<Amount>> {
        let sign = |n: Decimal| if self.turned(credit) { -n } else { n };
        let cell = |currency: &String| {
            let (value, cost) = (find(balance, currency), cost.map(|c| find(c, currency)));
            // a position worth nothing now still has the cost it lost
            if value.is_none() && cost.flatten().is_none() {
                return None;
            }
            let value = value.unwrap_or(Decimal::ZERO);
            let gain = cost.map(|c| value - c.unwrap_or(Decimal::ZERO));
            let gain = gain.map(|g| (sign(g), g.is_sign_negative() == credit));
            Some(Amount {
                gain: gain.filter(|(g, _)| !g.is_zero()).map(|(g, good)| Gain {
                    exact: g,
                    text: self.signed(g, currency),
                    good,
                }),
                ..self.amount(sign(value), currency)
            })
        };
        self.main.iter().map(cell).collect()
    }

    pub fn amount(&self, n: Decimal, currency: &str) -> Amount {
        Amount {
            exact: n,
            text: self.book.precisions.show(n, currency),
            currency: currency.to_owned(),
            named: self.main.len() > 1,
            gain: None,
        }
    }

    /// An amount beside others in other currencies.
    pub fn named(&self, n: Decimal, currency: &str) -> Amount {
        Amount {
            named: true,
            ..self.amount(n, currency)
        }
    }

    pub fn signed(&self, n: Decimal, currency: &str) -> String {
        let text = self.book.precisions.show(n, currency);
        if n.is_sign_negative() || n.is_zero() || money::veiled() {
            text
        } else {
            format!("+{text}")
        }
    }

    /// An amount in every main currency, zero where there is none.
    pub fn whole(&self, t: &Totals, credit: bool) -> Vec<Amount> {
        let sign = |n: Decimal| if self.turned(credit) { -n } else { n };
        let main = self.main.iter();
        main.map(|c| self.amount(sign(find(t, c).unwrap_or(Decimal::ZERO)), c))
            .collect()
    }

    /// The currencies of `t` that neither `shown` nor `parts` has, each with its own amount, the largest first.
    pub fn besides(
        &self,
        t: &Totals,
        credit: bool,
        shown: &[Amount],
        parts: &[Amount],
    ) -> Vec<Amount> {
        let sign = |n: Decimal| if self.turned(credit) { -n } else { n };
        let seen = |c: &str| shown.iter().chain(parts).any(|a| a.currency == c);
        let mut out: Vec<Amount> = t
            .iter()
            .filter(|(c, n)| !n.is_zero() && !seen(c))
            .map(|(c, n)| Amount {
                named: true,
                ..self.amount(sign(*n), c)
            })
            .collect();
        out.sort_by_key(|a| std::cmp::Reverse(a.exact.abs()));
        out
    }

    pub fn changes(&self, t: &Totals, credit: bool) -> Vec<Amount> {
        let mut v = self.whole(t, credit);
        for a in &mut v {
            a.text = self.signed(a.exact, &a.currency);
        }
        v
    }

    pub fn stat(
        &self,
        key: &'static str,
        name: &str,
        n: &TreeNode,
        old: Option<&TreeNode>,
    ) -> Stat {
        let credit = self.credit(&n.account);
        let change = old.map(|o| {
            let mut t = n.balance_children.clone();
            for (c, n) in o.balance_children.iter() {
                t.add(c, -*n);
            }
            self.changes(&t, credit)
        });
        let amounts = self.whole(&n.balance_children, credit);
        Stat {
            key,
            name: name.to_owned(),
            besides: self.besides(&n.balance_children, credit, &amounts, &[]),
            amounts,
            parts: Vec::new(),
            change: change.unwrap_or_default(),
        }
        .short()
    }

    /// The other currencies: each root's total of one in a column, then the accounts' own balances.
    fn others(
        &self,
        roots: &[TreeNode],
        total: Option<&TreeNode>,
        report: Report,
    ) -> Option<Others> {
        fn holders<'n>(n: &'n TreeNode, root: usize, out: &mut Vec<(usize, &'n TreeNode)>) {
            if !n.balance.is_empty() {
                out.push((root, n));
            }
            n.children.iter().for_each(|c| holders(c, root, out));
        }
        let mut all = Vec::new();
        for (i, n) in roots.iter().enumerate() {
            holders(n, i, &mut all);
        }
        let currencies: BTreeSet<&String> = all
            .iter()
            .flat_map(|(_, n)| n.balance.iter().map(|(c, _)| c))
            .filter(|c| !self.main.contains(c))
            .collect();
        if currencies.is_empty() {
            return None;
        }
        let cell = |t: &Totals, account: &str, c: &str| {
            let n = find(t, c)?;
            let n = if self.turned(self.credit(account)) {
                -n
            } else {
                n
            };
            Some(self.amount(n, c))
        };
        let mut rows = Vec::new();
        for c in currencies {
            let columns = roots.iter().chain(total);
            rows.push(OtherRow {
                account: String::new(),
                name: c.clone(),
                href: None,
                currency: c.clone(),
                parent: true,
                cells: columns
                    .map(|n| {
                        let zero = || Some(self.amount(Decimal::ZERO, c));
                        cell(&n.balance_children, &n.account, c).or_else(zero)
                    })
                    .collect(),
            });
            for (root, n) in &all {
                let Some(a) = cell(&n.balance, &n.account, c) else {
                    continue;
                };
                let mut cells: Vec<Option<Amount>> =
                    roots.iter().chain(total).map(|_| None).collect();
                cells[*root] = Some(a);
                let name = n.account.split_once(':').map_or(&*n.account, |(_, n)| n);
                rows.push(OtherRow {
                    account: n.account.clone(),
                    name: name.to_owned(),
                    href: self.href(&n.account),
                    currency: c.clone(),
                    parent: false,
                    cells,
                });
            }
        }
        let mut columns: Vec<String> = roots.iter().map(|n| self.root_name(&n.account)).collect();
        let last = match report {
            Report::IncomeStatement => self.w.net_profit,
            _ => self.w.total,
        };
        columns.extend(total.map(|_| last.to_owned()));
        Some(Others { columns, rows })
    }

    fn color(&self, account: &str) -> usize {
        part(&self.book.categories, account).map_or(GREY, |i| i + 1)
    }

    /// Income, expenses and the net profit in each interval, the expenses by category and the income by source.
    pub fn flow(
        &self,
        f: &Filtered,
        asked: &Asked,
        income: &TreeNode,
        expenses: &TreeNode,
    ) -> Vec<Points> {
        let named = |all: &'a [String]| &all[..all.len().min(COLORS)];
        let categories = named(&self.book.categories);
        let sources = named(&self.book.sources);
        // income, expenses, both, then the categories with a color, the other expenses, the sources, the other income
        let after = 3 + categories.len() + 1;
        let member = |a: &str, into: &mut Vec<usize>| {
            if is_under(a, &income.account) {
                into.extend([0, 2, after + part(sources, a).unwrap_or(sources.len())]);
            } else if is_under(a, &expenses.account) {
                into.extend([1, 2, 3 + part(categories, a).unwrap_or(categories.len())]);
            }
        };
        let groups = after + sources.len() + 1;
        let Some(points) = interval_points(f, asked.interval, groups, member, &asked.conversion)
        else {
            return Vec::new();
        };
        let ranges: Vec<DateRange> = points.iter().map(|(r, _)| *r).collect();
        let budgets = f.budgets.over(&expenses.account, &ranges, false);
        let split = |all: &TreeNode, parts: &[String]| {
            let of = |c: &String| node(all, c).map(|n| n.balance_children.clone());
            let mut sums: Vec<Totals> = parts.iter().map(|c| of(c).unwrap_or_default()).collect();
            let mut rest = all.balance_children.clone();
            for (c, n) in sums.iter().flat_map(Totals::iter) {
                rest.add(c, -*n);
            }
            sums.push(rest);
            sums
        };
        let mut sums = split(expenses, categories);
        sums.extend(split(income, sources));
        let make = |currency: &String| {
            let number = |t: &Totals| find(t, currency).unwrap_or(Decimal::ZERO);
            // only the parts there is something in
            let used: Vec<usize> = (0..sums.len())
                .filter(|i| {
                    points.iter().any(|(_, g)| !number(&g[3 + i]).is_zero())
                        || !number(&sums[*i]).is_zero()
                })
                .collect();
            let credit = |i: usize| 3 + i >= after;
            let plain = |key, name: &str| Column {
                key,
                name: name.to_owned(),
                account: String::new(),
                color: 0,
            };
            let mut columns = vec![
                plain("income", self.w.income),
                plain("expenses", self.w.expenses),
                plain("net", self.w.net_profit),
            ];
            columns.extend(used.iter().map(|&i| {
                let (parts, i, key, rest) = if credit(i) {
                    (sources, 3 + i - after, "source", "other-income")
                } else {
                    (categories, i, "category", "rest")
                };
                parts.get(i).map_or_else(
                    || plain(rest, self.w.other),
                    |c| Column {
                        key,
                        name: self.book.label(c, self.w).to_owned(),
                        account: c.clone(),
                        color: i + 1,
                    },
                )
            }));
            let allowed = |[_, all]: &[Sums; 2]| {
                let found = all.iter().find(|(c, _)| c == currency);
                found.map_or(Decimal::ZERO, |(_, n)| *n)
            };
            let budgeted = budgets.iter().any(|b| !allowed(b).is_zero());
            if budgeted {
                columns.push(plain("budget", self.w.budget));
            }
            let show = |n: Decimal, credit: bool| {
                let n = if self.turned(credit) { -n } else { n };
                self.amount(n, currency)
            };
            Points {
                kind: "flow",
                currency: currency.clone(),
                interval: interval_name(asked.interval),
                booked: !self.turned(true),
                rows: points
                    .iter()
                    .zip(&budgets)
                    .map(|((r, g), b)| {
                        let mut cells = vec![
                            show(number(&g[0]), true),
                            show(number(&g[1]), false),
                            show(number(&g[2]), true),
                        ];
                        cells.extend(used.iter().map(|i| show(number(&g[3 + i]), credit(*i))));
                        if budgeted {
                            cells.push(show(allowed(b), false));
                        }
                        let name = time_of(*r, asked.interval);
                        Point {
                            href: (asked.href)(&name),
                            name,
                            cells,
                        }
                    })
                    .collect(),
                sums: used
                    .iter()
                    .map(|i| show(number(&sums[*i]), credit(*i)))
                    .collect(),
                flow: {
                    let (earned, spent) = (
                        number(&income.balance_children),
                        number(&expenses.balance_children),
                    );
                    vec![
                        show(earned, true),
                        show(spent, false),
                        show(earned + spent, true),
                    ]
                },
                columns,
            }
        };
        self.main.iter().map(make).collect()
    }

    /// The expenses with a budget over the period asked for, the largest first by currency.
    fn budgets(&self, f: &Filtered, expenses: &TreeNode) -> Vec<Budgeted> {
        let Some(r) = f.range else { return Vec::new() };
        let mut out = Vec::new();
        for account in f.budgets.accounts() {
            if !is_under(account, &expenses.account) {
                continue;
            }
            for (c, budget) in f.budgets.calculate_children(account, r.begin, r.end) {
                if budget.is_zero() || budget.is_sign_negative() {
                    continue;
                }
                // what was spent, whatever the report converts to: the budget's own currency as it is, any
                // other at the price of its own day, and without a price said apart
                let mut uncounted = Totals::default();
                let mut spent = Decimal::ZERO;
                for d in f
                    .entries
                    .iter()
                    .filter(|d| r.begin <= d.date && d.date < r.end)
                {
                    let Kind::Transaction { postings, .. } = &d.kind else {
                        continue;
                    };
                    for p in postings.iter().filter(|p| is_under(&p.account, account)) {
                        let Some((n, other)) = p.units.as_ref().and_then(journal::parts) else {
                            continue;
                        };
                        match f.prices.get(other, &c, Some(d.date)) {
                            Some(rate) => spent = spent + n * rate,
                            None => uncounted.add(&other.to_owned(), n),
                        }
                    }
                }
                let uncounted = uncounted
                    .iter()
                    .filter(|(_, n)| !n.is_zero())
                    .map(|(o, n)| self.named(*n, o))
                    .collect();
                let name = account.strip_prefix(&*expenses.account).unwrap_or("");
                let name = name.trim_start_matches(':');
                out.push(Budgeted {
                    account: account.to_owned(),
                    name: if name.is_empty() {
                        self.w.expenses
                    } else {
                        name
                    }
                    .to_owned(),
                    href: self.href(account),
                    share: format!(
                        "{:.1}",
                        (place(spent) / place(budget)).clamp(0.0, 1.0) * 100.0
                    ),
                    over: spent > budget,
                    spent: self.amount(spent, &c),
                    left: self.amount(budget - spent, &c),
                    budget: self.named(budget, &c),
                    uncounted,
                    named: true,
                });
            }
        }
        let main = |a: &Amount| self.main.iter().position(|c| *c == a.currency);
        out.sort_by(|a, b| {
            let at = |x: &Budgeted| main(&x.budget).unwrap_or(usize::MAX);
            (at(a), &a.budget.currency, b.budget.exact).cmp(&(
                at(b),
                &b.budget.currency,
                a.budget.exact,
            ))
        });
        // one currency is said once, by the page, not on every row
        let one = out
            .windows(2)
            .all(|w| w[0].budget.currency == w[1].budget.currency);
        for b in &mut out {
            b.named = !one;
        }
        out
    }

    /// The net worth at the end of each interval.
    fn worth(&self, f: &Filtered, asked: &Asked) -> Vec<Points> {
        let Some(points) = net_worth_points(f, asked.interval, &asked.conversion) else {
            return Vec::new();
        };
        let make = |currency: &String| Points {
            kind: "worth",
            currency: currency.clone(),
            interval: interval_name(asked.interval),
            booked: false,
            columns: vec![Column {
                key: "worth",
                name: self.w.net_worth.to_owned(),
                account: String::new(),
                color: 0,
            }],
            rows: points
                .iter()
                .map(|(r, t)| Point {
                    name: r.end_inclusive().to_string(),
                    href: (asked.href)(&time_of(*r, asked.interval)),
                    cells: vec![self.amount(find(t, currency).unwrap_or(Decimal::ZERO), currency)],
                })
                .collect(),
            sums: Vec::new(),
            flow: Vec::new(),
        };
        self.main.iter().map(make).collect()
    }
}

pub fn node<'n>(n: &'n TreeNode, account: &str) -> Option<&'n TreeNode> {
    if n.account == account {
        return Some(n);
    }
    let below = n.children.iter().find(|c| {
        account
            .strip_prefix(&*c.account)
            .is_some_and(|r| r.is_empty() || r.starts_with(':'))
    })?;
    node(below, account)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_period_before_and_after() {
        for (time, before, after) in [
            ("2014", "2013", "2015"),
            ("2014-01", "2013-12", "2014-02"),
            ("2014-Q4", "2014-Q3", "2015-Q1"),
        ] {
            assert_eq!(neighbor(time, -1).as_deref(), Some(before));
            assert_eq!(neighbor(time, 1).as_deref(), Some(after));
        }
        for time in [
            "",
            "month",
            "2014-13",
            "2014-Q5",
            "2014-01-02",
            "9999",
            "2014 - 2015",
        ] {
            assert_eq!(neighbor(time, 1), None, "{time}");
        }
    }
}
