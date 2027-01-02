//! The reports of a period: the income statement, the balance sheet and the trial balance.

use std::collections::BTreeSet;

use adzuki_core::data::{Amount as Units, Kind};
use adzuki_core::{Date, Decimal};
use adzuki_diag::Lang;
use adzuki_engine::Parsed;
use adzuki_report::budgets::Sums;
use adzuki_report::charts::{interval_points, net_worth_points};
use adzuki_report::filter::{FilterError, Filters};
use adzuki_report::inventory::{Conversion, Totals};
use adzuki_report::period::{self, DateRange, Interval};
use adzuki_report::stats::Standing;
use adzuki_report::tree::{TreeNode, is_under};
use adzuki_report::{Filtered, balance_sheet, income_statement, trial_balance};

use crate::facts::Facts;
use crate::figures::{
    Amount, COLORS, Cell, Figures, GREY, Root, Stat, StatKind, every_currency, find,
    main_currencies, node, part, place,
};
use crate::period::{chosen_interval, neighbor};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Report {
    IncomeStatement,
    BalanceSheet,
    TrialBalance,
}

/// How an account that asks for it stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    /// Nothing was written in it for longer than the ledger allows.
    Late,
    Passed,
    Failed,
    Unchecked,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub account: String,
    /// What it is called here, with the levels joined to it; empty for an account's own postings.
    pub name: String,
    /// Whether the account has a page.
    pub known: bool,
    /// How deep it is indented, up to [`DEEPEST`].
    pub depth: usize,
    /// The account's own postings, apart from its subaccounts'.
    pub own: bool,
    pub parent: bool,
    /// By main currency.
    pub cells: Vec<Option<Cell>>,
    /// The length of its bar, in percent of the longest on the page.
    pub share: f64,
    /// The color of its bar: a category's place from 1, the accent (0) or grey.
    pub color: usize,
    pub mark: Option<Mark>,
    /// For each level down to its own, whether that account there has another after it: the lines of the tree.
    pub lines: Vec<bool>,
}

/// A root account: its total, and the accounts under it.
#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    pub account: String,
    pub root: Option<Root>,
    pub known: bool,
    pub total: Vec<Option<Cell>>,
    pub rows: Vec<Row>,
    pub gains: bool,
}

/// The accounts of a page in one currency alone, each amount with the one cell.
#[derive(Clone, Debug, PartialEq)]
pub struct Tree {
    pub currency: String,
    /// Nothing, in this currency: what a figure without an amount in it is.
    pub zero: Amount,
    pub sections: Vec<Section>,
}

