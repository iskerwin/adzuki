//! What is planned (docs/planning.md): where the balances are heading, the goals, what is due, what goes on, the
//! subscriptions and the budgets.

use std::collections::BTreeMap;
use std::sync::Arc;

use adzuki_core::data::{Directive, Kind, MetaValue};
use adzuki_core::{Date, Decimal};
use adzuki_diag::Lang;
use adzuki_plan::rules::Wrong;
use adzuki_plan::subs::{self, Status, Sub};
use adzuki_plan::{
    Every, GoalState, Occurrence, Plans, Rule, State, Step, Suggestion, occurrences,
};
use adzuki_report::budgets::Budgets;
use adzuki_report::tree::is_under;
use adzuki_settings::Settings;

use crate::figures::{Amount, Figures};

const YEAR: Every = Every {
    n: 1,
    step: Step::Year,
};

/// How often, as one says it.
pub fn every(e: Every, lang: Lang) -> String {
    if lang == Lang::Zh {
        let unit = match e.step {
            Step::Day => "天",
            Step::Week => "周",
            Step::Month => "个月",
            Step::Quarter => "个季度",
            Step::Year => "年",
        };
        return match (e.n, e.step) {
            (1, Step::Month) => "每月".to_owned(),
            (1, Step::Quarter) => "每季度".to_owned(),
            (1, _) => format!("每{unit}"),
            (n, _) => format!("每 {n} {unit}"),
        };
    }
    let unit = match e.step {
        Step::Day => "days",
        Step::Week => "weeks",
        Step::Month => "months",
        Step::Quarter => "quarters",
        Step::Year => "years",
    };
    match e.n {
        1 => {
            let word = e.step.word();
            word[..1].to_uppercase() + &word[1..]
        }
        n => format!("Every {n} {unit}"),
    }
}

/// What is wrong with a plan's line, as one says it.
pub fn wrong(kind: &Wrong, lang: Lang) -> String {
    if lang == Lang::En {
        return kind.to_string();
    }
    match kind {
        Wrong::RecurringForm => {
            "应为 custom \"recurring\" 名称 周期 账户 [金额] 账户 [金额] …".to_owned()
        }
        Wrong::SkipForm => "应为 custom \"recurring-skip\" 名称".to_owned(),
        Wrong::GoalForm => "应为 custom \"goal\" 名称 账户 金额 日期".to_owned(),
        Wrong::Interval(x) => {
            format!("周期“{x}”应为 daily、weekly、monthly、quarterly 或 yearly")
        }
        Wrong::TwoWithoutAmount => "最多只有一个账户可以不写金额".to_owned(),
        Wrong::Unbalanced(by) => format!("金额合计不为零，差 {by}"),
        Wrong::Meta("every") => "every 应为 1 到 1000 的整数".to_owned(),
        Wrong::Meta("until") => "until 应为日期".to_owned(),
        Wrong::Meta("varies") => "varies 应为 TRUE 或 FALSE".to_owned(),
        Wrong::Meta(k) => format!("{k} 应为文字"),
        Wrong::NothingToSkip(n) => format!("定期交易“{n}”在这一天没有可跳过的一期"),
        Wrong::SameDay(n) => format!("另一条定期交易“{n}”也从这一天开始"),
        Wrong::SubscriptionForm => "应为 custom \"subscription\" 名称 周期 金额".to_owned(),
        Wrong::SubscriptionAccounts => {
            "订阅要写明 account（记到哪个支出账户）和 funding（从哪个账户付）".to_owned()
        }
    }
}

/// What is moved: the first leg's amount, and the accounts it goes from and to, each once.
pub struct Moved {
    pub amount: Amount,
    /// Whether it is another each time.
    pub about: bool,
    pub accounts: Vec<String>,
}

fn moved<'l>(
    of: &Figures,
    legs: impl Iterator<Item = (&'l str, Decimal, &'l str)>,
    about: bool,
) -> Option<Moved> {
    let mut all: Option<Moved> = None;
    for (account, n, c) in legs {
        let to = all.get_or_insert_with(|| Moved {
            amount: of.amount(n, c),
            about,
            accounts: Vec::new(),
        });
        if !to.accounts.iter().any(|a| a == account) {
            to.accounts.push(account.to_owned());
        }
    }
    all
}

fn of_rule(of: &Figures, r: &Rule) -> Option<Moved> {
    let legs = r.legs.iter();
    let legs = legs.map(|l| (l.account.as_str(), l.number, l.currency.as_str()));
    moved(of, legs, r.varies)
}

