//! A month or a year at a glance, what there is to do and to look at, and who was paid (docs/insight.md).

use std::collections::BTreeMap;

use adzuki_core::Decimal;
use adzuki_core::data::{Directive, Kind, Posting};
use adzuki_dues::accounts::Standing;
use adzuki_report::Filtered;
use adzuki_report::inventory::{Balance, Conversion, add_posting};
use adzuki_report::period::Interval;
use adzuki_report::tree::is_under as under;
use adzuki_view::figures::StatKind;
use adzuki_view::overview::{
    self as view, FactKind, NoticeKind, Source, by_payee, overview, payee_filter, unlike,
};
use adzuki_view::statement::Shown;
use askama::Template;

use crate::Response;
use crate::accounts::standing_word;
use crate::book::Book;
use crate::money;
use crate::page::{
    Amount, Ask, Asked, JOURNAL, Points, Rows, Shell, Stat, account_path, entry_path, html, time_of,
};
use crate::words::Words;

type At<'a> = &'a dyn Fn(&str) -> Result<Filtered<'a>, String>;

struct Ranked {
    name: String,
    account: String,
    href: Option<String>,
    amount: Amount,
    /// What of it is in other currencies, as booked.
    parts: Vec<Amount>,
    /// Of the longest bar, and of the whole.
    width: String,
    share: String,
    /// The change since the period before, or how many entries there are.
    note: String,
}

/// One currency's ranking: those shown at once, and the others.
struct Ranking {
    currency: String,
    top: Vec<Ranked>,
    rest: Vec<Ranked>,
}

struct Todo {
    name: String,
    note: String,
    late: bool,
    href: String,
    amount: Option<Amount>,
    count: usize,
}

struct Notice {
    id: String,
    kind: &'static str,
    name: String,
    href: String,
    /// The entries it is about, each by its day.
    entries: Vec<(String, String)>,
    note: String,
    amount: Amount,
}

struct Fact {
    name: &'static str,
    href: Option<String>,
    amounts: Vec<Amount>,
    note: String,
}

struct Large {
    date: String,
    href: String,
    name: String,
    amount: Amount,
}

#[derive(Template)]
#[template(path = "overview.html")]
struct Page<'a> {
    w: &'a Words,
    shell: Shell<'a>,
    /// This month and this year, and whether each is shown.
    spans: Vec<(&'static str, String, bool)>,
    since: Option<String>,
    stats: Vec<Stat>,
    todo: Vec<Todo>,
    notices: Vec<Notice>,
    fine: Vec<Notice>,
    points: Vec<Points>,
    /// The month the bars are to show among the others.
    now: String,
    categories: Vec<Ranking>,
    payees: Vec<Ranking>,
    all_payees: String,
    facts: Vec<Fact>,
    largest: Vec<Large>,
}

fn sum<'a>(postings: impl IntoIterator<Item = &'a Posting>, into: &mut Balance) {
    postings.into_iter().for_each(|p| add_posting(into, p));
}

pub fn render<'a>(
    book: &'a Book,
    w: &'a Words,
    shell: Shell,
    status: u16,
    seen: Option<(&Filtered, &Asked)>,
    (time, at): (&str, At<'a>),
) -> Response {
    let mut page = Page {
        w,
        shell,
        spans: Vec::new(),
        since: None,
        stats: Vec::new(),
        todo: Vec::new(),
        notices: Vec::new(),
        fine: Vec::new(),
        points: Vec::new(),
        now: String::new(),
        categories: Vec::new(),
        payees: Vec::new(),
        all_payees: String::new(),
        facts: Vec::new(),
        largest: Vec::new(),
    };
    if let Some((f, asked)) = seen {
        fill(&mut page, book, f, asked, time, at);
    }
    html(status, &page)
}

/// The journal of one payee's entries.
fn of_payee(ask: &Ask, own: Option<&str>) -> Option<String> {
    let own = own?;
    let filter = if ask.filter.is_empty() {
        own.to_owned()
    } else {
        format!("{} {own}", ask.filter)
    };
    Some(ask.link_at(JOURNAL, &ask.time, &filter, &[]))
}

