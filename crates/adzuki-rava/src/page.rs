//! The report pages: a request's parameters, the reports they ask for, and the rows the template shows.

use std::collections::{BTreeMap, BTreeSet};

use adzuki_core::data::Kind;
use adzuki_core::{Date, Decimal};
use adzuki_report::charts::{interval_points, net_worth_points};
use adzuki_report::filter::{FilterError, Filters};
use adzuki_report::inventory::{Conversion, Totals};
use adzuki_report::period::{DateRange, Interval};
use adzuki_report::tree::TreeNode;
use adzuki_report::{Filtered, NET_PROFIT, balance_sheet, income_statement, period, trial_balance};
use askama::Template;

use crate::Response;
use crate::book::Book;
use crate::url;
use crate::words::Words;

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
struct Amount {
    exact: Decimal,
    text: String,
    currency: String,
    /// Whether to write the currency too: nothing beside it says it.
    named: bool,
    /// The value less the cost, at market value.
    gain: Option<Gain>,
}

struct Gain {
    exact: Decimal,
    text: String,
    /// Whether the owner is better off: more in an account kept as debits, less in one kept as credits.
    good: bool,
}

struct Row {
    account: String,
    name: String,
    /// How deep it is indented, up to what the styles have.
    depth: usize,
    /// The account's own postings, apart from its subaccounts'.
    own: bool,
    parent: bool,
    /// By main currency.
    cells: Vec<Option<Amount>>,
    /// The length of its bar, in percent of the longest.
    share: f64,
    /// The color of its bar: a category's place from 1, the accent (0) or grey.
    color: usize,
}

/// A root account: its name and total, and the accounts under it.
struct Section {
    account: String,
    title: String,
    total: Vec<Option<Amount>>,
    rows: Vec<Row>,
    gains: bool,
}

/// The currencies without a column in the sections: a total for each, and the accounts that make it.
struct Others {
    columns: Vec<String>,
    rows: Vec<OtherRow>,
}

struct OtherRow {
    account: String,
    name: String,
    currency: String,
    parent: bool,
    cells: Vec<Option<Amount>>,
}

/// A headline number, in each main currency.
struct Stat {
    key: &'static str,
    name: String,
    amounts: Vec<Amount>,
    /// The change since the period before.
    change: Vec<Amount>,
}

/// What a chart draws, as a table: the script reads the places from it, and shows its text.
struct Points {
    kind: &'static str,
    currency: String,
    interval: &'static str,
    /// Whether income is kept as a negative number.
    booked: bool,
    columns: Vec<Column>,
    rows: Vec<Point>,
    /// The categories' sums over the whole period.
    sums: Vec<Amount>,
}

struct Column {
    key: &'static str,
    name: String,
    account: String,
    color: usize,
}

struct Point {
    name: String,
    /// The page of this interval alone.
    href: String,
    cells: Vec<Amount>,
}

struct Link {
    name: &'static str,
    href: String,
    current: bool,
}

struct Choice {
    value: String,
    name: String,
    selected: bool,
}

#[derive(Template)]
#[template(path = "report.html")]
struct Page<'a> {
    w: &'a Words,
    title: &'a str,
    heading: &'static str,
    range: Option<String>,
    nav: Vec<Link>,
    path: &'static str,
    time: String,
    account: String,
    filter: String,
    conversions: Vec<Choice>,
    intervals: Vec<Choice>,
    /// The periods before and after, when the time is a year, a quarter or a month.
    before: Option<String>,
    after: Option<String>,
    years: Vec<u16>,
    accounts: &'a BTreeSet<String>,
    problem: Option<String>,
    unread: &'a [String],
    errors: usize,
    /// The period before, which the changes are since.
    since: Option<String>,
    stats: Vec<Stat>,
    points: Vec<Points>,
    sections: Vec<Section>,
    others: Option<Others>,
}