/// The balances to come in one currency.
pub struct Ahead {
    pub currency: String,
    /// Whether budgets take something off.
    pub budgeted: bool,
    /// On each day the total as planned, and after what the budgets allow.
    pub points: Vec<(Date, Amount, Amount)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GoalWord {
    Reached,
    Missed,
    Short,
    OnTrack,
}

pub struct Goal {
    pub name: String,
    pub account: String,
    pub now: Amount,
    pub target: Amount,
    pub by: Date,
    pub percent: u8,
    pub word: GoalWord,
    /// Whether it is behind, or missed.
    pub short: bool,
    /// What to put aside a month, if that is known.
    pub monthly: Option<Amount>,
}

fn goal(of: &Figures, g: &GoalState) -> Goal {
    let c = &g.goal.currency;
    let missed = g.goal.by <= of.today;
    let short = !g.reached() && (missed || !g.on_track());
    Goal {
        name: g.goal.name.clone(),
        account: g.goal.account.clone(),
        now: of.amount(g.now, c),
        target: of.amount(g.goal.number, c),
        by: g.goal.by,
        percent: g.percent(),
        word: match () {
            () if g.reached() => GoalWord::Reached,
            () if missed => GoalWord::Missed,
            () if short => GoalWord::Short,
            () => GoalWord::OnTrack,
        },
        short,
        monthly: g.monthly.map(|n| of.amount(n, c)),
    }
}

/// An occurrence to write into the ledger.
pub struct Due<'a> {
    pub occurrence: Occurrence<'a>,
    pub moved: Option<Moved>,
}

/// Something that recurs and nobody planned.
pub struct Found {
    pub suggestion: Suggestion,
    pub moved: Option<Moved>,
    /// It as a subscription to add, where it is one.
    pub sub: Option<FoundSub>,
}

pub struct FoundSub {
    pub name: String,
    pub number: Decimal,
    pub currency: String,
    /// What it is spent on, and where from.
    pub account: String,
    pub funding: String,
    pub first: Date,
}

impl FoundSub {
    /// What it is known by in `subs_ignored`.
    pub fn id(&self) -> String {
        ignored_id(&self.name, &self.account)
    }
}

/// What a suggestion is known by in `subs_ignored`, as Ledger X has it.
pub fn ignored_id(payee: &str, account: &str) -> String {
    format!("{payee}|{account}")
}

/// A recurring transaction found, as a subscription to add: only what is spent, from one account.
fn found_sub(entries: &[Arc<Directive>], expenses: &str, s: &Suggestion) -> Option<FoundSub> {
    let spent = |a: &str| a != expenses && is_under(a, expenses);
    let [a, b] = s.legs.as_slice() else {
        return None;
    };
    let (to, from) = if spent(&a.0) { (a, b) } else { (b, a) };
    if !spent(&to.0) || spent(&from.0) || to.1.is_sign_negative() || to.2 != from.2 {
        return None;
    }
    // as the last one is told: the plan's name may have been made to differ from another's
    let Kind::Transaction { narration, .. } = &entries[*s.at.last()?].kind else {
        return None;
    };
    Some(FoundSub {
        name: s.payee.clone().unwrap_or_else(|| narration.to_string()),
        number: to.1,
        currency: to.2.clone(),
        account: to.0.clone(),
        funding: from.0.clone(),
        first: entries[*s.at.first()?].date,
    })
}

/// A recurring transaction that goes on, other than a subscription.
pub struct Recurring<'a> {
    pub rule: &'a Rule,
    pub next: Option<Date>,
    pub moved: Option<Moved>,
    pub a_year: Vec<Amount>,
}

pub struct Charge {
    /// Which entry it is.
    pub at: usize,
    pub date: Date,
    pub amount: Amount,
    /// Paid on top of the one before.
    pub topup: bool,
    /// What it can be turned into: paid on top of the one before, or a period of its own.
    pub to: Option<bool>,
}

pub struct Subscription<'a> {
    pub rule: &'a Rule,
    pub sub: &'a Sub,
    pub amount: Amount,
    pub a_year: Amount,
    /// The next day it isn't in the ledger yet; none when it doesn't go on.
    pub next: Option<Date>,
    /// The last ones, the latest first.
    pub charges: Vec<Charge>,
    /// How many there are, and what they come to.
    pub times: usize,
    pub paid: Vec<Amount>,
}

impl Subscription<'_> {
    pub fn on(&self) -> bool {
        self.sub.status == Status::Active
    }
}

/// How many of the last charges are shown.
const CHARGES: usize = 6;

