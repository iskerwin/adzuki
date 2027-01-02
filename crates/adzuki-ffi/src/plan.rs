//! What is planned, for an app: the same numbers as Rava's planning page.

use adzuki_core::Date;
use adzuki_edit::Style;
use adzuki_edit::intent::render as written;
use adzuki_plan::subs::{self, Status};
use adzuki_plan::{Every, new_txn, skip};
use adzuki_settings::Settings;
use adzuki_view::figures::Figures;
use adzuki_view::plan as view;

use crate::overview::PageEntry;
use crate::snapshot::{
    LedgerSnapshot, PageAmount, PageLanguage, StatementProblem, count, figure, figures,
};

/// What is moved, and the names of the accounts it goes from and to.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PlanMoved {
    pub amount: PageAmount,
    /// Whether it is another each time.
    pub about: bool,
    pub accounts: Vec<String>,
}

/// How often: `monthly`, as the ledger has it, and as one says it.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PlanEvery {
    pub word: String,
    pub text: String,
}

/// A line of a plan that can't be read.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PlanProblem {
    pub file: String,
    pub line: u32,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PlanPoint {
    pub date: String,
    pub planned: PageAmount,
    /// What is left of it after what the budgets allow.
    pub after: PageAmount,
}

/// The balances to come in a currency.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PlanAhead {
    pub currency: String,
    pub budgeted: bool,
    pub points: Vec<PlanPoint>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum GoalStanding {
    Reached,
    Missed,
    Short,
    OnTrack,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PlanGoal {
    pub name: String,
    pub account: String,
    pub now: PageAmount,
    pub target: PageAmount,
    pub by: String,
    pub percent: u32,
    pub standing: GoalStanding,
    /// What to put aside a month, if that is known.
    pub monthly: Option<PageAmount>,
}

/// An occurrence to write into the ledger: as `text`, or as `skip` when it didn't happen.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PlanDue {
    pub date: String,
    pub name: String,
    pub payee: String,
    pub moved: Option<PlanMoved>,
    pub text: String,
    pub skip: String,
}

/// A recurring transaction found, as a subscription to add.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PlanFoundSub {
    pub name: String,
    /// `30.00`, as it is written.
    pub number: String,
    pub currency: String,
    pub account: String,
    pub funding: String,
    pub first: String,
    /// What `subs_ignored` names it by.
    pub id: String,
}