/// The currencies without a column in the sections: a total for each, and the accounts that make it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Others {
    /// A root account's column each, and one for what they come to where the report has that.
    pub roots: Vec<(String, Option<Root>)>,
    pub total: bool,
    pub rows: Vec<OtherRow>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OtherRow {
    /// Empty for the currency's total.
    pub account: String,
    /// The account without its root, which the column says; empty like it.
    pub name: String,
    pub known: bool,
    pub currency: String,
    pub cells: Vec<Option<Amount>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColumnKind {
    Income,
    Expenses,
    Net,
    Category,
    /// The expenses of no category with a color.
    OtherExpenses,
    Source,
    OtherIncome,
    Budget,
    Worth,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Column {
    pub kind: ColumnKind,
    /// The category or source; empty for the rest.
    pub account: String,
    pub color: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Point {
    pub range: DateRange,
    pub cells: Vec<Amount>,
}

/// What a chart draws, in one currency.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Points {
    pub currency: String,
    pub interval: Interval,
    /// Whether income is kept as a negative number.
    pub booked: bool,
    pub columns: Vec<Column>,
    pub rows: Vec<Point>,
    /// The categories' and sources' sums over the whole period.
    pub sums: Vec<Amount>,
    /// The income, the expenses and what is left of the whole period.
    pub flow: Vec<Amount>,
}

/// An account with a budget in the period, and what was spent of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Budgeted {
    pub account: String,
    /// The account without its root; empty for the root, all expenses.
    pub name: String,
    pub known: bool,
    pub spent: Amount,
    pub budget: Amount,
    pub left: Amount,
    /// What was spent in other currencies with no price to count it in the budget's.
    pub uncounted: Vec<Amount>,
    /// How much of the bar is full, in percent.
    pub share: f64,
    pub over: bool,
}

/// A report. Nothing at all in the period leaves it without sections and other currencies.
#[derive(Clone, Debug, PartialEq)]
pub struct Statement {
    pub report: Report,
    /// The period, if one was asked for.
    pub range: Option<DateRange>,
    /// The currencies with a column, the first leading.
    pub main: Vec<String>,
    /// The period before, which the changes are since.
    pub since: Option<String>,
    pub stats: Vec<Stat>,
    /// By main currency.
    pub points: Vec<Points>,
    /// The roots on the leading side first.
    pub sections: Vec<Section>,
    /// Which roots are on that side.
    pub leading: Vec<String>,
    pub others: Option<Others>,
    /// The largest first, by currency.
    pub budgets: Vec<Budgeted>,
}

impl Statement {
    pub fn is_empty(&self) -> bool {
        self.sections.is_empty() && self.others.is_none()
    }

    /// Whether one table has a column for each currency: more than two side by side leave the names no room in half of
    /// the width.
    pub fn is_wide(&self) -> bool {
        self.main.len() > 2 && !self.is_empty()
    }
}

/// What is asked of a report, as the filters have it.
#[derive(Clone, Debug, Default)]
pub struct Query {
    /// `2026`, `2026-Q4`, `2026-12`, `month`…; empty for all there is.
    pub time: String,
    pub account: String,
    pub filter: String,
    /// `at_cost`, `at_value`, `units` or a currency; empty for `at_cost`.
    pub conversion: String,
    /// `year`, `quarter`, `month`, `week`, `day`, or empty for one that fits the period.
    pub interval: String,
}

/// Why there is no report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    /// Files that couldn't be read: the totals would be wrong, so none is given (deviation 21).
    Incomplete(Vec<String>),
    Time,
    Filter(FilterError),
}

/// The entries a request asks for, of any time.
pub fn filters(account: &str, filter: &str) -> Result<Filters, Problem> {
    Filters::new(Some(account), Some(filter)).map_err(Problem::Filter)
}

/// The entries of `time` that the filters keep.
pub fn filtered<'a>(
    ledger: &'a Parsed,
    facts: &Facts,
    time: &str,
    filters: &Filters,
    today: Date,
) -> Result<Filtered<'a>, Problem> {
    let range = if time.is_empty() {
        None
    } else {
        let r = period::parse(time, facts.fava.fiscal_year_end, today);
        Some(r.map_err(|_| Problem::Time)?)
    };
    Ok(Filtered::with(ledger, filters, range))
}

/// The report `query` asks for.
pub fn statement(
    ledger: &Parsed,
    facts: &Facts,
    report: Report,
    query: &Query,
    now: (Lang, Date),
) -> Result<Statement, Problem> {
    Ok(asked(ledger, facts, report, query, now, false)?.0)
}

/// The report with a place for every currency, main or not, none beside them, and its accounts once more for each
/// currency alone.
pub fn by_currency(
    ledger: &Parsed,
    facts: &Facts,
    report: Report,
    query: &Query,
    now: (Lang, Date),
) -> Result<(Statement, Vec<Tree>), Problem> {
    asked(ledger, facts, report, query, now, true)
}