pub fn render(book: &Book, report: Report, query: &str, w: &Words, today: Date) -> Response {
    let [time, account, filter, conversion, interval] =
        ["time", "account", "filter", "conversion", "interval"].map(|k| url::get(query, k));
    let conversion = if conversion.is_empty() {
        "at_cost".to_owned()
    } else {
        conversion
    };
    let kept = |time: &str| {
        let unusual = if conversion == "at_cost" {
            ""
        } else {
            &conversion
        };
        url::query(&[
            ("time", time),
            ("account", &account),
            ("filter", &filter),
            ("conversion", unusual),
            ("interval", &interval),
        ])
    };
    let near = |step| neighbor(&time, step).map(|t| format!("{}{}", report.path(), kept(&t)));
    let mut page = Page {
        w,
        title: &book.title,
        heading: report.name(w),
        range: None,
        nav: Report::ALL
            .into_iter()
            .map(|r| Link {
                name: r.name(w),
                href: format!("{}{}", r.path(), kept(&time)),
                current: r == report,
            })
            .collect(),
        path: report.path(),
        conversions: conversions(book, &conversion, w),
        intervals: if report == Report::TrialBalance {
            Vec::new()
        } else {
            intervals(&interval, w)
        },
        before: near(-1),
        after: near(1),
        years: book.years(),
        accounts: &book.accounts,
        problem: None,
        unread: &book.ledger.unread,
        errors: book.ledger.errors.len(),
        since: None,
        stats: Vec::new(),
        points: Vec::new(),
        sections: Vec::new(),
        others: None,
        time: time.clone(),
        account: account.clone(),
        filter: filter.clone(),
    };
    let mut status = 200;
    // an incomplete ledger's totals are wrong: none is shown (deviation 21)
    if page.unread.is_empty() {
        match filtered(book, &time, &account, &filter, w, today) {
            Ok(f) => {
                page.range = f
                    .range
                    .map(|r| format!("{} – {}", r.begin, r.end_inclusive()));
                let before = neighbor(&time, -1).filter(|_| report == Report::IncomeStatement);
                let before = before.and_then(|t| {
                    let f = filtered(book, &t, &account, &filter, w, today).ok()?;
                    Some((t, f))
                });
                let asked = Asked {
                    report,
                    conversion: Conversion::parse(&conversion),
                    interval: chosen_interval(&interval, &f),
                    href: &|t| format!("{}{}", report.path(), kept(t)),
                };
                fill(&mut page, book, &asked, &f, before.as_ref());
            }
            Err(problem) => {
                page.problem = Some(problem);
                status = 400;
            }
        }
    }
    match page.render() {
        Ok(html) => Response::new(status, "text/html; charset=utf-8", html),
        Err(_) => Response::text(500, "Internal error"),
    }
}

/// The entries the page is about, or what is wrong with what was asked.
fn filtered<'a>(
    book: &'a Book,
    time: &str,
    account: &str,
    filter: &str,
    w: &Words,
    today: Date,
) -> Result<Filtered<'a>, String> {
    let range = if time.is_empty() {
        None
    } else {
        let r = period::parse(time, book.fava.fiscal_year_end, today);
        Some(r.map_err(|_| w.bad_time.to_owned())?)
    };
    let filters = Filters::new(Some(account), Some(filter)).map_err(|e| match e {
        FilterError::Unexpected(t) => format!("{} {t}", w.bad_filter),
        FilterError::End => w.filter_end.to_owned(),
        FilterError::Pattern(p) => format!("{} {p}", w.bad_pattern),
    })?;
    Ok(Filtered::with(&book.ledger, &filters, range))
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

fn interval_name(i: Interval) -> &'static str {
    match i {
        Interval::Year | Interval::FiscalYear(_) => "year",
        Interval::Quarter | Interval::FiscalQuarter(_) => "quarter",
        Interval::Month => "month",
        Interval::Week => "week",
        Interval::Day => "day",
    }
}