/// Something that recurs and nobody planned; `text` plans it.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PlanFound {
    pub date: String,
    pub name: String,
    pub payee: String,
    pub every: PlanEvery,
    pub seen: u32,
    pub moved: Option<PlanMoved>,
    pub text: String,
    pub sub: Option<PlanFoundSub>,
    pub entries: Vec<PageEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PlanRule {
    pub name: String,
    pub payee: String,
    pub file: String,
    pub line: u32,
    /// Empty when there is none to come.
    pub next: String,
    pub every: PlanEvery,
    pub moved: Option<PlanMoved>,
    pub a_year: Vec<PageAmount>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum SubscriptionStatus {
    Active,
    Paused,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct SubscriptionCharge {
    pub entry: PageEntry,
    pub amount: PageAmount,
    /// Paid on top of the one before.
    pub topup: bool,
    /// What it can be turned into: on top of the one before, or a period of its own.
    pub to: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PlanSubscription {
    pub name: String,
    pub payee: String,
    pub link: String,
    pub status: SubscriptionStatus,
    pub every: PlanEvery,
    pub amount: PageAmount,
    /// Whether it is another each time.
    pub varies: bool,
    pub a_year: PageAmount,
    pub account: String,
    pub funding: String,
    /// The next day it isn't in the ledger yet; empty when it doesn't go on.
    pub next: String,
    /// The days it was given, if any: of the next charge, and of a trial's end.
    pub next_given: String,
    pub trial: String,
    /// Renewed by hand.
    pub manual: bool,
    /// The last ones, the latest first; then how many there are and what they come to.
    pub charges: Vec<SubscriptionCharge>,
    pub times: u32,
    pub paid: Vec<PageAmount>,
    pub lines: Vec<PageEntry>,
}

/// What comes at a price on some days.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PlanComing {
    pub subscription: bool,
    pub name: String,
    pub amount: Option<PageAmount>,
    pub about: bool,
    pub dates: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PlanBudgetLine {
    pub entry: PageEntry,
    /// `monthly` and the like.
    pub every: String,
    pub amount: PageAmount,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PlanBudget {
    pub account: String,
    pub label: String,
    pub every: String,
    pub amount: PageAmount,
    /// From when a change counts.
    pub from: String,
    /// All its lines, the latest first.
    pub lines: Vec<PlanBudgetLine>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PagePlan {
    pub problems: Vec<PlanProblem>,
    /// Nothing is planned but subscriptions and budgets.
    pub plain: bool,
    pub ahead: Vec<PlanAhead>,
    /// No plan brings money in, so the balances ahead only fall.
    pub no_income: bool,
    pub goals: Vec<PlanGoal>,
    pub due: Vec<PlanDue>,
    pub found: Vec<PlanFound>,
    /// How many found ones are ignored.
    pub ignored: u32,
    pub rules: Vec<PlanRule>,
    pub subscriptions: Vec<PlanSubscription>,
    /// What those that go on cost in a year, by currency.
    pub annual: Vec<PageAmount>,
    pub schedule: Vec<PlanComing>,
    pub budgets: Vec<PlanBudget>,
}

fn day(d: Option<Date>) -> String {
    d.map_or_else(String::new, |d| d.to_string())
}

fn often(of: &Figures, e: Every) -> PlanEvery {
    PlanEvery {
        word: subs::word(e),
        text: view::every(e, of.lang),
    }
}

fn moved(of: &Figures, m: Option<&view::Moved>) -> Option<PlanMoved> {
    m.map(|m| PlanMoved {
        amount: figure(&m.amount),
        about: m.about,
        accounts: (m.accounts.iter())
            .map(|a| of.facts.label(a, of.lang).to_owned())
            .collect(),
    })
}

fn goal(g: view::Goal) -> PlanGoal {
    PlanGoal {
        now: figure(&g.now),
        target: figure(&g.target),
        by: g.by.to_string(),
        percent: g.percent.into(),
        standing: match g.word {
            view::GoalWord::Reached => GoalStanding::Reached,
            view::GoalWord::Missed => GoalStanding::Missed,
            view::GoalWord::Short => GoalStanding::Short,
            view::GoalWord::OnTrack => GoalStanding::OnTrack,
        },
        monthly: g.monthly.as_ref().map(figure),
        name: g.name,
        account: g.account,
    }
}

fn ahead(a: view::Ahead) -> PlanAhead {
    let point = |(date, planned, after): &(Date, _, _)| PlanPoint {
        date: date.to_string(),
        planned: figure(planned),
        after: figure(after),
    };
    PlanAhead {
        currency: a.currency,
        budgeted: a.budgeted,
        points: a.points.iter().map(point).collect(),
    }
}

impl LedgerSnapshot {
    fn found_one(&self, of: &Figures, f: &view::Found) -> PlanFound {
        let s = &f.suggestion;
        PlanFound {
            date: s.first.to_string(),
            name: s.name.clone(),
            payee: s.payee.clone().unwrap_or_default(),
            every: often(of, s.every),
            seen: count(s.seen),
            moved: moved(of, f.moved.as_ref()),
            text: s.directive(),
            sub: f.sub.as_ref().map(|n| PlanFoundSub {
                id: n.id(),
                name: n.name.clone(),
                number: n.number.to_fixed(),
                currency: n.currency.clone(),
                account: n.account.clone(),
                funding: n.funding.clone(),
                first: n.first.to_string(),
            }),
            entries: s.at.iter().map(|i| self.entry(*i)).collect(),
        }
    }

    fn subscription(&self, of: &Figures, x: &view::Subscription) -> PlanSubscription {
        let (r, s) = (x.rule, x.sub);
        let charge = |c: &view::Charge| SubscriptionCharge {
            entry: self.entry(c.at),
            amount: figure(&c.amount),
            topup: c.topup,
            to: c.to,
        };
        PlanSubscription {
            name: r.name.clone(),
            payee: r.payee.clone().unwrap_or_default(),
            link: s.link.clone(),
            status: match s.status {
                Status::Active => SubscriptionStatus::Active,
                Status::Paused => SubscriptionStatus::Paused,
                Status::Cancelled => SubscriptionStatus::Cancelled,
            },
            every: often(of, r.every),
            amount: figure(&x.amount),
            varies: r.varies,
            a_year: figure(&x.a_year),
            account: s.account.clone(),
            funding: s.funding.clone(),
            next: day(x.next),
            next_given: day(s.next),
            trial: day(s.trial),
            manual: s.manual,
            charges: x.charges.iter().map(charge).collect(),
            times: count(x.times),
            paid: figures(&x.paid),
            lines: s.lines.iter().map(|(i, _)| self.entry(*i)).collect(),
        }
    }

    fn budget(&self, of: &Figures, b: &view::Budget) -> PlanBudget {
        let line = |x: &view::Line| PlanBudgetLine {
            entry: self.entry(x.at),
            every: x.every.to_owned(),
            amount: figure(&of.amount(x.number, x.currency)),
        };
        PlanBudget {
            account: b.account.to_owned(),
            label: of.facts.label(b.account, of.lang).to_owned(),
            every: b.every.to_owned(),
            amount: figure(&b.amount),
            from: b.from.to_string(),
            lines: b.lines.iter().rev().map(line).collect(),
        }
    }
}

#[uniffi::export]
impl LedgerSnapshot {
    /// What is planned from `today` on. `settings` is the text of `ledger-x.json`.
    pub fn plan(
        &self,
        settings: Option<String>,
        language: PageLanguage,
        today: String,
    ) -> Result<PagePlan, StatementProblem> {
        let today = self.day(today)?;
        let settings = Settings::from_text(settings);
        let of = self.whole_figures(language, today);
        let plans = self.whole(&settings).plans();
        let all = view::plan(&of, &plans, &settings);
        let due = |d: &view::Due| PlanDue {
            date: d.occurrence.date.to_string(),
            name: d.occurrence.rule.name.clone(),
            payee: d.occurrence.rule.payee.clone().unwrap_or_default(),
            moved: moved(&of, d.moved.as_ref()),
            text: written(&new_txn(&d.occurrence), Style::default()),
            skip: skip(&d.occurrence),
        };
        let rule = |x: &view::Recurring| PlanRule {
            name: x.rule.name.clone(),
            payee: x.rule.payee.clone().unwrap_or_default(),
            file: x.rule.file.clone(),
            line: x.rule.line,
            next: day(x.next),
            every: often(&of, x.rule.every),
            moved: moved(&of, x.moved.as_ref()),
            a_year: figures(&x.a_year),
        };
        let coming = |c: &view::Coming| PlanComing {
            subscription: c.sub,
            name: c.name.clone(),
            amount: c.amount.as_ref().map(figure),
            about: c.about,
            dates: c.dates.iter().map(Date::to_string).collect(),
        };
        let problem = |p: &adzuki_plan::Problem| PlanProblem {
            file: p.file.clone(),
            line: p.line,
            text: view::wrong(&p.kind, of.lang),
        };
        Ok(PagePlan {
            problems: plans.problems.iter().map(problem).collect(),
            plain: all.plain,
            no_income: all.no_income,
            due: all.due.iter().map(due).collect(),
            found: all.found.iter().map(|f| self.found_one(&of, f)).collect(),
            ignored: count(all.ignored),
            rules: all.rules.iter().map(rule).collect(),
            subscriptions: (all.subs.iter())
                .map(|x| self.subscription(&of, x))
                .collect(),
            annual: figures(&all.annual),
            schedule: all.schedule.iter().map(coming).collect(),
            budgets: all.budgets.iter().map(|b| self.budget(&of, b)).collect(),
            ahead: all.ahead.into_iter().map(ahead).collect(),
            goals: all.goals.into_iter().map(goal).collect(),
        })
    }
}
