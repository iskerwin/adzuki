//! The overview for an app, and what waits today: the same numbers as Rava's, without its words.

use std::collections::HashSet;

use adzuki_dues::accounts::Standing;
use adzuki_engine::EntryId;
use adzuki_report::inventory::Conversion;
use adzuki_settings::Settings;
use adzuki_view::Whole;
use adzuki_view::overview::{self as view, Source};
use adzuki_view::statement::{filtered, filters};

use crate::snapshot::{
    LedgerSnapshot, PageAmount, PageLanguage, StatementChart, StatementFigureKind,
    StatementProblem, chart, count, date, figure, figures, kind_of,
};

/// What the overview is of. An empty text is its default.
#[derive(Clone, Debug, Default, PartialEq, Eq, uniffi::Record)]
pub struct OverviewQuery {
    /// A month or a year, `2026-12`; today's month by default.
    pub time: String,
    pub account: String,
    pub filter: String,
    pub conversion: String,
    /// The text of `ledger-x.json` as it is now, if the ledger has one.
    pub settings: Option<String>,
}

/// Where an entry is written.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PageEntry {
    pub file: String,
    pub line: u32,
    pub date: String,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct OverviewFigure {
    pub kind: StatementFigureKind,
    /// As one amount where there are prices; a currency without one stays beside it.
    pub amounts: Vec<PageAmount>,
    /// Those in other currencies that the first is made of.
    pub parts: Vec<PageAmount>,
    /// What it holds in currencies not counted in.
    pub besides: Vec<PageAmount>,
    pub change: Vec<PageAmount>,
}