fn asked(
    ledger: &Parsed,
    facts: &Facts,
    report: Report,
    query: &Query,
    (lang, today): (Lang, Date),
    each: bool,
) -> Result<(Statement, Vec<Tree>), Problem> {
    if !ledger.unread.is_empty() {
        return Err(Problem::Incomplete(ledger.unread.clone()));
    }
    let filters = filters(&query.account, &query.filter)?;
    let at = |time: &str| filtered(ledger, facts, time, &filters, today);
    let f = at(&query.time)?;
    let before = || {
        let time = neighbor(&query.time, -1)?;
        let f = at(&time).ok()?;
        Some((time, f))
    };
    let shown = Shown {
        conversion: Conversion::parse(match &*query.conversion {
            "" => "at_cost",
            c => c,
        }),
        interval: chosen_interval(&query.interval, &f),
    };
    Ok(made(facts, report, &f, &shown, before, (lang, today), each))
}

/// How amounts are converted, and the step of the charts.
pub struct Shown {
    pub conversion: Conversion,
    pub interval: Interval,
}

/// The report of entries already chosen; `before` is asked for the period before when the report compares with it.
pub fn of<'a>(
    facts: &Facts,
    report: Report,
    f: &Filtered,
    shown: &Shown,
    before: impl FnOnce() -> Option<(String, Filtered<'a>)>,
    now: (Lang, Date),
) -> Statement {
    made(facts, report, f, shown, before, now, false).0
}

fn made<'a>(
    facts: &Facts,
    report: Report,
    f: &Filtered,
    shown: &Shown,
    before: impl FnOnce() -> Option<(String, Filtered<'a>)>,
    (lang, today): (Lang, Date),
    each: bool,
) -> (Statement, Vec<Tree>) {
    let conversion = &shown.conversion;
    // each root in Fava's order; the net profit isn't an account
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
    let main = if each {
        every_currency(facts, &roots)
    } else {
        main_currencies(facts, &roots)
    };
    let figures = Figures {
        ledger: f.ledger,
        facts,
        lang,
        today,
        end: f.range.map(|r| r.end),
        main: &main,
        sorted: report != Report::TrialBalance,
    };
    let mut out = Statement {
        report,
        range: f.range,
        main: main.clone(),
        since: None,
        stats: Vec::new(),
        points: Vec::new(),
        sections: roots.iter().filter_map(|n| figures.section(n)).collect(),
        leading: Vec::new(),
        others: figures.others(&roots, profit.as_ref()),
        budgets: Vec::new(),
    };
    one_scale(&mut out.sections);
    if out.sections.iter().all(|s| s.rows.is_empty()) && out.others.is_none() {
        out.sections.clear();
        return (out, Vec::new());
    }
    if report == Report::IncomeStatement {
        // the longer list first, the other currencies under the shorter
        out.sections.reverse();
    }
    // what is owned and spent on one side, where it comes from on the other
    out.leading = match report {
        Report::TrialBalance => {
            let [assets, _, _, _, expenses] = f.ledger.options.root_names();
            vec![assets.to_string(), expenses.to_string()]
        }
        _ => (out.sections.iter().take(1))
            .map(|s| s.account.clone())
            .collect(),
    };
    if !out.is_wide() {
        let leading = &out.leading;
        (out.sections).sort_by_key(|s| !leading.contains(&s.account));
    }
    match (report, roots.as_slice(), profit) {
        (Report::IncomeStatement, [income, expenses], Some(net)) => {
            let before = before();
            let old = (before.as_ref()).map(|(_, f)| income_statement(f, conversion));
            let old = |i: usize| old.as_ref().map(|o| &o[i]);
            out.stats = vec![
                figures.stat(StatKind::Net, &net, old(1)),
                figures.stat(StatKind::Income, income, old(0)),
                figures.stat(StatKind::Expenses, expenses, old(2)),
            ];
            out.since = before.map(|(t, _)| t);
            out.points = figures.flow(f, shown, income, expenses);
            out.budgets = figures.budgets(f, expenses);
        }
        (Report::BalanceSheet, [assets, liabilities, _], _) => {
            let mut net = assets.balance_children.clone();
            for (c, n) in liabilities.balance_children.iter() {
                net.add(c, *n);
            }
            out.stats = vec![
                figures.of_totals(StatKind::Worth, &net, false).short(),
                figures.stat(StatKind::Assets, assets, None),
                figures.stat(StatKind::Liabilities, liabilities, None),
            ];
            if let Some((_, cost)) = &assets.cost {
                let mut gain = assets.balance_children.clone();
                for (c, n) in cost.iter() {
                    gain.add(c, -*n);
                }
                (out.stats).push(figures.of_totals(StatKind::Gain, &gain, false).short());
            }
            out.points = figures.worth(f, shown);
        }
        (_, _, Some(total)) => out.stats = vec![figures.stat(StatKind::Total, &total, None)],
        _ => {}
    }
    let mut trees = Vec::new();
    if each {
        trees = figures.trees(&roots);
        let place = |s: &Section| out.sections.iter().position(|x| x.account == s.account);
        (trees.iter_mut()).for_each(|t| t.sections.sort_by_key(place));
    } else if out.is_wide() {
        // the table has each currency's; a figure says how the first changed
        out.stats.iter_mut().for_each(|s| s.change.truncate(1));
    }
    (out, trees)
}