/// The interval as the time filter writes it; a part of one, or a week, by its days.
fn time_of(r: DateRange, i: Interval) -> String {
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
fn neighbor(time: &str, step: i32) -> Option<String> {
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

struct Asked<'a> {
    report: Report,
    conversion: Conversion,
    interval: Interval,
    /// The page with another time.
    href: &'a dyn Fn(&str) -> String,
}

fn fill(
    page: &mut Page,
    book: &Book,
    asked: &Asked,
    f: &Filtered,
    before: Option<&(String, Filtered)>,
) {
    let (w, conversion) = (page.w, &asked.conversion);
    // what is shown, each root in Fava's order; the net profit isn't an account
    let mut profit = None;
    let roots: Vec<TreeNode> = match asked.report {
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
        main: main_currencies(book, &roots),
        sorted: asked.report != Report::TrialBalance,
    };
    let sections = roots.iter().filter_map(|n| rows.section(n));
    page.sections = sections.collect();
    page.others = rows.others(&roots, profit.as_ref(), asked.report);
    if page.sections.iter().all(|s| s.rows.is_empty()) && page.others.is_none() {
        page.sections.clear();
        return;
    }
    if asked.report == Report::IncomeStatement {
        // the longer list first, the other currencies under the shorter
        page.sections.reverse();
    }
    match (asked.report, roots.as_slice(), profit) {
        (Report::IncomeStatement, [income, expenses], Some(net)) => {
            let old = before.map(|(_, f)| income_statement(f, conversion));
            let old = |i: usize| old.as_ref().map(|o| &o[i]);
            page.since = before.map(|(t, _)| t.clone());
            page.stats = vec![
                rows.stat("net", w.net_profit, &net, old(1)),
                rows.stat("income", w.income, income, old(0)),
                rows.stat("expenses", w.expenses, expenses, old(2)),
            ];
            page.points = rows.flow(f, asked, expenses);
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
                    change: Vec::new(),
                },
                rows.stat("assets", w.assets, assets, None),
                rows.stat("liabilities", w.liabilities, liabilities, None),
            ];
            if let Some((_, cost)) = &assets.cost {
                let mut gain = assets.balance_children.clone();
                for (c, n) in cost.iter() {
                    gain.add(c, -*n);
                }
                page.stats.push(Stat {
                    key: "gain",
                    name: w.gain.to_owned(),
                    amounts: rows.changes(&gain, false),
                    change: Vec::new(),
                });
            }
            page.points = rows.worth(f, asked);
        }
        (_, _, Some(total)) => page.stats = vec![rows.stat("total", w.total, &total, None)],
        _ => {}
    }
}

/// The currencies with a column of their own: the operating ones there are amounts in; in a ledger without any, the
/// one most accounts have.
fn main_currencies(book: &Book, roots: &[TreeNode]) -> Vec<String> {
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

struct Rows<'a> {
    book: &'a Book,
    /// The day after the period's last.
    end: Option<Date>,
    w: &'a Words,
    main: Vec<String>,
    /// Whether the largest come first, or the accounts in their own order.
    sorted: bool,
}

const DEEPEST: usize = 8;
/// How many categories have a color; the rest share one.
const COLORS: usize = 7;
const GREY: usize = COLORS + 1;

fn find(t: &Totals, currency: &str) -> Option<Decimal> {
    t.iter().find(|(k, _)| *k == currency).map(|(_, n)| *n)
}

/// Where to draw a number; the page's text never comes from it.
fn place(n: Decimal) -> f64 {
    n.to_string().parse().unwrap_or(0.0)
}