/// A category or a payee among the others.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct OverviewRanked {
    pub name: String,
    /// Empty for a payee.
    pub account: String,
    /// The filter that finds a payee's entries, if one can.
    pub filter: Option<String>,
    pub amount: PageAmount,
    pub parts: Vec<PageAmount>,
    /// In percent of the whole, and as it is read.
    pub share: f64,
    pub share_text: String,
    pub change: Option<PageAmount>,
    /// How many entries a payee has.
    pub count: u32,
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct OverviewRanking {
    pub currency: String,
    /// Those shown at once, then the others.
    pub top: Vec<OverviewRanked>,
    pub rest: Vec<OverviewRanked>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum OverviewFactKind {
    MonthSpent,
    Dearest,
    Cheapest,
    /// At the period's start and at its end.
    WorthOver,
    Pay,
    Subscriptions,
    /// What was advanced, then what came back.
    Advanced,
    Investment,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct OverviewFact {
    pub kind: OverviewFactKind,
    pub amounts: Vec<PageAmount>,
    /// The month it is about, if it is about one.
    pub month: String,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct OverviewLarge {
    pub entry: PageEntry,
    pub name: String,
    pub amount: PageAmount,
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct Overview {
    /// The period as a query's `time` takes it, and whether it is a whole month or year.
    pub time: String,
    pub month: bool,
    pub year: bool,
    /// Whether today is in it.
    pub going: bool,
    pub main: Vec<String>,
    /// The period the changes are since, and whether only its days up to today's are compared.
    pub since: Option<String>,
    pub same_days: bool,
    pub figures: Vec<OverviewFigure>,
    /// How much of the income is left, `35%`.
    pub kept: Option<String>,
    pub charts: Vec<StatementChart>,
    pub categories: Vec<OverviewRanking>,
    pub payees: Vec<OverviewRanking>,
    pub facts: Vec<OverviewFact>,
    pub largest: Vec<OverviewLarge>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum BillStanding {
    Settled,
    LeastPaid,
    Due,
    Late,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum WaitingTodo {
    /// A card's bill that isn't settled.
    Bill {
        account: String,
        title: String,
        standing: BillStanding,
        due: String,
        left: PageAmount,
    },
    /// Planned entries to write.
    Planned { count: u32 },
    /// Accounts to reconcile.
    Reconcile { count: u32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum NoticeKind {
    Large,
    MaybeTwice,
    AboveUsual,
    NewPrice,
    AfterStop,
}

/// Something worth a look.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct WaitingNotice {
    /// What `alerts_confirmed` in the settings knows it by.
    pub id: String,
    pub kind: NoticeKind,
    pub name: String,
    /// The category above its usual, and the month it is.
    pub account: String,
    pub month: String,
    pub entries: Vec<PageEntry>,
    /// How many entries are alike.
    pub times: u32,
    pub usual: Option<PageAmount>,
    pub amount: PageAmount,
    /// Whether it was looked at.
    pub fine: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Waiting {
    pub todo: Vec<WaitingTodo>,
    pub notices: Vec<WaitingNotice>,
}

/// The entries that are written in a file, by their place in the ledger; a plugin's have none.
fn ids(s: &LedgerSnapshot) -> Vec<Option<EntryId>> {
    let files: HashSet<&str> = s.ledger.files.iter().map(|f| &*f.path).collect();
    let id = |(i, file): (u64, &str)| files.contains(file).then_some(EntryId(i));
    let all = s.ledger.directives.iter().map(|d| &*d.meta.file);
    (0..).zip(all).map(id).collect()
}

#[uniffi::export]
impl LedgerSnapshot {
    /// The overview as Rava shows it; `None` when there is nothing to say it in. `today` is the app's day.
    pub fn overview(
        &self,
        query: OverviewQuery,
        language: PageLanguage,
        today: String,
    ) -> Result<Option<Overview>, StatementProblem> {
        let day = date(&today).ok_or(StatementProblem::Today { text: today })?;
        if !self.ledger.unread.is_empty() {
            let files = self.ledger.unread.clone();
            return Err(StatementProblem::Incomplete { files });
        }
        let (facts, lang, ids) = (self.facts(), language.lang(), ids(self));
        let settings = Settings::from_text(query.settings);
        let source = Source {
            whole: Whole {
                ledger: &self.ledger,
                facts,
                settings: &settings,
            },
            ids: &ids,
            lang,
            today: day,
        };
        let time = if query.time.is_empty() {
            day.to_string()[..7].to_owned()
        } else {
            query.time
        };
        let conversion = Conversion::parse(match &*query.conversion {
            "" => "at_cost",
            c => c,
        });
        let filters = filters(&query.account, &query.filter)?;
        let at = |time: &str| filtered(&self.ledger, facts, time, &filters, day);
        let f = at(&time)?;
        let of = view::overview(&source, &f, &conversion, &time, &|t| at(t).ok());
        Ok(of.map(|o| Overview {
            time,
            month: o.month,
            year: o.year,
            going: o.going,
            main: o.main,
            same_days: o.since.as_ref().is_some_and(|s| s.same_days),
            since: o.since.map(|s| s.name),
            figures: o.stats.iter().map(headline).collect(),
            kept: o.kept.map(|n| format!("{n:.0}%")),
            charts: (o.points.into_iter())
                .map(|p| chart(p, facts, lang))
                .collect(),
            categories: o.categories.into_iter().map(ranking).collect(),
            payees: o.payees.into_iter().map(ranking).collect(),
            facts: o.facts.into_iter().map(fact).collect(),
            largest: (o.largest.into_iter())
                .map(|x| OverviewLarge {
                    entry: self.entry(x.entry),
                    name: x.name,
                    amount: figure(&x.amount),
                })
                .collect(),
        }))
    }

    /// What there is to do and to look at today, whatever the period. `settings` is the text of `ledger-x.json`.
    pub fn waiting(
        &self,
        settings: Option<String>,
        language: PageLanguage,
        today: String,
    ) -> Result<Waiting, StatementProblem> {
        let day = date(&today).ok_or(StatementProblem::Today { text: today })?;
        let settings = Settings::from_text(settings);
        let ids = ids(self);
        let source = Source {
            whole: Whole {
                ledger: &self.ledger,
                facts: self.facts(),
                settings: &settings,
            },
            ids: &ids,
            lang: language.lang(),
            today: day,
        };
        let all = source.waiting();
        let notice = |n: view::Notice| WaitingNotice {
            id: n.id,
            kind: match n.kind {
                view::NoticeKind::Large => NoticeKind::Large,
                view::NoticeKind::MaybeTwice => NoticeKind::MaybeTwice,
                view::NoticeKind::AboveUsual => NoticeKind::AboveUsual,
                view::NoticeKind::NewPrice => NoticeKind::NewPrice,
                view::NoticeKind::AfterStop => NoticeKind::AfterStop,
            },
            name: n.name,
            account: n.account,
            month: n.month,
            entries: n.entries.into_iter().map(|i| self.entry(i)).collect(),
            times: count(n.times),
            usual: n.usual.as_ref().map(figure),
            amount: figure(&n.amount),
            fine: n.fine,
        };
        Ok(Waiting {
            todo: all.todo.into_iter().map(todo).collect(),
            notices: all.notices.into_iter().map(notice).collect(),
        })
    }
}

impl LedgerSnapshot {
    pub(crate) fn entry(&self, i: usize) -> PageEntry {
        let d = &self.ledger.directives[i];
        PageEntry {
            file: d.meta.file.to_string(),
            line: d.meta.line,
            date: d.date.to_string(),
        }
    }
}

fn headline(s: &view::Headline) -> OverviewFigure {
    OverviewFigure {
        kind: kind_of(s.kind),
        amounts: figures(&s.amounts),
        parts: figures(&s.parts),
        besides: figures(&s.besides),
        change: figures(&s.change),
    }
}

fn ranking(r: view::Ranking) -> OverviewRanking {
    let one = |r: view::Ranked| OverviewRanked {
        name: r.name,
        account: r.account,
        filter: r.filter,
        amount: figure(&r.amount),
        parts: figures(&r.parts),
        share_text: format!("{:.0}%", r.share),
        share: r.share,
        change: r.change.as_ref().map(figure),
        count: count(r.count),
    };
    OverviewRanking {
        currency: r.currency,
        top: r.top.into_iter().map(one).collect(),
        rest: r.rest.into_iter().map(one).collect(),
    }
}

fn fact(x: view::Fact) -> OverviewFact {
    use view::FactKind as K;
    OverviewFact {
        kind: match x.kind {
            K::MonthSpent => OverviewFactKind::MonthSpent,
            K::Dearest => OverviewFactKind::Dearest,
            K::Cheapest => OverviewFactKind::Cheapest,
            K::WorthOver => OverviewFactKind::WorthOver,
            K::Pay => OverviewFactKind::Pay,
            K::Subscriptions => OverviewFactKind::Subscriptions,
            K::Advanced => OverviewFactKind::Advanced,
            K::Investment => OverviewFactKind::Investment,
        },
        amounts: figures(&x.amounts),
        month: x.month,
    }
}

fn todo(t: view::Todo) -> WaitingTodo {
    match t {
        view::Todo::Bill {
            account,
            title,
            standing,
            due,
            left,
        } => WaitingTodo::Bill {
            account,
            title,
            standing: self::standing(standing),
            due: due.to_string(),
            left: figure(&left),
        },
        view::Todo::Planned(n) => WaitingTodo::Planned { count: count(n) },
        view::Todo::Reconcile(n) => WaitingTodo::Reconcile { count: count(n) },
    }
}

pub(crate) fn standing(s: Standing) -> BillStanding {
    match s {
        Standing::Settled => BillStanding::Settled,
        Standing::LeastPaid => BillStanding::LeastPaid,
        Standing::Due => BillStanding::Due,
        Standing::Late => BillStanding::Late,
    }
}