/// The next charge that can still be skipped.
pub fn next_of(found: &[Occurrence], r: &Rule, today: Date) -> Option<Date> {
    let mine =
        |o: &&Occurrence| std::ptr::eq(o.rule, r) && matches!(o.state, State::Coming | State::Due);
    let all = found.iter().filter(mine).filter(|o| o.date >= today);
    all.map(|o| o.date).min()
}

/// The subscriptions, those that go on first, by their next day.
pub fn subscriptions<'a>(
    of: &Figures,
    plans: &'a Plans,
    found: &[Occurrence],
) -> Vec<Subscription<'a>> {
    let entries = &of.ledger.directives;
    let [assets, liabilities, .., expenses] = of.ledger.options.root_names();
    let mut out = Vec::new();
    for r in &plans.rules {
        let Some(s) = &r.sub else { continue };
        let mut paid: Vec<(&str, Decimal)> = Vec::new();
        let (mut charges, mut before) = (Vec::new(), None::<Date>);
        let period = (r.every.nth(r.first, 1)).map_or(0, |d| d.ordinal() - r.first.ordinal());
        for &i in &s.charges {
            let date = entries[i].date;
            let Some((n, c)) = subs::paid(&entries[i], s, expenses) else {
                continue;
            };
            match paid.iter_mut().find(|(x, _)| *x == c) {
                Some((_, sum)) => *sum = *sum + n,
                None => paid.push((c, n)),
            }
            let (topup, back) = (s.topups.contains(&i), s.refunds.contains(&i));
            // paid before the last period was well over: it may be on top of it
            let soon =
                !back && before.is_some_and(|b| (date.ordinal() - b.ordinal()) * 5 < period * 4);
            charges.push(Charge {
                at: i,
                date,
                amount: of.amount(n, c),
                topup,
                to: if topup {
                    Some(false)
                } else {
                    soon.then_some(true)
                },
            });
            if !topup && !back {
                before = Some(date);
            }
        }
        let times = charges.len();
        charges.drain(..times.saturating_sub(CHARGES));
        charges.reverse();
        let year = r.a_year(&[assets, liabilities]);
        let year = year.first().map_or(Decimal::ZERO, |(_, n)| *n);
        let on = s.status == Status::Active;
        out.push(Subscription {
            rule: r,
            sub: s,
            amount: of.amount(s.number, &s.currency),
            a_year: of.amount(year.abs(), &s.currency),
            next: next_of(found, r, of.today).filter(|_| on),
            charges,
            times,
            paid: paid.iter().map(|(c, n)| of.amount(*n, c)).collect(),
        });
    }
    out.sort_by(|a, b| {
        let key = |r: &Subscription| (!r.on(), r.next.is_none(), r.next);
        (key(a), &a.rule.name).cmp(&(key(b), &b.rule.name))
    });
    out
}

/// A budget as the ledger has it: Fava's reading, which `adzuki_report::budgets` has too.
pub struct Line<'a> {
    /// Which entry it is.
    pub at: usize,
    pub account: &'a str,
    pub every: &'static str,
    pub number: Decimal,
    pub currency: &'a str,
    pub date: Date,
}

/// How long a budget is for.
pub const SPANS: [&str; 5] = ["daily", "weekly", "monthly", "quarterly", "yearly"];

fn read_line(at: usize, d: &Directive) -> Option<Line<'_>> {
    let Kind::Custom {
        kind,
        values: Some(v),
    } = &d.kind
    else {
        return None;
    };
    let [
        (MetaValue::Str(account) | MetaValue::Account(account), _),
        (MetaValue::Str(every), _),
        (MetaValue::Amount(a), _),
    ] = v.as_slice()
    else {
        return None;
    };
    let every = SPANS.iter().find(|s| **s == every.to_lowercase())?;
    (kind == "budget").then_some(Line {
        at,
        account,
        every,
        number: *a.number.as_option()?,
        currency: a.currency.as_option()?,
        date: d.date,
    })
}

pub fn lines(entries: &[Arc<Directive>]) -> Vec<Line<'_>> {
    let all = entries.iter().enumerate();
    all.filter_map(|(i, d)| read_line(i, d)).collect()
}

/// An account's budget in a currency.
pub struct Budget<'a> {
    pub account: &'a str,
    pub currency: &'a str,
    /// The line in force, or the first to come.
    pub every: &'static str,
    pub amount: Amount,
    /// From when a change counts: this month, unless the line in force is later.
    pub from: Date,
    /// All its lines, the first day first.
    pub lines: Vec<Line<'a>>,
}