/// The bars of one page share one scale: a small debt isn't drawn as long as a large worth. In decimals, so that the
/// same ledger at another scale draws the same bars, as hidden amounts need.
fn one_scale(sections: &mut [Section]) {
    let size = |r: &Row| {
        let first = r.cells.first().and_then(Option::as_ref);
        first.map_or(Decimal::ZERO, |a| a.amount.exact.abs())
    };
    let longest = (sections.iter())
        .flat_map(|s| s.rows.iter().map(size))
        .max()
        .unwrap_or(Decimal::ZERO);
    let hundredth = Decimal::new(false, 1, -2);
    if longest.is_zero() {
        return;
    }
    for r in sections.iter_mut().flat_map(|s| s.rows.iter_mut()) {
        let share = size(r).scaleb(2).checked_div(longest);
        if let Ok(n) = share.and_then(|n| n.quantize(hundredth)) {
            r.share = place(n);
        }
    }
}

/// A section in its first currency alone; `None` with nothing in it.
fn alone(mut s: Section, zero: &Amount) -> Option<Section> {
    let only = |cells: &mut Vec<Option<Cell>>| {
        let nothing = || Cell {
            amount: zero.clone(),
            gain: None,
        };
        let first = cells.first_mut().and_then(Option::take);
        *cells = vec![Some(first.unwrap_or_else(nothing))];
    };
    let has = |cells: &[Option<Cell>]| cells.first().is_some_and(Option::is_some);
    let mut rows: Vec<Row> = Vec::new();
    // from the last, so that those under a row are there before it, the nearest at the end
    for mut r in std::mem::take(&mut s.rows).into_iter().rev() {
        let under = |x: &Row| is_under(&x.account, &r.account);
        if r.own {
            if !has(&r.cells) {
                continue;
            }
        } else {
            let n = rows.iter().rev().take_while(|x| under(x)).count();
            // its own postings are all there is: the row says so itself
            if n == 1 && rows.last().is_some_and(|x| x.own && x.account == r.account) {
                rows.pop();
            }
            r.parent = rows.last().is_some_and(under);
            if !r.parent && !has(&r.cells) {
                continue;
            }
        }
        only(&mut r.cells);
        rows.push(r);
    }
    rows.reverse();
    if rows.is_empty() && !has(&s.total) {
        return None;
    }
    only(&mut s.total);
    join(&mut rows);
    s.gains = (rows.iter().flat_map(|r| &r.cells))
        .chain(&s.total)
        .flatten()
        .any(|a| a.gain.is_some());
    s.rows = rows;
    Some(s)
}