impl Rows<'_> {
    fn section(&self, root: &TreeNode) -> Option<Section> {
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
        let longest = rows.iter().map(size).fold(0.0, f64::max);
        let [_, liabilities, equity, _, expenses] = self.book.ledger.options.root_names();
        for r in &mut rows {
            r.share = if longest > 0.0 {
                size(r) / longest * 100.0
            } else {
                0.0
            };
            r.color = if root.account == expenses {
                self.color(&r.account)
            } else if [liabilities, equity].contains(&&*root.account) {
                GREY
            } else {
                0
            };
            r.depth = r.depth.min(DEEPEST);
        }
        Some(Section {
            title: self.root_name(&root.account),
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
            out[at].name = format!("{}:{}", joined.name, out[at].name);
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

    fn own(&self, n: &TreeNode) -> Vec<Option<Amount>> {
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
            n.account.rsplit(':').next().unwrap_or("")
        };
        Row {
            name: name.to_owned(),
            depth,
            own,
            parent: false,
            cells,
            share: 0.0,
            color: 0,
            account: n.account.clone(),
        }
    }

    /// Whether the account's balance is usually negative. Its sign is turned, so that a profit is a positive number,
    /// unless the ledger sets Fava's `invert-income-liabilities-equity` to false.
    fn credit(&self, account: &str) -> bool {
        let [_, liabilities, equity, income, _] = self.book.ledger.options.root_names();
        [liabilities, equity, income, NET_PROFIT]
            .iter()
            .any(|r| account.starts_with(r))
    }

    fn turned(&self, credit: bool) -> bool {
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

    fn amount(&self, n: Decimal, currency: &str) -> Amount {
        Amount {
            exact: n,
            text: self.book.precisions.show(n, currency),
            currency: currency.to_owned(),
            named: self.main.len() > 1,
            gain: None,
        }
    }

    fn signed(&self, n: Decimal, currency: &str) -> String {
        let text = self.book.precisions.show(n, currency);
        if n.is_sign_negative() || n.is_zero() {
            text
        } else {
            format!("+{text}")
        }
    }

    /// An amount in every main currency, zero where there is none.
    fn whole(&self, t: &Totals, credit: bool) -> Vec<Amount> {
        let sign = |n: Decimal| if self.turned(credit) { -n } else { n };
        let main = self.main.iter();
        main.map(|c| self.amount(sign(find(t, c).unwrap_or(Decimal::ZERO)), c))
            .collect()
    }

    fn changes(&self, t: &Totals, credit: bool) -> Vec<Amount> {
        let mut v = self.whole(t, credit);
        for a in &mut v {
            a.text = self.signed(a.exact, &a.currency);
        }
        v
    }

    fn stat(&self, key: &'static str, name: &str, n: &TreeNode, old: Option<&TreeNode>) -> Stat {
        let credit = self.credit(&n.account);
        let change = old.map(|o| {
            let mut t = n.balance_children.clone();
            for (c, n) in o.balance_children.iter() {
                t.add(c, -*n);
            }
            self.changes(&t, credit)
        });
        Stat {
            key,
            name: name.to_owned(),
            amounts: self.whole(&n.balance_children, credit),
            change: change.unwrap_or_default(),
        }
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
        let i = self.book.categories.iter().position(|c| {
            account == c
                || account
                    .strip_prefix(&**c)
                    .is_some_and(|r| r.starts_with(':'))
        });
        i.filter(|i| *i < COLORS).map_or(GREY, |i| i + 1)
    }

    /// Income, expenses and the net profit in each interval, and the expenses by category.
    fn flow(&self, f: &Filtered, asked: &Asked, expenses: &TreeNode) -> Vec<Points> {
        let [_, _, _, income_root, expense_root] = self.book.ledger.options.root_names();
        let under = |a: &str, root: &str| {
            a.strip_prefix(root)
                .is_some_and(|r| r.is_empty() || r.starts_with(':'))
        };
        let named = self.book.categories.len().min(COLORS);
        // income, expenses, both, then the categories with a color, then the other expenses
        let member = |a: &str, into: &mut Vec<usize>| {
            if under(a, income_root) {
                into.extend([0, 2]);
            } else if under(a, expense_root) {
                let i = self.color(a);
                into.extend([1, 2, 2 + if i == GREY { named + 1 } else { i }]);
            }
        };
        let Some(points) = interval_points(f, asked.interval, 4 + named, member, &asked.conversion)
        else {
            return Vec::new();
        };
        let mut sums: Vec<Totals> = self.book.categories[..named]
            .iter()
            .map(|c| node(expenses, c).map_or_else(Totals::default, |n| n.balance_children.clone()))
            .collect();
        let mut rest = expenses.balance_children.clone();
        for (c, n) in sums.iter().flat_map(Totals::iter) {
            rest.add(c, -*n);
        }
        sums.push(rest);
        let make = |currency: &String| {
            let number = |t: &Totals| find(t, currency).unwrap_or(Decimal::ZERO);
            // only the categories there is something in
            let used: Vec<usize> = (0..=named)
                .filter(|i| {
                    points.iter().any(|(_, g)| !number(&g[3 + i]).is_zero())
                        || !number(&sums[*i]).is_zero()
                })
                .collect();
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
            columns.extend(used.iter().map(|i| match self.book.categories.get(*i) {
                Some(c) if *i < named => Column {
                    key: "category",
                    name: c.rsplit(':').next().unwrap_or(c).to_owned(),
                    account: c.clone(),
                    color: i + 1,
                },
                _ => plain("rest", self.w.other),
            }));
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
                    .map(|(r, g)| {
                        let mut cells = vec![
                            show(number(&g[0]), true),
                            show(number(&g[1]), false),
                            show(number(&g[2]), true),
                        ];
                        cells.extend(used.iter().map(|i| show(number(&g[3 + i]), false)));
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
                    .map(|i| show(number(&sums[*i]), false))
                    .collect(),
                columns,
            }
        };
        self.main.iter().map(make).collect()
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
        };
        self.main.iter().map(make).collect()
    }
}

fn node<'n>(n: &'n TreeNode, account: &str) -> Option<&'n TreeNode> {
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