/// The budgets in force or to come, an account's in each currency.
pub fn budgets<'a>(of: &Figures<'a>) -> Vec<Budget<'a>> {
    let today = of.today;
    let mut each: Vec<Vec<Line>> = Vec::new();
    for l in lines(&of.ledger.directives) {
        let same = |b: &&mut Vec<Line>| b[0].account == l.account && b[0].currency == l.currency;
        match each.iter_mut().find(same) {
            Some(b) => b.push(l),
            None => each.push(vec![l]),
        }
    }
    let one = |lines: Vec<Line<'a>>| {
        let now = lines.iter().rposition(|x| x.date <= today);
        let later = (lines.iter()).any(|x| x.date > today && !x.number.is_zero());
        let shown = &lines[now.unwrap_or(0)];
        if shown.number.is_zero() && !later {
            return None;
        }
        Some(Budget {
            account: shown.account,
            currency: shown.currency,
            every: shown.every,
            amount: of.amount(shown.number, shown.currency),
            from: shown.date.max(Date { day: 1, ..today }),
            lines,
        })
    };
    let mut out: Vec<Budget> = each.into_iter().filter_map(one).collect();
    out.sort_by(|a, b| a.account.cmp(b.account));
    out
}

/// What comes at a price on some days: a subscription's charges, or another recurring transaction's.
pub struct Coming {
    pub sub: bool,
    pub name: String,
    pub amount: Option<Amount>,
    pub about: bool,
    pub dates: Vec<Date>,
}

pub struct Plan<'a> {
    /// Nothing is planned but subscriptions and budgets.
    pub plain: bool,
    pub ahead: Vec<Ahead>,
    /// No plan brings money in, so the balances ahead only fall.
    pub no_income: bool,
    pub goals: Vec<Goal>,
    pub due: Vec<Due<'a>>,
    pub found: Vec<Found>,
    /// How many recurring ones were found and are ignored.
    pub ignored: usize,
    /// Those with no next one last.
    pub rules: Vec<Recurring<'a>>,
    pub subs: Vec<Subscription<'a>>,
    /// What the subscriptions that go on cost in a year, by currency.
    pub annual: Vec<Amount>,
    /// In the two years to come.
    pub schedule: Vec<Coming>,
    pub budgets: Vec<Budget<'a>>,
}

/// The currencies worth a chart: the ones the plans and budgets are in, else the operating ones.
fn currencies(of: &Figures, plans: &Plans) -> Vec<String> {
    let main = &of.facts.operating_currencies;
    let mut all: Vec<String> = Vec::new();
    let planned = plans.rules.iter().flat_map(|r| &r.legs);
    for c in (planned.map(|l| &l.currency)).chain(plans.goals.iter().map(|g| &g.currency)) {
        if !all.contains(c) {
            all.push(c.clone());
        }
    }
    if all.is_empty() {
        all.clone_from(main);
    }
    // the main ones first
    all.sort_by_key(|c| main.iter().position(|m| m == c).unwrap_or(usize::MAX));
    all.truncate(4);
    all
}

fn ahead(of: &Figures, plans: &Plans, found: &[Occurrence], until: Date) -> Vec<Ahead> {
    let entries = of.ledger.directives.iter().map(|d| &**d);
    let budgets = Budgets::new(entries, of.facts.fava.fiscal_year_end);
    let within: Vec<Occurrence> = found.iter().filter(|o| o.date <= until).cloned().collect();
    let f = adzuki_plan::forecast(of.ledger, &budgets, &within, of.today, until);
    let sum = |sums: &[(String, Decimal)], c: &str| {
        (sums.iter().find(|(x, _)| x == c)).map_or(Decimal::ZERO, |(_, n)| *n)
    };
    let one = |currency: String| {
        let point = |p: &adzuki_plan::Point| {
            let total = sum(&p.total, &currency);
            let left = total - sum(&p.budgeted, &currency);
            (
                p.date,
                of.amount(total, &currency),
                of.amount(left, &currency),
            )
        };
        Ahead {
            budgeted: (f.points.iter()).any(|p| !sum(&p.budgeted, &currency).is_zero()),
            points: f.points.iter().map(point).collect(),
            currency,
        }
    };
    currencies(of, plans).into_iter().map(one).collect()
}

