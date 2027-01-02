//! The planning page (docs/planning.md): where the balances are heading, the goals, the occurrences to write into the
//! ledger, and the recurring transactions, planned or only found.

use adzuki_core::Date;
use adzuki_diag::Lang;
use adzuki_edit::Style;
use adzuki_edit::intent::render as written;
use adzuki_plan::rules::Wrong;
use adzuki_plan::{Every, Plans, Step, new_txn, skip};
use adzuki_view::figures;
use adzuki_view::plan::{self as view, Due, Found, GoalWord, Moved, every};
use askama::Template;

use crate::Response;
use crate::book::Book;
use crate::edit::short;
use crate::forms::editor_href;
use crate::page::{Amount, Ask, Rows, Shell, html};
use crate::subs::{self, BudgetRow, Form, Row};
use crate::words::Words;

pub fn plans(book: &Book) -> Plans {
    book.whole(&book.shared()).plans()
}

/// How many occurrences are due.
pub fn due(book: &Book, today: Date) -> usize {
    let set = book.shared();
    let whole = book.whole(&set);
    whole.due(&whole.plans(), today)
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

/// The number of the first leg, and where it goes from and to.
fn legs(rows: &Rows, m: Option<&Moved>) -> (String, String) {
    let Some(m) = m else {
        return Default::default();
    };
    let about = if m.about { "≈ " } else { "" };
    let a = rows.write(m.amount.clone());
    (
        format!("{about}{} {}", a.text, a.currency),
        (m.accounts.iter())
            .map(|a| rows.book.label(a, rows.w))
            .collect::<Vec<_>>()
            .join(" → "),
    )
}

fn due_offer(rows: &Rows, w: &Words, d: &Due) -> Offer {
    let o = &d.occurrence;
    let text = written(&new_txn(o), Style::default());
    let (amount, accounts) = legs(rows, d.moved.as_ref());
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

fn found_offer(book: &Book, rows: &Rows, w: &Words, lang: Lang, f: &Found) -> Offer {
    let s = &f.suggestion;
    let (amount, accounts) = legs(rows, f.moved.as_ref());
    let text = s.directive();
    Offer {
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
        sub: (f.sub.as_ref()).map(|n| {
            let (form, entries) = subs::from_found(book, s, n, w);
            (form, entries.to_string(), n.id())
        }),
    }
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
    let set = book.shared();
    let all = view::plan(&rows.figures(), &plans, &set);

    page.no_income = all.no_income;
    for a in all.ahead {
        let point = |(date, total, left): (Date, figures::Amount, figures::Amount)| {
            (date.to_string(), rows.write(total), rows.write(left))
        };
        page.ahead.push(Ahead {
            currency: a.currency,
            budgeted: a.budgeted,
            rows: a.points.into_iter().map(point).collect(),
        });
    }
    page.subs = subs::rows(&rows, &all.subs, ask);
    page.annual = rows.write_named(all.annual);
    for c in all.schedule {
        let mark = if c.about { "≈ " } else { "" };
        let amount = c.amount.map(|a| rows.write(a));
        let amount = amount.map(|a| format!("{mark}{} {}", a.text, a.currency));
        let to = (c.sub, c.name, amount.unwrap_or_default());
        // two prices are one where the numbers are hidden
        let dates = page.schedule.entry(to).or_default();
        dates.extend(c.dates);
        dates.sort();
    }
    page.budgets = subs::budget_rows(&rows, &all.budgets, ask);
    for g in all.goals {
        page.goals.push(GoalRow {
            href: ask.to_account(&g.account),
            now: rows.write(g.now),
            target: rows.write(g.target),
            by: g.by,
            percent: g.percent,
            word: match g.word {
                GoalWord::Reached => w.reached,
                GoalWord::Missed => w.missed,
                GoalWord::Short => w.short_of,
                GoalWord::OnTrack => w.on_track,
            },
            short: g.short,
            monthly: (g.monthly.map(|a| rows.write(a)))
                .map(|a| format!("{} {}", a.text, a.currency)),
            name: g.name,
            account: g.account,
        });
    }
    page.ignored = all.ignored;
    let due = all.due.iter().map(|d| due_offer(&rows, w, d)).collect();
    let found = (all.found.iter())
        .map(|f| found_offer(book, &rows, w, lang, f))
        .collect();
    for (name, list) in [(w.due, due), (w.found_recurring, found)] {
        let list: Vec<Offer> = list;
        if !list.is_empty() {
            page.offers.push((name, list));
        }
    }
    for x in all.rules {
        let (amount, accounts) = legs(&rows, x.moved.as_ref());
        let r = x.rule;
        page.rules.push(RuleRow {
            next: x.next.map_or_else(String::new, |d| d.to_string()),
            name: r.name.clone(),
            href: editor_href(book, ask, &r.file, r.line),
            payee: r.payee.clone().unwrap_or_default(),
            every: every(r.every, lang),
            amount,
            accounts,
            a_year: rows.write_named(x.a_year),
        });
    }
    html(200, &page)
}