fn fill<'a>(page: &mut Page, book: &'a Book, f: &Filtered, asked: &Asked, time: &str, at: At<'a>) {
    let (w, today) = (page.w, asked.ask.today);
    // the pages it leads to are of the same time
    let ask = &Ask {
        time: time.to_owned(),
        ..asked.ask.clone()
    };
    let Some(range) = f.range else { return };
    let set = book.shared();
    let source = Source {
        whole: book.whole(&set),
        ids: &book.ids,
        lang: w.lang(),
        today,
    };
    let months = Conversion::parse(&ask.conversion);
    let at = |time: &str| at(time).ok();
    let is = |i: Interval| i.prev(range.begin) == range.begin && i.next(range.begin) == range.end;
    page.spans = vec![
        (w.month_word, (asked.href)(""), is(Interval::Month)),
        (
            w.year_word,
            (asked.href)(&format!("{:04}", today.year)),
            is(Interval::Year),
        ),
    ];
    let all = overview(&source, f, [&asked.shown.conversion, &months], time, &at);
    let Some(all) = all else { return };
    let rows = Rows {
        book,
        end: Some(range.end),
        w,
        ask,
        main: all.main,
        sorted: true,
    };
    page.since = all.since.map(|s| match (s.same_days, w.year_word) {
        (true, "年") => format!("{} {}", s.name, w.same_days),
        (true, _) => format!("{} {}", w.same_days, s.name),
        _ => s.name,
    });
    let kept = all.kept.map_or(String::new(), |n| format!(" · {n:.0}%"));
    page.stats = (all.stats.into_iter())
        .map(|s| headline(&rows, s, &kept))
        .collect();
    if all.going {
        let waiting = source.waiting();
        page.todo = (waiting.todo.into_iter()).map(|t| todo(&rows, t)).collect();
        let (fine, rest): (Vec<_>, Vec<_>) = waiting.notices.into_iter().partition(|n| n.fine);
        [page.fine, page.notices] =
            [fine, rest].map(|all| all.into_iter().map(|n| notice(&rows, n)).collect());
    }
    let months = Asked {
        ask,
        shown: Shown {
            conversion: months.clone(),
            interval: Interval::Month,
        },
        href: asked.href,
    };
    page.points = (all.points.into_iter())
        .map(|p| rows.points(p, &months))
        .collect();
    if all.month {
        page.now = time_of(range, Interval::Month);
    }
    page.categories = ranked(&rows, all.categories);
    page.payees = ranked(&rows, all.payees);
    page.all_payees = ask.link("/payees/", &[]);
    page.facts = all.facts.into_iter().map(|x| fact(&rows, x)).collect();
    page.largest = (all.largest.into_iter())
        .filter_map(|x| {
            Some(Large {
                date: x.date.to_string(),
                href: ask.link(&entry_path(book.ids[x.entry]?), &[]),
                name: x.name,
                amount: rows.write(x.amount),
            })
        })
        .collect();
}

fn headline(rows: &Rows, s: view::Headline, kept: &str) -> Stat {
    let w = rows.w;
    let (key, name) = match s.kind {
        StatKind::Expenses => ("expenses", w.expenses.to_owned()),
        StatKind::Income => ("income", w.income.to_owned()),
        StatKind::Net => ("net", format!("{}{kept}", w.left_over)),
        // the balance sheet says each currency by itself, so its figure is another: this one is of them all
        _ if s.parts.is_empty() => ("worth", w.net_worth.to_owned()),
        _ => ("worth", format!("{} · {}", w.net_worth, w.all_converted)),
    };
    Stat {
        key,
        name,
        amounts: rows.write_all(s.amounts),
        parts: rows.write_all(s.parts),
        besides: rows.write_named(s.besides),
        change: rows.write_signed(s.change),
    }
}

