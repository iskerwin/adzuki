//! The planning page (docs/planning.md): where the balances are heading, the goals, the occurrences to write into the
//! ledger, and the recurring transactions, planned or only found.

use adzuki_report::tree::is_under;
use std::sync::Arc;

use adzuki_core::{Date, Decimal};
use adzuki_diag::Lang;
use adzuki_edit::Style;
use adzuki_edit::intent::render as written;
use adzuki_plan::rules::Wrong;
use adzuki_plan::{Every, Occurrence, Plans, Rule, State, Step, new_txn, occurrences, skip};
use askama::Template;

use crate::Response;
use crate::book::Book;
use crate::edit::short;
use crate::forms::editor_href;
use crate::page::{Amount, Ask, Rows, Shell, html};
use crate::subs::{self, BudgetRow, Form, Row};
use crate::words::Words;

pub fn plans(book: &Book) -> Plans {
    let [.., expenses] = book.ledger.options.root_names();
    Plans::new(book.ledger.directives.iter().map(|d| &**d), expenses)
}

/// How many occurrences are due.
pub fn due(book: &Book, today: Date) -> usize {
    let plans = plans(book);
    if plans.rules.is_empty() || !book.ledger.unread.is_empty() {
        return 0;
    }
    let found = occurrences(&plans, &book.ledger.directives, today, today);
    found.iter().filter(|o| o.state == State::Due).count()
}

/// The balances to come in one currency, for the chart.
struct Ahead {
    currency: String,
    budgeted: bool,
    rows: Vec<(String, Amount, Amount)>,
}

struct GoalRow {
    name: String,
    account: String,
    href: String,
    now: Amount,
    target: Amount,
    by: Date,
    percent: u8,
    word: &'static str,
    short: bool,
    monthly: Option<String>,
}

/// An entry to accept, as the import page has them.
struct Offer {
    date: Date,
    name: String,
    payee: String,
    note: String,
    amount: String,
    accounts: String,
    text: String,
    rows: usize,
    /// What to write in its place when it didn't happen.
    skip: String,
    taken: bool,
    /// It as a subscription to add, the entries that would be its charges, and what it is ignored as.
    sub: Option<(Form, String, String)>,
}

struct RuleRow {
    next: String,
    name: String,
    href: String,
    payee: String,
    every: String,
    amount: String,
    accounts: String,
    a_year: Vec<Amount>,
}

