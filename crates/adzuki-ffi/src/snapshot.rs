//! One load of a ledger, kept as it was, and the pages computed from it (`adzuki-view`): what an app shows stays what
//! was loaded with it, whatever is set in its `LedgerDb` afterwards, as a check before a save does.
//!
//! Amounts carry their text, so that every app writes them alike; `exact` is for where a chart draws them.

use std::sync::{Arc, OnceLock};

use adzuki_core::Date;
use adzuki_diag::Lang;
use adzuki_engine::Parsed;
use adzuki_report::filter::FilterError;
use adzuki_view::period::{interval_name, time_of};
use adzuki_view::{Facts, figures, statement as view};

/// A load that no later one changes. Safe to ask from any thread.
#[derive(uniffi::Object)]
pub struct LedgerSnapshot {
    pub(crate) ledger: Parsed,
    generation: u64,
    /// read from the ledger when a page is first asked for, so that a load only checked doesn't pay for it
    facts: OnceLock<Facts>,
}

/// A load as `load_delta` sends it, and the same load to ask pages of.
#[derive(uniffi::Record)]
pub struct SnapshotLoad {
    pub delta: Vec<u8>,
    pub snapshot: Arc<LedgerSnapshot>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum PageLanguage {
    English,
    Chinese,
}

/// A root account, whatever the ledger calls it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum RootKind {
    Assets,
    Liabilities,
    Equity,
    Income,
    Expenses,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct StatementRoot {
    pub account: String,
    pub kind: Option<RootKind>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum StatementReport {
    IncomeStatement,
    BalanceSheet,
    TrialBalance,
}

/// What is asked of a report, each as Rava's address has it; empty for what it has by itself.
#[derive(Clone, Debug, Default, PartialEq, Eq, uniffi::Record)]
pub struct StatementQuery {
    /// `2026`, `2026-Q4`, `2026-12`, `month`…
    pub time: String,
    pub account: String,
    pub filter: String,
    /// `at_cost`, `at_value`, `units` or a currency; empty for `at_cost`.
    pub conversion: String,
    /// `year`, `quarter`, `month`, `week` or `day`.
    pub interval: String,
}

/// Why there is no report.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum StatementProblem {
    /// These files couldn't be read, so any total would be wrong.
    #[error("files not read: {}", files.join(", "))]
    Incomplete { files: Vec<String> },
    #[error("not a time")]
    Time,
    #[error("the filter has {text} where it can't be")]
    FilterUnexpected { text: String },
    #[error("the filter ends before it is complete")]
    FilterEnd,
    #[error("not a pattern: {text}")]
    FilterPattern { text: String },
    /// `today` isn't a date.
    #[error("not a day: {text}")]
    Today { text: String },
}

/// An amount as it is read, its sign already turned for accounts kept as credits.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PageAmount {
    /// Every digit, for drawing and comparing.
    pub exact: String,
    /// Rounded and grouped, without the currency.
    pub text: String,
    /// `text` as a change, with a plus when it is more.
    pub signed: String,
    pub currency: String,
}

/// The value less the cost.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PageGain {
    pub amount: PageAmount,
    /// The owner is better off.
    pub good: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct StatementCell {
    pub amount: PageAmount,
    pub gain: Option<PageGain>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum StatementFigureKind {
    Net,
    Income,
    Expenses,
    Worth,
    Assets,
    Liabilities,
    Gain,
    Total,
}

/// A headline number.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct StatementFigure {
    pub kind: StatementFigureKind,
    /// In each main currency; of more than two, the first and those there is something in.
    pub amounts: Vec<PageAmount>,
    /// What it holds in currencies not counted in.
    pub besides: Vec<PageAmount>,
    /// Since the period before; empty when it isn't compared.
    pub change: Vec<PageAmount>,
}

/// How an account with `fava-uptodate-indication` stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum AccountMark {
    Late,
    Passed,
    Failed,
    Unchecked,
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct StatementRow {
    pub account: String,
    /// Empty for an account's own postings (`own`): the app has a word for them.
    pub name: String,
    /// The account has a page.
    pub known: bool,
    pub depth: u32,
    pub own: bool,
    pub parent: bool,
    /// By main currency.
    pub cells: Vec<Option<StatementCell>>,
    /// The length of its bar, in percent of the longest on the page.
    pub share: f64,
    /// A category's color, from 1; 0 for the accent.
    pub color: u32,
    pub mark: Option<AccountMark>,
    /// For each level down to its own, whether that account there has another after it: the lines of the tree.
    pub lines: Vec<bool>,
}