/// Sets the lines of a tree by the depths of its rows.
fn join(rows: &mut [Row]) {
    let mut more: Vec<bool> = Vec::new();
    for r in rows.iter_mut().rev() {
        more.resize(r.depth + 1, false);
        r.lines.clone_from(&more);
        more[r.depth] = true;
    }
}

pub const DEEPEST: usize = 8;

/// An account without its root; empty for a root.
fn under_root(account: &str) -> &str {
    account.split_once(':').map_or("", |(_, under)| under)
}

fn units(a: &Units) -> Option<(Decimal, &str)> {
    Some((*a.number.as_option()?, a.currency.as_option()?))
}

impl Figures<'_> {
    /// Whether the account has a page: a posting or an opening names it.
    pub fn known(&self, account: &str) -> bool {
        self.facts.known.contains(account)
    }

    pub fn mark(&self, account: &str) -> Option<Mark> {
        let (standing, last) = self.facts.standing.get(account)?;
        let days = last.map(|d| self.today.ordinal() - d.ordinal());
        Some(
            if days.is_some_and(|n| n > self.facts.fava.lookback_days.into()) {
                Mark::Late
            } else {
                match standing {
                    Standing::Passed => Mark::Passed,
                    Standing::Failed => Mark::Failed,
                    Standing::Unchecked => Mark::Unchecked,
                }
            },
        )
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
            first.map_or(0.0, |a| place(a.amount.exact).abs())
        };
        // the one row's name can do without a level the others would share (`US:Chase:Slate`)
        if let [row] = rows.as_mut_slice()
            && row.name.matches(':').count() > 1
            && let Some((_, rest)) = row.name.split_once(':')
        {
            row.name = rest.to_owned();
        }
        let longest = rows.iter().map(size).fold(0.0, f64::max);
        let [_, liabilities, equity, _, expenses] = self.ledger.options.root_names();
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
        join(&mut rows);
        Some(Section {
            root: self.root(&root.account),
            known: self.known(&root.account),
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

    /// `roots` in each of the main currencies alone. The levels are those of the whole: an account is where it is in
    /// every currency, and one that holds nothing of it is there only for those under it that do.
    pub fn trees(&self, roots: &[TreeNode]) -> Vec<Tree> {
        let tree = |c: &String| {
            // the first has the order
            let mut main = vec![c.clone()];
            main.extend(self.main.iter().filter(|m| *m != c).cloned());
            let one = Figures {
                main: &main,
                ..*self
            };
            let zero = self.amount(Decimal::ZERO, c);
            Tree {
                currency: c.clone(),
                sections: (roots.iter())
                    .filter_map(|n| one.section(n).and_then(|s| alone(s, &zero)))
                    .collect(),
                zero,
            }
        };
        self.main.iter().map(tree).collect()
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
            .facts
            .closed
            .get(&n.account)
            .is_some_and(|d| self.end.is_none_or(|end| *d < end));
        let fava = &self.facts.fava;
        self.facts.accounts.contains(&n.account)
            && (fava.show_closed || !closed)
            && fava.show_zero_balance.unwrap_or(false)
            && (fava.show_zero_transactions || n.has_txns)
    }

    fn row(&self, n: &TreeNode, depth: usize, own: bool) -> Row {
        let cells = if own {
            self.own(n)
        } else {
            let cost = n.cost.as_ref().map(|c| &c.1);
            self.cells(&n.balance_children, cost, self.credit(&n.account))
        };
        let name = if own {
            ""
        } else {
            self.facts.label(&n.account, self.lang)
        };
        Row {
            name: name.to_owned(),
            known: self.known(&n.account),
            depth,
            own,
            parent: false,
            cells,
            share: 0.0,
            color: 0,
            mark: self.mark(&n.account).filter(|_| !own),
            lines: Vec::new(),
            account: n.account.clone(),
        }
    }

    /// The other currencies: each root's total of one in a column, then the accounts' own balances.
    fn others(&self, roots: &[TreeNode], total: Option<&TreeNode>) -> Option<Others> {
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
            Some(self.amount(self.read(n, self.credit(account)), c))
        };
        let mut rows = Vec::new();
        for c in currencies {
            let columns = roots.iter().chain(total);
            rows.push(OtherRow {
                account: String::new(),
                name: String::new(),
                known: false,
                currency: c.clone(),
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
                rows.push(OtherRow {
                    name: under_root(&n.account).to_owned(),
                    account: n.account.clone(),
                    known: self.known(&n.account),
                    currency: c.clone(),
                    cells,
                });
            }
        }
        Some(Others {
            roots: (roots.iter())
                .map(|n| (n.account.clone(), self.root(&n.account)))
                .collect(),
            total: total.is_some(),
            rows,
        })
    }

    fn color(&self, account: &str) -> usize {
        part(&self.facts.categories, account).map_or(GREY, |i| i + 1)
    }

    /// Income, expenses and the net profit in each interval, the expenses by category and the income by source.
    pub fn flow(
        &self,
        f: &Filtered,
        shown: &Shown,
        income: &TreeNode,
        expenses: &TreeNode,
    ) -> Vec<Points> {
        let named = |all: &[String]| all.len().min(COLORS);
        let categories = &self.facts.categories[..named(&self.facts.categories)];
        let sources = &self.facts.sources[..named(&self.facts.sources)];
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
        let Some(points) = interval_points(f, shown.interval, groups, member, &shown.conversion)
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
            let plain = |kind| Column {
                kind,
                account: String::new(),
                color: 0,
            };
            let mut columns = vec![
                plain(ColumnKind::Income),
                plain(ColumnKind::Expenses),
                plain(ColumnKind::Net),
            ];
            columns.extend(used.iter().map(|&i| {
                let (parts, i, kind, rest) = if credit(i) {
                    (
                        sources,
                        3 + i - after,
                        ColumnKind::Source,
                        ColumnKind::OtherIncome,
                    )
                } else {
                    (
                        categories,
                        i,
                        ColumnKind::Category,
                        ColumnKind::OtherExpenses,
                    )
                };
                parts.get(i).map_or_else(
                    || plain(rest),
                    |c| Column {
                        kind,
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
                columns.push(plain(ColumnKind::Budget));
            }
            let show = |n: Decimal, credit: bool| self.amount(self.read(n, credit), currency);
            Points {
                currency: currency.clone(),
                interval: shown.interval,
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
                        Point { range: *r, cells }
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
                        let Some((n, other)) = p.units.as_ref().and_then(units) else {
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
                    .map(|(o, n)| self.amount(*n, o))
                    .collect();
                out.push(Budgeted {
                    account: account.to_owned(),
                    name: under_root(account).to_owned(),
                    known: self.known(account),
                    share: (place(spent) / place(budget)).clamp(0.0, 1.0) * 100.0,
                    over: spent > budget,
                    spent: self.amount(spent, &c),
                    left: self.amount(budget - spent, &c),
                    budget: self.amount(budget, &c),
                    uncounted,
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
        out
    }

    /// The net worth at the end of each interval.
    fn worth(&self, f: &Filtered, shown: &Shown) -> Vec<Points> {
        let Some(points) = net_worth_points(f, shown.interval, &shown.conversion) else {
            return Vec::new();
        };
        let make = |currency: &String| Points {
            currency: currency.clone(),
            interval: shown.interval,
            booked: false,
            columns: vec![Column {
                kind: ColumnKind::Worth,
                account: String::new(),
                color: 0,
            }],
            rows: points
                .iter()
                .map(|(r, t)| Point {
                    range: *r,
                    cells: vec![self.amount(find(t, currency).unwrap_or(Decimal::ZERO), currency)],
                })
                .collect(),
            sums: Vec::new(),
            flow: Vec::new(),
        };
        self.main.iter().map(make).collect()
    }
}