fn todo(rows: &Rows, t: view::Todo) -> Todo {
    let (w, ask) = (rows.w, rows.ask);
    let count = |name: &str, path, count| Todo {
        name: name.to_owned(),
        note: String::new(),
        late: false,
        href: ask.link_at(path, "", "", &[]),
        amount: None,
        count,
    };
    match t {
        view::Todo::Bill {
            account,
            title,
            standing,
            due,
            left,
        } => Todo {
            name: title,
            note: format!("{} {due}", standing_word(w, standing)),
            late: standing == Standing::Late,
            href: ask.to_account(&account),
            amount: Some(rows.write_one(left)),
            count: 0,
        },
        view::Todo::Planned(n) => count(w.planning, "/planning/", n),
        view::Todo::Reconcile(n) => count(w.to_reconcile, "/accounts/", n),
    }
}

fn notice(rows: &Rows, n: view::Notice) -> Notice {
    let (book, w, ask) = (rows.book, rows.w, rows.ask);
    let link = |i: usize| {
        let day = book.ledger.directives[i].date.to_string();
        Some((day, ask.link(&entry_path(book.ids[i]?), &[])))
    };
    let usual = n.usual.map(|a| rows.write_one(a));
    let usually = |a: &Amount| format!("{} {}", w.usually, a.text);
    let (kind, note, href) = match n.kind {
        NoticeKind::Large => (w.large, String::new(), String::new()),
        NoticeKind::MaybeTwice => (w.maybe_twice, format!("×{}", n.times), String::new()),
        NoticeKind::AboveUsual => (
            w.above_usual,
            format!(
                "{} · {}",
                n.month,
                usual.as_ref().map_or(String::new(), usually)
            ),
            ask.link_at(&account_path(&n.account), &n.month, "", &[]),
        ),
        NoticeKind::NewPrice | NoticeKind::AfterStop => (
            if n.kind == NoticeKind::NewPrice {
                w.new_price
            } else {
                w.after_stop
            },
            (usual.as_ref()).map_or(String::new(), |a| format!("{} {}", usually(a), a.currency)),
            ask.link_at("/planning/", "", "", &[]),
        ),
    };
    Notice {
        id: n.id,
        kind,
        name: n.name,
        href,
        entries: n.entries.into_iter().filter_map(link).collect(),
        note,
        amount: rows.write_one(n.amount),
    }
}

fn ranked(rows: &Rows, all: Vec<view::Ranking>) -> Vec<Ranking> {
    let one = |r: view::Ranked| Ranked {
        href: if r.account.is_empty() {
            of_payee(rows.ask, r.filter.as_deref())
        } else {
            rows.href(&r.account)
        },
        note: if r.account.is_empty() {
            format!("×{}", r.count)
        } else {
            r.change.map_or(String::new(), |a| money::text(&a, true))
        },
        name: r.name,
        account: r.account,
        amount: rows.write(r.amount),
        parts: rows.write_all(r.parts),
        width: format!("{:.1}", r.share),
        share: format!("{:.0}%", r.share),
    };
    let all = all.into_iter().map(|r| Ranking {
        currency: r.currency,
        top: r.top.into_iter().map(one).collect(),
        rest: r.rest.into_iter().map(one).collect(),
    });
    all.collect()
}

fn fact(rows: &Rows, x: view::Fact) -> Fact {
    let (w, ask) = (rows.w, rows.ask);
    let page = |path: &str| Some(ask.link_at(path, "", "", &[]));
    let month = || Some(ask.link_at("/overview/", &x.month, &ask.filter, &[]));
    let (name, href) = match x.kind {
        FactKind::MonthSpent => (w.a_month_spent, None),
        FactKind::Dearest => (w.dearest, month()),
        FactKind::Cheapest => (w.cheapest, month()),
        FactKind::WorthOver => (w.worth_over, None),
        FactKind::Pay => (w.pay, page("/people/")),
        FactKind::Subscriptions => (w.subscriptions, page("/planning/")),
        FactKind::Advanced => (w.advanced_back, page("/claims/")),
        FactKind::Investment => (
            w.investment_income,
            rows.href(rows.book.ledger.options.root_names()[3]),
        ),
    };
    Fact {
        name,
        href,
        amounts: if x.kind == FactKind::Pay {
            rows.write_named(x.amounts)
        } else {
            rows.write_all(x.amounts)
        },
        note: x.month,
    }
}