fn schedule(of: &Figures, found: &[Occurrence], until: Date) -> Vec<Coming> {
    let mut all: BTreeMap<(bool, &str, String), Coming> = BTreeMap::new();
    for o in found {
        if !o.open() || o.date < of.today || o.date > until {
            continue;
        }
        // A later rule of the same name may have a different price.
        let amount = match &o.rule.sub {
            Some(s) => Some(of.amount(s.number, &s.currency)),
            None => of_rule(of, o.rule).map(|m| m.amount),
        };
        let (sub, about) = (o.rule.sub.is_some(), o.rule.varies && amount.is_some());
        let mark = if about { "≈ " } else { "" };
        let said = (amount.as_ref()).map(|a| format!("{mark}{} {}", a.text(), a.currency));
        let to = all.entry((sub, &o.rule.name, said.unwrap_or_default()));
        let to = to.or_insert_with(|| Coming {
            sub,
            name: o.rule.name.clone(),
            amount,
            about,
            dates: Vec::new(),
        });
        to.dates.push(o.date);
    }
    all.into_values().collect()
}

/// The plan of a ledger that was read whole: one with something missing has no balances to go by.
pub fn plan<'a>(of: &Figures<'a>, plans: &'a Plans, settings: &Settings) -> Plan<'a> {
    let today = of.today;
    let entries: &[Arc<Directive>] = &of.ledger.directives;
    let [assets, liabilities, _, income, expenses] = of.ledger.options.root_names();
    let until = YEAR.nth(today, 1).unwrap_or(today);
    let horizon = YEAR.nth(today, 2).unwrap_or(until);
    let far = (plans.goals.iter().map(|g| g.by)).fold(until, Date::max);
    let found = occurrences(plans, entries, today, horizon.max(far));
    let plain = plans.rules.is_empty() && plans.goals.is_empty();

    let subs = subscriptions(of, plans, &found);
    // Keep currencies separate and reuse the rule engine's annualization and
    // matching (including skips, changes of interval and already paid charges).
    let mut annual: BTreeMap<&str, Decimal> = BTreeMap::new();
    for s in subs.iter().filter(|s| s.on()) {
        let n = s.a_year.exact;
        let sum = annual.entry(&s.a_year.currency);
        sum.and_modify(|sum| *sum = *sum + n).or_insert(n);
    }
    let annual = annual.into_iter().map(|(c, n)| of.amount(n, c)).collect();

    let ignored = settings.get("subs_ignored").as_array();
    let ignored: Vec<&str> = (ignored.into_iter().flatten())
        .filter_map(|x| x.as_str())
        .collect();
    let mut left_out = 0;
    let suggested = adzuki_plan::suggest(plans, entries, &found, today).into_iter();
    let suggested = suggested.filter_map(|s| {
        let sub = found_sub(entries, expenses, &s);
        if (sub.as_ref()).is_some_and(|f| ignored.contains(&f.id().as_str())) {
            left_out += 1;
            return None;
        }
        let legs = s.legs.iter().map(|(a, n, c)| (a.as_str(), *n, c.as_str()));
        Some(Found {
            moved: moved(of, legs, s.varies),
            sub,
            suggestion: s,
        })
    });
    let suggested = suggested.collect();

    let mut rules = Vec::new();
    let mut before = "";
    for r in (plans.rules.iter()).filter(|r| r.sub.is_none() && r.goes_on(today)) {
        // one that takes over later is not in force yet
        if std::mem::replace(&mut before, &r.name) == r.name {
            continue;
        }
        let next = (found.iter()).find(|o| std::ptr::eq(o.rule, r) && o.open() && o.date > today);
        rules.push(Recurring {
            rule: r,
            next: next.map(|o| o.date),
            moved: of_rule(of, r),
            a_year: (r.a_year(&[assets, liabilities]).iter())
                .map(|(c, n)| of.amount(*n, c))
                .collect(),
        });
    }
    rules.sort_by(|a, b| {
        (a.next.is_none(), a.next, &a.rule.name).cmp(&(b.next.is_none(), b.next, &b.rule.name))
    });
    let earns = |r: &Rule| r.legs.iter().any(|l| is_under(&l.account, income));
    Plan {
        plain,
        no_income: !plain && !plans.rules.iter().any(earns),
        ahead: if plain {
            Vec::new()
        } else {
            ahead(of, plans, &found, until)
        },
        goals: (adzuki_plan::goals(plans, of.ledger, &found, today).iter())
            .map(|g| goal(of, g))
            .collect(),
        schedule: schedule(of, &found, horizon),
        subs,
        annual,
        found: suggested,
        ignored: left_out,
        rules,
        budgets: budgets(of),
        due: (found.into_iter())
            .filter(|o| o.state == State::Due)
            .map(|o| Due {
                moved: of_rule(of, o.rule),
                occurrence: o,
            })
            .collect(),
    }
}
