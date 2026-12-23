//! The report pages: a request's parameters, the reports they ask for, and the rows the template shows.

use std::collections::BTreeSet;

use adzuki_core::{Date, Decimal};
use adzuki_report::filter::{FilterError, Filters};
use adzuki_report::inventory::{Conversion, Totals};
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

/// An amount in a cell: rounded for reading, exact in `data-n`.
struct Amount {
    exact: Decimal,
    text: String,
    currency: String,
    /// Whether to write the currency too: it has no column of its own.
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
    /// A total under the double rule.
    total: bool,
    cells: Vec<Vec<Amount>>,
}

struct Table {
    rows: Vec<Row>,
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
    years: Vec<u16>,
    accounts: &'a BTreeSet<String>,
    problem: Option<String>,
    unread: &'a [String],
    errors: usize,
    /// The operating currencies' columns; the other currencies share the last one.
    currencies: &'a [String],
    other: bool,
    /// The columns of a wide page, each its tables from the top.
    columns: Vec<Vec<Table>>,
}

pub fn render(book: &Book, report: Report, query: &str, w: &Words, today: Date) -> Response {
    let [time, account, filter, conversion] =
        ["time", "account", "filter", "conversion"].map(|k| url::get(query, k));
    let conversion = if conversion.is_empty() {
        "at_cost".to_owned()
    } else {
        conversion
    };
    let kept = url::query(&[
        ("time", &time),
        ("account", &account),
        ("filter", &filter),
        (
            "conversion",
            if conversion == "at_cost" {
                ""
            } else {
                &conversion
            },
        ),
    ]);
    let mut page = Page {
        w,
        title: &book.title,
        heading: report.name(w),
        range: None,
        nav: Report::ALL
            .into_iter()
            .map(|r| Link {
                name: r.name(w),
                href: format!("{}{kept}", r.path()),
                current: r == report,
            })
            .collect(),
        path: report.path(),
        conversions: conversions(book, &conversion, w),
        years: book.years(),
        accounts: &book.accounts,
        problem: None,
        unread: &book.ledger.unread,
        errors: book.ledger.errors.len(),
        currencies: &book.operating_currencies,
        other: false,
        columns: Vec::new(),
        time,
        account,
        filter,
    };
    let mut status = 200;
    // an incomplete ledger's totals are wrong: none is shown (deviation 21)
    if page.unread.is_empty() {
        match filtered(book, &page.time, &page.account, &page.filter, w, today) {
            Ok(f) => {
                page.range = f
                    .range
                    .map(|r| format!("{} – {}", r.begin, r.end_inclusive()));
                fill(&mut page, book, report, &f, &Conversion::parse(&conversion));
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

fn fill(page: &mut Page, book: &Book, report: Report, f: &Filtered, conversion: &Conversion) {
    let rows = Rows {
        book,
        end: f.range.map(|r| r.end),
        w: page.w,
    };
    match report {
        Report::IncomeStatement => {
            let [income, profit, expenses] = income_statement(f, conversion);
            page.columns = vec![
                vec![rows.table(&income), rows.total(&profit, page.w.net_profit)],
                vec![rows.table(&expenses)],
            ];
        }
        Report::BalanceSheet => {
            let [assets, liabilities, equity] = balance_sheet(f, conversion);
            page.columns = vec![
                vec![rows.table(&assets)],
                vec![rows.table(&liabilities), rows.table(&equity)],
            ];
        }
        Report::TrialBalance => {
            let root = trial_balance(f, conversion);
            let mut tables: Vec<Table> = root.children.iter().map(|n| rows.table(n)).collect();
            tables.push(rows.total(&root, page.w.total));
            page.columns = vec![tables];
        }
    }
    page.columns
        .iter_mut()
        .for_each(|c| c.retain(|t| !t.rows.is_empty()));
    page.columns.retain(|c| !c.is_empty());
    let shown = || page.columns.iter().flatten().flat_map(|t| &t.rows);
    // a total of nothing
    if shown().all(|r| r.total) {
        page.columns.clear();
        return;
    }
    page.other = shown().any(|r| r.cells.last().is_some_and(|c| !c.is_empty()));
}

struct Rows<'a> {
    book: &'a Book,
    /// The day after the period's last.
    end: Option<Date>,
    w: &'a Words,
}

const DEEPEST: usize = 8;

impl Rows<'_> {
    fn table(&self, n: &TreeNode) -> Table {
        let mut rows = Vec::new();
        self.add(n, 0, &mut rows);
        Table { rows }
    }

    fn total(&self, n: &TreeNode, name: &str) -> Table {
        let mut row = self.row(n, 0, false);
        name.clone_into(&mut row.name);
        row.total = true;
        for (cell, currency) in row.cells.iter_mut().zip(&self.book.operating_currencies) {
            if cell.is_empty() {
                cell.push(self.amount(Decimal::ZERO, currency, None));
            }
        }
        Table { rows: vec![row] }
    }

    /// Adds the account's rows, and says whether there are any: one is left out as Fava's options say when it and
    /// everything under it is empty.
    fn add(&self, n: &TreeNode, depth: usize, out: &mut Vec<Row>) -> bool {
        let at = out.len();
        out.push(self.row(n, depth, false));
        if !n.children.is_empty() && !n.balance.is_empty() {
            out.push(self.row(n, depth + 1, true));
        }
        let mut any = false;
        for c in &n.children {
            any |= self.add(c, depth + 1, out);
        }
        let shown = any || !n.balance_children.is_empty() || self.shows_empty(n);
        if !shown {
            out.truncate(at);
        } else if !any {
            // no subaccount is shown, so the account's own row says it all
            out.truncate(at + 1);
        } else {
            out[at].parent = true;
        }
        shown
    }

    fn shows_empty(&self, n: &TreeNode) -> bool {
        let closed = self
            .book
            .closed
            .get(&n.account)
            .is_some_and(|d| self.end.is_none_or(|end| *d < end));
        let fava = &self.book.fava;
        self.book.accounts.contains(&n.account)
            && (fava.show_closed || !closed)
            && (fava.show_zero_balance || !n.balance.is_empty())
            && (fava.show_zero_transactions || n.has_txns)
    }

    fn row(&self, n: &TreeNode, depth: usize, own: bool) -> Row {
        let (balance, cost) = if own {
            (&n.balance, n.cost.as_ref().map(|c| &c.0))
        } else {
            (&n.balance_children, n.cost.as_ref().map(|c| &c.1))
        };
        let name = if own {
            self.w.own
        } else {
            n.account.rsplit(':').next().unwrap_or("")
        };
        Row {
            name: name.to_owned(),
            depth: depth.min(DEEPEST),
            own,
            parent: false,
            total: false,
            cells: self.cells(balance, cost, self.credit(&n.account)),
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

    fn cells(&self, balance: &Totals, cost: Option<&Totals>, credit: bool) -> Vec<Vec<Amount>> {
        let inverted = credit && self.book.fava.invert.unwrap_or(true);
        let operating = &self.book.operating_currencies;
        let mut cells: Vec<Vec<Amount>> = (0..=operating.len()).map(|_| Vec::new()).collect();
        let sign = |n: Decimal| if inverted { -n } else { n };
        let find = |t: &Totals, c: &str| t.iter().find(|(k, _)| *k == c).map(|(_, n)| *n);
        // a position worth nothing now still has the cost it lost
        let currencies: BTreeSet<&String> = balance
            .iter()
            .chain(cost.iter().flat_map(|c| c.iter()))
            .map(|(c, _)| c)
            .collect();
        for currency in currencies {
            let value = find(balance, currency).unwrap_or(Decimal::ZERO);
            let gain = cost.map(|t| value - find(t, currency).unwrap_or(Decimal::ZERO));
            let gain = gain.map(|g| (sign(g), g.is_sign_negative() == credit));
            let i = operating
                .iter()
                .position(|c| c == currency)
                .unwrap_or(operating.len());
            cells[i].push(self.amount(sign(value), currency, gain));
        }
        cells
    }

    fn amount(&self, n: Decimal, currency: &str, gain: Option<(Decimal, bool)>) -> Amount {
        let show = |n| self.book.precisions.show(n, currency);
        Amount {
            exact: n,
            text: show(n),
            currency: currency.to_owned(),
            named: !self.book.operating_currencies.iter().any(|c| c == currency),
            gain: gain.filter(|(g, _)| !g.is_zero()).map(|(g, good)| {
                let text = show(g);
                Gain {
                    exact: g,
                    text: if g.is_sign_negative() {
                        text
                    } else {
                        format!("+{text}")
                    },
                    good,
                }
            }),
        }
    }
}