/// A root account.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct StatementSection {
    pub account: String,
    pub kind: Option<RootKind>,
    pub known: bool,
    pub total: Vec<Option<StatementCell>>,
    pub rows: Vec<StatementRow>,
    /// Some row has a gain.
    pub gains: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct StatementOther {
    /// Empty for the currency's total.
    pub account: String,
    /// The account without its root; empty like it.
    pub name: String,
    pub known: bool,
    pub currency: String,
    pub cells: Vec<Option<PageAmount>>,
}

/// The currencies without a column of their own.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct StatementOthers {
    /// A root account's column each, and with `total` one for what they come to.
    pub roots: Vec<StatementRoot>,
    pub total: bool,
    pub rows: Vec<StatementOther>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum StatementColumnKind {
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

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct StatementColumn {
    pub kind: StatementColumnKind,
    /// The category or source, and what it is called; both empty for the rest.
    pub account: String,
    pub name: String,
    pub color: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct StatementPoint {
    /// The period as a query's `time` takes it.
    pub time: String,
    /// Its last day.
    pub last: String,
    /// By column.
    pub cells: Vec<PageAmount>,
}

/// What a chart draws, in one currency.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct StatementChart {
    pub currency: String,
    /// As a query's `interval` has it.
    pub interval: String,
    /// Income is kept as a negative number.
    pub booked: bool,
    pub columns: Vec<StatementColumn>,
    pub points: Vec<StatementPoint>,
    /// The categories' and sources' sums over the whole period.
    pub sums: Vec<PageAmount>,
    /// The income, the expenses and what is left of the whole period.
    pub flow: Vec<PageAmount>,
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct StatementBudget {
    pub account: String,
    /// The account without its root; empty for the root, all expenses.
    pub name: String,
    pub known: bool,
    pub spent: PageAmount,
    pub budget: PageAmount,
    pub left: PageAmount,
    /// Spent in currencies with no price to count them in the budget's.
    pub uncounted: Vec<PageAmount>,
    /// How much of the bar is full, in percent.
    pub share: f64,
    pub over: bool,
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct Statement {
    /// The currencies with a column, the first leading.
    pub main: Vec<String>,
    /// One table has a column for each currency, as there are more than two.
    pub wide: bool,
    /// The period before, which the changes are since.
    pub since: Option<String>,
    pub figures: Vec<StatementFigure>,
    pub charts: Vec<StatementChart>,
    /// Empty, like `others`, when there is nothing in the period.
    pub sections: Vec<StatementSection>,
    /// The roots on the leading side.
    pub leading: Vec<String>,
    pub others: Option<StatementOthers>,
    pub budgets: Vec<StatementBudget>,
}

/// A page's accounts in one currency alone: every row has the one cell.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct CurrencyTree {
    pub currency: String,
    /// What a figure without an amount in this currency is.
    pub zero: PageAmount,
    /// Without the roots there is nothing of it in.
    pub sections: Vec<StatementSection>,
}

/// A report to be read one currency at a time. `page` has a place for each of them, and no others beside.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct StatementByCurrency {
    pub page: Statement,
    /// The operating currencies first, then those of the most accounts.
    pub trees: Vec<CurrencyTree>,
}

impl PageLanguage {
    pub(crate) fn lang(self) -> Lang {
        match self {
            Self::English => Lang::En,
            Self::Chinese => Lang::Zh,
        }
    }
}

impl LedgerSnapshot {
    pub(crate) fn facts(&self) -> &Facts {
        self.facts.get_or_init(|| Facts::new(&self.ledger))
    }

    pub(crate) fn new(ledger: Parsed, generation: u64) -> Arc<Self> {
        Arc::new(Self {
            ledger,
            generation,
            facts: OnceLock::new(),
        })
    }
}

#[uniffi::export]
impl LedgerSnapshot {
    /// The number of the load it is, as `load_delta` counts them.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// A report as Rava shows it. `today` is the app's day, `2026-12-31`.
    pub fn statement(
        &self,
        report: StatementReport,
        query: StatementQuery,
        language: PageLanguage,
        today: String,
    ) -> Result<Statement, StatementProblem> {
        let day = date(&today).ok_or(StatementProblem::Today { text: today })?;
        let (facts, lang, query) = (self.facts(), language.lang(), query.into());
        let s = view::statement(&self.ledger, facts, report.into(), &query, (lang, day))?;
        Ok(sent(s, facts, lang))
    }

    /// The report for a narrow page, which has room for one currency.
    pub fn statement_by_currency(
        &self,
        report: StatementReport,
        query: StatementQuery,
        language: PageLanguage,
        today: String,
    ) -> Result<StatementByCurrency, StatementProblem> {
        let day = date(&today).ok_or(StatementProblem::Today { text: today })?;
        let (facts, lang, query) = (self.facts(), language.lang(), query.into());
        let (page, trees) =
            view::by_currency(&self.ledger, facts, report.into(), &query, (lang, day))?;
        Ok(StatementByCurrency {
            page: sent(page, facts, lang),
            trees: trees.into_iter().map(tree).collect(),
        })
    }
}

impl From<StatementReport> for view::Report {
    fn from(r: StatementReport) -> Self {
        match r {
            StatementReport::IncomeStatement => Self::IncomeStatement,
            StatementReport::BalanceSheet => Self::BalanceSheet,
            StatementReport::TrialBalance => Self::TrialBalance,
        }
    }
}

impl From<StatementQuery> for view::Query {
    fn from(q: StatementQuery) -> Self {
        Self {
            time: q.time,
            account: q.account,
            filter: q.filter,
            conversion: q.conversion,
            interval: q.interval,
        }
    }
}

pub(crate) fn tree(t: view::Tree) -> CurrencyTree {
    CurrencyTree {
        currency: t.currency,
        zero: figure(&t.zero),
        sections: t.sections.into_iter().map(section).collect(),
    }
}

pub(crate) fn date(text: &str) -> Option<Date> {
    let mut parts = text.split('-');
    let mut next = || parts.next();
    let day = Date::new(
        next()?.parse().ok()?,
        next()?.parse().ok()?,
        next()?.parse().ok()?,
    );
    day.filter(|d| d.to_string() == text)
}

impl From<view::Problem> for StatementProblem {
    fn from(p: view::Problem) -> Self {
        match p {
            view::Problem::Incomplete(files) => Self::Incomplete { files },
            view::Problem::Time => Self::Time,
            view::Problem::Filter(FilterError::Unexpected(text)) => Self::FilterUnexpected { text },
            view::Problem::Filter(FilterError::End) => Self::FilterEnd,
            view::Problem::Filter(FilterError::Pattern(text)) => Self::FilterPattern { text },
        }
    }
}

fn sent(s: view::Statement, facts: &Facts, lang: Lang) -> Statement {
    let other = |r: view::OtherRow| StatementOther {
        account: r.account,
        name: r.name,
        known: r.known,
        currency: r.currency,
        cells: r.cells.iter().map(|c| c.as_ref().map(figure)).collect(),
    };
    let budget = |b: view::Budgeted| StatementBudget {
        name: b.name,
        account: b.account,
        known: b.known,
        spent: figure(&b.spent),
        budget: figure(&b.budget),
        left: figure(&b.left),
        uncounted: figures(&b.uncounted),
        share: b.share,
        over: b.over,
    };
    Statement {
        wide: s.is_wide(),
        main: s.main,
        since: s.since,
        figures: s.stats.iter().map(headline).collect(),
        charts: (s.points.into_iter())
            .map(|p| chart(p, facts, lang))
            .collect(),
        sections: s.sections.into_iter().map(section).collect(),
        leading: s.leading,
        others: s.others.map(|o| StatementOthers {
            roots: (o.roots.into_iter())
                .map(|(account, kind)| StatementRoot {
                    account,
                    kind: kind.map(root),
                })
                .collect(),
            total: o.total,
            rows: o.rows.into_iter().map(other).collect(),
        }),
        budgets: s.budgets.into_iter().map(budget).collect(),
    }
}

pub(crate) fn section(x: view::Section) -> StatementSection {
    let row = |r: view::Row| StatementRow {
        account: r.account,
        name: r.name,
        known: r.known,
        depth: count(r.depth),
        own: r.own,
        parent: r.parent,
        cells: cells(r.cells),
        share: r.share,
        color: count(r.color),
        mark: r.mark.map(mark),
        lines: r.lines,
    };
    StatementSection {
        account: x.account,
        kind: x.root.map(root),
        known: x.known,
        total: cells(x.total),
        rows: x.rows.into_iter().map(row).collect(),
        gains: x.gains,
    }
}

pub(crate) fn chart(p: view::Points, facts: &Facts, lang: Lang) -> StatementChart {
    let name = |a: &str| match a {
        "" => String::new(),
        a => facts.label(a, lang).to_owned(),
    };
    let interval = p.interval;
    let column = |c: view::Column| StatementColumn {
        kind: column_kind(c.kind),
        name: name(&c.account),
        account: c.account,
        color: count(c.color),
    };
    let point = |x: view::Point| StatementPoint {
        time: time_of(x.range, interval),
        last: x.range.end_inclusive().to_string(),
        cells: figures(&x.cells),
    };
    StatementChart {
        interval: interval_name(interval).to_owned(),
        booked: p.booked,
        columns: p.columns.into_iter().map(column).collect(),
        points: p.rows.into_iter().map(point).collect(),
        sums: figures(&p.sums),
        flow: figures(&p.flow),
        currency: p.currency,
    }
}

pub(crate) fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

pub(crate) fn figure(a: &figures::Amount) -> PageAmount {
    PageAmount {
        exact: a.exact.to_string(),
        text: a.text(),
        signed: a.signed(),
        currency: a.currency.clone(),
    }
}

pub(crate) fn figures(all: &[figures::Amount]) -> Vec<PageAmount> {
    all.iter().map(figure).collect()
}

fn cells(all: Vec<Option<figures::Cell>>) -> Vec<Option<StatementCell>> {
    let cell = |c: figures::Cell| StatementCell {
        amount: figure(&c.amount),
        gain: c.gain.map(|g| PageGain {
            amount: figure(&g.amount),
            good: g.good,
        }),
    };
    all.into_iter().map(|c| c.map(cell)).collect()
}

fn headline(s: &figures::Stat) -> StatementFigure {
    StatementFigure {
        kind: kind_of(s.kind),
        amounts: figures(&s.amounts),
        besides: figures(&s.besides),
        change: figures(&s.change),
    }
}

pub(crate) fn kind_of(k: figures::StatKind) -> StatementFigureKind {
    use figures::StatKind as K;
    match k {
        K::Net => StatementFigureKind::Net,
        K::Income => StatementFigureKind::Income,
        K::Expenses => StatementFigureKind::Expenses,
        K::Worth => StatementFigureKind::Worth,
        K::Assets => StatementFigureKind::Assets,
        K::Liabilities => StatementFigureKind::Liabilities,
        K::Gain => StatementFigureKind::Gain,
        K::Total => StatementFigureKind::Total,
    }
}

fn mark(m: view::Mark) -> AccountMark {
    match m {
        view::Mark::Late => AccountMark::Late,
        view::Mark::Passed => AccountMark::Passed,
        view::Mark::Failed => AccountMark::Failed,
        view::Mark::Unchecked => AccountMark::Unchecked,
    }
}

fn column_kind(k: view::ColumnKind) -> StatementColumnKind {
    use view::ColumnKind as K;
    match k {
        K::Income => StatementColumnKind::Income,
        K::Expenses => StatementColumnKind::Expenses,
        K::Net => StatementColumnKind::Net,
        K::Category => StatementColumnKind::Category,
        K::OtherExpenses => StatementColumnKind::OtherExpenses,
        K::Source => StatementColumnKind::Source,
        K::OtherIncome => StatementColumnKind::OtherIncome,
        K::Budget => StatementColumnKind::Budget,
        K::Worth => StatementColumnKind::Worth,
    }
}

pub(crate) fn root(r: figures::Root) -> RootKind {
    match r {
        figures::Root::Assets => RootKind::Assets,
        figures::Root::Liabilities => RootKind::Liabilities,
        figures::Root::Equity => RootKind::Equity,
        figures::Root::Income => RootKind::Income,
        figures::Root::Expenses => RootKind::Expenses,
    }
}