#[derive(Template)]
#[template(path = "plan.html")]
struct Page<'a> {
    w: &'a Words,
    shell: Shell<'a>,
    problems: Vec<(String, String, String)>,
    ahead: Vec<Ahead>,
    /// No plan brings money in, so the balances ahead only fall.
    no_income: bool,
    goals: Vec<GoalRow>,
    /// The occurrences due, then the recurring transactions nobody planned.
    offers: Vec<(&'static str, Vec<Offer>)>,
    rules: Vec<RuleRow>,
    subs: Vec<Row>,
    annual: Vec<Amount>,
    schedule: std::collections::BTreeMap<(bool, String, String), Vec<Date>>,
    new: Form,
    /// How many recurring ones were found and are ignored.
    ignored: usize,
    /// The whole ledger was read.
    complete: bool,
    budgets: Vec<BudgetRow>,
    spans: Vec<(&'static str, &'static str)>,
    /// The first of this month: from when a budget counts.
    month: String,
    files: Vec<(&'a str, String)>,
    plain: bool,
    example_currency: &'a str,
    today: Date,
    next_year: Date,
}

fn wrong(kind: &Wrong, lang: Lang) -> String {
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

/// The number of the first leg, and where it goes from and to.
fn legs(rows: &Rows, legs: &[(&str, Decimal, &str)], about: bool) -> (String, String) {
    let Some((_, n, c)) = legs.first() else {
        return Default::default();
    };
    let about = if about { "≈ " } else { "" };
    let mut names: Vec<&str> = Vec::new();
    for (a, ..) in legs {
        if !names.contains(a) {
            names.push(a);
        }
    }
    (
        format!("{about}{} {c}", rows.amount(*n, c).text),
        (names.iter())
            .map(|a| rows.book.label(a, rows.w))
            .collect::<Vec<_>>()
            .join(" → "),
    )
}

fn of(r: &Rule) -> Vec<(&str, Decimal, &str)> {
    (r.legs.iter())
        .map(|l| (l.account.as_str(), l.number, l.currency.as_str()))
        .collect()
}

fn due_offer(rows: &Rows, w: &Words, o: &Occurrence) -> Offer {
    let text = written(&new_txn(o), Style::default());
    let (amount, accounts) = legs(rows, &of(o.rule), o.rule.varies);
    Offer {
        date: o.date,
        name: o.rule.name.clone(),
        payee: o.rule.payee.clone().unwrap_or_default(),
        note: if o.rule.varies { w.check_amount } else { "" }.to_owned(),
        amount,
        accounts,
        rows: text.lines().count() + 1,
        text,
        skip: skip(o),
        taken: false,
        sub: None,
    }
}

/// The currencies worth a chart: the ones the plans and budgets are in, else the operating ones.
fn currencies(book: &Book, plans: &Plans) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    let planned = plans.rules.iter().flat_map(|r| &r.legs);
    for c in (planned.map(|l| &l.currency)).chain(plans.goals.iter().map(|g| &g.currency)) {
        if !all.contains(c) {
            all.push(c.clone());
        }
    }
    if all.is_empty() {
        all = book.operating_currencies.clone();
    }
    // the main ones first
    let main = &book.operating_currencies;
    all.sort_by_key(|c| main.iter().position(|m| m == c).unwrap_or(usize::MAX));
    all.truncate(4);
    all
}

pub fn render<'a>(
    book: &'a Book,
    w: &'a Words,
    shell: Shell<'a>,
    ask: &Ask,
    lang: Lang,
) -> Response {
    let today = ask.today;
    let year = Every {
        n: 1,
        step: Step::Year,
    };
    let until = year.nth(today, 1).unwrap_or(today);
    let mut page = Page {
        w,
        shell,
        problems: Vec::new(),
        ahead: Vec::new(),
        no_income: false,
        goals: Vec::new(),
        offers: Vec::new(),
        rules: Vec::new(),
        subs: Vec::new(),
        annual: Vec::new(),
        schedule: Default::default(),
        new: Form::new(book, today, w),
        ignored: 0,
        complete: book.ledger.unread.is_empty(),
        budgets: Vec::new(),
        spans: subs::spans(w),
        month: Date { day: 1, ..today }.to_string(),
        files: (book.ledger.files.iter())
            .map(|f| (&*f.path, short(book, &f.path)))
            .collect(),
        plain: false,
        example_currency: book
            .operating_currencies
            .first()
            .map_or("USD", String::as_str),
        today,
        next_year: until,
    };
    // an incomplete ledger's balances are wrong, and what it lacks may be there: none is shown (deviation 21)
    if !book.ledger.unread.is_empty() {
        return html(200, &page);
    }
    let entries: &[Arc<_>] = &book.ledger.directives;
    let plans = plans(book);
    let rows = Rows::plain(book, w, ask);
    page.plain = plans.rules.is_empty() && plans.goals.is_empty();
    for p in &plans.problems {
        page.problems.push((
            format!("{}:{}", short(book, &p.file), p.line),
            editor_href(book, ask, &p.file, p.line),
            wrong(&p.kind, lang),
        ));
    }
    let far = (plans.goals.iter().map(|g| g.by)).fold(until, Date::max);
    let two = year.nth(today, 2).unwrap_or(until).max(far);
    let found = occurrences(&plans, entries, today, two);

    if !page.plain {
        let budgets = adzuki_report::budgets::Budgets::new(
            entries.iter().map(|d| &**d),
            book.fava.fiscal_year_end,
        );
        let within: Vec<Occurrence> = (found.iter())
            .filter(|o| o.date <= until)
            .cloned()
            .collect();
        let f = adzuki_plan::forecast(&book.ledger, &budgets, &within, today, until);
        let of = |sums: &[(String, Decimal)], c: &str| {
            (sums.iter().find(|(x, _)| x == c)).map_or(Decimal::new(false, 0, 0), |(_, n)| *n)
        };
        let income = book.ledger.options.root_names()[3];
        page.no_income = !plans
            .rules
            .iter()
            .any(|r| r.legs.iter().any(|l| is_under(&l.account, income)));
        for currency in currencies(book, &plans) {
            let row = |p: &adzuki_plan::Point| {
                let total = of(&p.total, &currency);
                (
                    p.date.to_string(),
                    rows.amount(total, &currency),
                    rows.amount(total - of(&p.budgeted, &currency), &currency),
                )
            };
            page.ahead.push(Ahead {
                budgeted: f
                    .points
                    .iter()
                    .any(|p| !of(&p.budgeted, &currency).is_zero()),
                rows: f.points.iter().map(row).collect(),
                currency,
            });
        }
    }

    page.subs = subs::rows(&rows, &plans, &found, ask);
    // Keep currencies separate and reuse the rule engine's annualization and
    // matching (including skips, changes of interval and already paid charges).
    let mut totals = std::collections::BTreeMap::new();
    for s in page.subs.iter().filter(|s| s.on) {
        let n = s.a_year.exact;
        totals
            .entry(&s.a_year.currency)
            .and_modify(|sum: &mut Decimal| *sum = *sum + n)
            .or_insert(n);
    }
    page.annual = totals.into_iter().map(|(c, n)| rows.named(n, c)).collect();
    let horizon = year.nth(today, 2).unwrap_or(until);
    for o in &found {
        if o.open() && o.date >= today && o.date <= horizon {
            // A later rule of the same name may have a different price.
            let amount = if let Some(s) = &o.rule.sub {
                let prefix = if o.rule.varies { "≈ " } else { "" };
                let price = rows.amount(s.number, &s.currency);
                format!("{prefix}{} {}", price.text, price.currency)
            } else {
                legs(&rows, &of(o.rule), o.rule.varies).0
            };
            page.schedule
                .entry((o.rule.sub.is_some(), o.rule.name.clone(), amount))
                .or_default()
                .push(o.date);
        }
    }
    page.budgets = subs::budget_rows(&rows, ask);

    for g in adzuki_plan::goals(&plans, &book.ledger, &found, today) {
        let c = &g.goal.currency;
        let short = !g.reached() && (g.goal.by <= today || !g.on_track());
        page.goals.push(GoalRow {
            name: g.goal.name.clone(),
            href: ask.to_account(&g.goal.account),
            account: g.goal.account.clone(),
            now: rows.amount(g.now, c),
            target: rows.amount(g.goal.number, c),
            by: g.goal.by,
            percent: g.percent(),
            word: if g.reached() {
                w.reached
            } else if g.goal.by <= today {
                w.missed
            } else if short {
                w.short_of
            } else {
                w.on_track
            },
            short,
            monthly: g.monthly.map(|n| format!("{} {c}", rows.amount(n, c).text)),
        });
    }

    let due: Vec<Offer> = (found.iter())
        .filter(|o| o.state == State::Due)
        .map(|o| due_offer(&rows, w, o))
        .collect();
    let set = book.shared();
    let ignored = set.get("subs_ignored").as_array();
    let ignored: Vec<&str> = (ignored.into_iter().flatten())
        .filter_map(|x| x.as_str())
        .collect();
    let guessed: Vec<Offer> = adzuki_plan::suggest(&plans, entries, &found, today)
        .into_iter()
        .filter_map(|s| {
            let sub = subs::from_found(book, &s, w).map(|(f, entries)| {
                let id = subs::ignored_id(&f.payee, &f.account);
                (f, entries.to_string(), id)
            });
            if sub
                .as_ref()
                .is_some_and(|(_, _, id)| ignored.contains(&id.as_str()))
            {
                page.ignored += 1;
                return None;
            }
            let all: Vec<_> = (s.legs.iter())
                .map(|(a, n, c)| (a.as_str(), *n, c.as_str()))
                .collect();
            let (amount, accounts) = legs(&rows, &all, s.varies);
            let text = s.directive();
            Some(Offer {
                date: s.first,
                name: s.name.clone(),
                payee: s.payee.clone().unwrap_or_default(),
                note: format!("{} · {} {}", every(s.every, lang), s.seen, w.times),
                amount,
                accounts,
                rows: text.lines().count() + 1,
                text,
                skip: String::new(),
                taken: false,
                sub,
            })
        })
        .collect();
    for (name, list) in [(w.due, due), (w.found_recurring, guessed)] {
        if !list.is_empty() {
            page.offers.push((name, list));
        }
    }

    let [assets, liabilities, ..] = book.ledger.options.root_names();
    let mut before = "";
    for r in plans
        .rules
        .iter()
        .filter(|r| r.sub.is_none() && r.goes_on(today))
    {
        // one that takes over later is not in force yet
        if std::mem::replace(&mut before, &r.name) == r.name {
            continue;
        }
        let next = (found.iter()).find(|o| std::ptr::eq(o.rule, r) && o.open() && o.date > today);
        let (amount, accounts) = legs(&rows, &of(r), r.varies);
        page.rules.push(RuleRow {
            next: next.map_or_else(String::new, |o| o.date.to_string()),
            name: r.name.clone(),
            href: editor_href(book, ask, &r.file, r.line),
            payee: r.payee.clone().unwrap_or_default(),
            every: every(r.every, lang),
            amount,
            accounts,
            a_year: (r.a_year(&[assets, liabilities]).into_iter())
                .map(|(c, n)| rows.named(n, &c))
                .collect(),
        });
    }
    // those with no next one last
    page.rules.sort_by(|a, b| {
        (a.next.is_empty(), &a.next, &a.name).cmp(&(b.next.is_empty(), &b.next, &b.name))
    });
    html(200, &page)
}