struct Flow {
    date: String,
    note: String,
    spent: Vec<Amount>,
    received: Vec<Amount>,
    count: usize,
}

struct Line {
    months: Vec<Flow>,
    recent: Vec<Flow>,
    name: String,
    href: Option<String>,
    spent: Vec<Amount>,
    received: Vec<Amount>,
    count: usize,
    last: String,
}

#[derive(Template)]
#[template(path = "payees.html")]
struct Payees<'a> {
    w: &'a Words,
    shell: Shell<'a>,
    lines: Vec<Line>,
}

pub fn payees(
    book: &Book,
    w: &Words,
    shell: Shell,
    status: u16,
    seen: Option<(&Filtered, &Asked)>,
) -> Response {
    let mut lines = Vec::new();
    if let Some((f, asked)) = seen {
        let rows = Rows::plain(book, w, asked.ask);
        let set = book.shared();
        let main = book.operating_currencies.first();
        let shown = |b: &Balance, turned: bool| -> Vec<Amount> {
            let t = asked.shown.conversion.apply(b, &f.prices, f.price_date());
            let mut all: Vec<Amount> = (t.iter().filter(|(_, n)| !n.is_zero()))
                .map(|(c, n)| rows.named(if turned { -*n } else { *n }, c))
                .collect();
            all.sort_by_key(|a| (Some(&a.currency) != main, a.currency.clone()));
            all
        };
        let [.., income, expenses] = book.ledger.options.root_names();
        let mut history: BTreeMap<&str, Vec<&Directive>> = BTreeMap::new();
        let all = by_payee(f, &book.whole(&set), |name, d| {
            if !shell.veiled {
                history.entry(name).or_default().push(d);
            }
        });
        // Convert after grouping, at the report's valuation date just like the totals.
        let flow = |date: String, note: String, entries: &[&Directive]| {
            let mut spent = Balance::default();
            let mut received = Balance::default();
            for d in entries {
                if let Kind::Transaction { postings, .. } = &d.kind {
                    sum(
                        postings.iter().filter(|p| under(&p.account, expenses)),
                        &mut spent,
                    );
                    sum(
                        postings.iter().filter(|p| under(&p.account, income)),
                        &mut received,
                    );
                }
            }
            Flow {
                date,
                note,
                spent: shown(&spent, false),
                received: shown(&received, rows.turned(true)),
                count: entries.len(),
            }
        };
        let unlike = unlike(&all);
        lines = (all.iter())
            .map(|(name, p)| {
                let entries = history.remove(name).unwrap_or_default();
                let months = entries
                    .chunk_by(|a, b| (a.date.year, a.date.month) == (b.date.year, b.date.month))
                    .map(|ds| {
                        let d = ds[0].date;
                        flow(format!("{:04}-{:02}", d.year, d.month), String::new(), ds)
                    })
                    .collect();
                let recent = entries
                    .iter()
                    .rev()
                    .take(6)
                    .map(|d| {
                        let Kind::Transaction { narration, .. } = &d.kind else {
                            unreachable!()
                        };
                        flow(d.date.to_string(), narration.to_string(), &[*d])
                    })
                    .collect();
                Line {
                    months,
                    recent,
                    name: (*name).to_owned(),
                    href: of_payee(asked.ask, payee_filter(name, &unlike).as_deref()),
                    spent: shown(&p.spent, false),
                    received: shown(&p.received, rows.turned(true)),
                    count: p.count,
                    last: p.last.map_or(String::new(), |d| d.to_string()),
                }
            })
            .collect();
        let size = |l: &Line| {
            let first = l.spent.first().filter(|a| Some(&a.currency) == main);
            first.map_or(Decimal::ZERO, |a| a.exact)
        };
        lines.sort_by(|a, b| size(b).cmp(&size(a)).then(b.count.cmp(&a.count)));
    }
    html(status, &Payees { w, shell, lines })
}
