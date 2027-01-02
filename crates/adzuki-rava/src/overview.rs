//! A month or a year at a glance, what there is to do and to look at, and who was paid (docs/insight.md).

use std::collections::{BTreeMap, HashMap, HashSet};

use adzuki_core::data::{Directive, Kind, Posting};
use adzuki_core::{Date, Decimal};
use adzuki_dues::accounts::Standing;
use adzuki_plan::subs::{self, Status};
use adzuki_report::inventory::{Balance, Conversion, Totals, add_posting};
use adzuki_report::period::{DateRange, Interval};
use adzuki_report::prices::Prices;
use adzuki_report::tree::TreeNode;
use adzuki_report::{Filtered, income_statement};
use askama::Template;

use adzuki_view::figures::StatKind;
use adzuki_view::statement::Shown;

use crate::Response;
use crate::accounts::{bill, cards, checks};
use crate::book::Book;
use crate::page::{
    Amount, Ask, Asked, JOURNAL, Points, Rows, Shell, Stat, entry_path, find, html,
    main_currencies, neighbor, node, place, time_of,
};
use crate::words::Words;
use crate::{finding, pay, plan};

/// How many of a ranking are shown at once, and of the largest expenses.
const TOP: usize = 8;
const LARGEST: usize = 5;
/// How far back something is worth a look.
const DAYS: i64 = 30;
/// A category's month is more than usual from half as much again on, and this much above it.
const ABOVE: u128 = 300;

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

/// What a period's currencies are worth in the first of them, at its last day's prices.
struct Values<'a> {
    main: &'a [String],
    /// By the currency's place; none without a price.
    rates: Vec<Option<Decimal>>,
}

impl<'a> Values<'a> {
    fn new(main: &'a [String], f: &Filtered) -> Self {
        let rate = |c: &String| match &main[0] {
            first if first == c => Some(Decimal::new(false, 1, 0)),
            first => f.prices.get(c, first, f.price_date()),
        };
        Self {
            main,
            rates: main.iter().map(rate).collect(),
        }
    }

    /// The currencies that are ranked: the first, for all there is a price for, and each other by itself.
    fn ranked(&self) -> impl Iterator<Item = &'a String> {
        let others = self.main.iter().zip(&self.rates).skip(1);
        (self.main.iter().take(1)).chain(others.filter(|(_, r)| r.is_none()).map(|(c, _)| c))
    }

    /// How much there is in a currency that is ranked.
    fn of(&self, t: &Totals, c: &str) -> Decimal {
        if c != self.main[0] {
            return find(t, c).unwrap_or(Decimal::ZERO);
        }
        (self.main.iter().zip(&self.rates)).fold(Decimal::ZERO, |sum, (c, rate)| {
            match (find(t, c), rate) {
                (Some(n), Some(rate)) => sum + n * *rate,
                _ => sum,
            }
        })
    }

    /// A figure as one amount, with what it is made of in other currencies; one without a price stays beside it.
    fn together(&self, rows: &Rows, mut s: Stat) -> Stat {
        let first = &self.main[0];
        let totals = |all: &[Amount]| {
            let mut t = Totals::default();
            all.iter().for_each(|a| t.add(&a.currency, a.exact));
            t
        };
        let apart = |t: &Totals| {
            let mut out = Totals::default();
            for c in self.ranked().skip(1) {
                if let Some(n) = find(t, c).filter(|n| !n.is_zero()) {
                    out.add(c, n);
                }
            }
            out.add(first, self.of(t, first));
            out
        };
        let shown = |all: Vec<Amount>| -> Vec<Amount> {
            let own = |a: &Amount| a.currency == *first || !a.exact.is_zero();
            all.into_iter().filter(own).collect()
        };
        let (now, change) = (totals(&s.amounts), totals(&s.change));
        s.parts = self.parts(rows, &now, first);
        s.amounts = shown(rows.whole(&apart(&now), false));
        // what is in no column and has no price to count it in stays said beside the figure
        let seen: Vec<String> = s
            .amounts
            .iter()
            .chain(&s.parts)
            .map(|a| a.currency.clone())
            .collect();
        s.besides.retain(|b| !seen.contains(&b.currency));
        if !s.change.is_empty() {
            s.change = shown(rows.changes(&apart(&change), false));
        }
        s
    }

    /// The amounts in it that are in other currencies.
    fn parts(&self, rows: &Rows, t: &Totals, c: &str) -> Vec<Amount> {
        if c != self.main[0] {
            return Vec::new();
        }
        let others = self.main.iter().zip(&self.rates).skip(1);
        others
            .filter(|(_, rate)| rate.is_some())
            .filter_map(|(c, _)| Some((c, find(t, c).filter(|n| !n.is_zero())?)))
            .map(|(c, n)| rows.amount(n, c))
            .collect()
    }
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

fn under(account: &str, root: &str) -> bool {
    account
        .strip_prefix(root)
        .is_some_and(|r| r.is_empty() || r.starts_with(':'))
}

fn sum<'a>(postings: impl IntoIterator<Item = &'a Posting>, into: &mut Balance) {
    postings.into_iter().for_each(|p| add_posting(into, p));
}

/// Its postings on accounts under `root`, unless there are none.
fn of(postings: &[Posting], root: &str) -> Option<Balance> {
    let mut b = Balance::default();
    let mut any = false;
    for p in postings.iter().filter(|p| under(&p.account, root)) {
        any = true;
        add_posting(&mut b, p);
    }
    any.then_some(b)
}

fn first_of(d: Date) -> Date {
    Date { day: 1, ..d }
}

/// The first day of the month `by` after a day's.
fn month(d: Date, by: i64) -> Option<Date> {
    let n = i64::from(d.year) * 12 + i64::from(d.month) - 1 + by;
    Date::new(n.div_euclid(12), n.rem_euclid(12) + 1, 1)
}

fn name_of(d: Date) -> String {
    d.to_string()[..7].to_owned()
}

fn whole(r: DateRange, i: Interval) -> bool {
    i.prev(r.begin) == r.begin && i.next(r.begin) == r.end
}

fn divided(n: Decimal, by: u8) -> Decimal {
    n.checked_div(Decimal::new(false, by.into(), 0))
        .unwrap_or(n)
}

fn percent(n: Decimal, of: Decimal) -> f64 {
    // divided as decimals: as floats, the same share of other amounts could round the other way
    let share = if of.is_zero() {
        None
    } else {
        n.checked_div(of).ok()
    };
    share.map_or(0.0, |s| place(s) * 100.0)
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

fn fill<'a>(page: &mut Page, book: &'a Book, f: &Filtered, asked: &Asked, time: &str, at: At<'a>) {
    let (w, conversion, today) = (page.w, &asked.shown.conversion, asked.ask.today);
    // the pages it leads to are of the same time
    let ask = &Ask {
        time: time.to_owned(),
        ..asked.ask.clone()
    };
    let Some(range) = f.range else { return };
    let year = whole(range, Interval::Year);
    let one_month = whole(range, Interval::Month);
    let going = range.begin <= today && today < range.end;
    let this = format!("{:04}", today.year);
    page.spans = vec![
        (w.month_word, (asked.href)(""), one_month),
        (w.year_word, (asked.href)(&this), year),
    ];
    let [income, net, expenses] = income_statement(f, conversion);
    let roots = [income, expenses];
    let before = range.begin.add_days(-1).unwrap_or(range.begin);
    let last = range.end_inclusive();
    let worth = |day: Date| worth(book, conversion, &f.prices, day, at);
    let (from, to) = (worth(before), worth(last));
    // what is owned counts too, and a month without anything has its zeros
    let used = main_currencies(book, &roots);
    let own = book.operating_currencies.iter().enumerate();
    let mut main: Vec<String> = own
        .filter(|(i, c)| *i == 0 || used.contains(c) || find(&to, c).is_some_and(|n| !n.is_zero()))
        .map(|(_, c)| c.clone())
        .collect();
    if main.is_empty() {
        main = used;
    }
    if main.is_empty() {
        main.extend(to.iter().next().map(|(c, _)| c.to_owned()));
    }
    if main.is_empty() {
        return;
    }
    let rows = Rows {
        book,
        end: Some(range.end),
        w,
        ask,
        main,
        sorted: true,
    };
    let [income, expenses] = &roots;

    // a year that goes on, beside the same days of the one before
    let past = if year && going {
        Date::new(
            i64::from(today.year) - 1,
            today.month.into(),
            today.day.into(),
        )
        .or_else(|| Date::new(i64::from(today.year) - 1, 2, 28))
        .map(|end| {
            (
                format!("{:04}", end.year),
                format!("{:04}-01-01 - {end}", end.year),
            )
        })
    } else {
        neighbor(time, -1).map(|t| (t.clone(), t))
    };
    let past = past.and_then(|(name, time)| Some((name, at(&time).ok()?)));
    let old = past.as_ref().map(|(_, f)| income_statement(f, conversion));
    let same_days = year && going;
    page.since = past
        .as_ref()
        .map(|(name, _)| match (same_days, w.year_word) {
            (true, "年") => format!("{name} {}", w.same_days),
            (true, _) => format!("{} {name}", w.same_days),
            _ => name.clone(),
        });
    let until = same_days.then(|| at(&format!("{:04}-01-01 - {today}", today.year)).ok());
    let now = until.flatten().map(|f| income_statement(&f, conversion));
    // the figures are of the whole period, their change of the days there are to compare
    let stat = |kind, n: &TreeNode, i: usize| {
        let mut s = rows.stat(kind, n, old.as_ref().map(|o| &o[i]));
        if let (Some(now), Some(old)) = (&now, &old) {
            s.change = rows.stat(kind, &now[i], Some(&old[i])).change;
        }
        s
    };
    let mut kept = w.left_over.to_owned();
    let values = Values::new(&rows.main, f);
    if values.ranked().count() == 1 {
        let [i, n] = [income, &net].map(|x| values.of(&x.balance_children, &rows.main[0]));
        if i.is_sign_negative() && !i.is_zero() {
            kept = format!("{kept} · {:.0}%", percent(n, i));
        }
    }
    page.stats = vec![
        stat(StatKind::Expenses, expenses, 2),
        stat(StatKind::Income, income, 0),
        Stat {
            name: kept,
            ..stat(StatKind::Net, &net, 1)
        },
    ];
    let mut change = to.clone();
    for (c, n) in from.iter() {
        change.add(c, -*n);
    }
    let worth = Stat {
        key: "worth",
        name: w.net_worth.to_owned(),
        amounts: rows.whole(&to, false),
        parts: Vec::new(),
        besides: rows.besides(&to, false, &rows.whole(&to, false), &[]),
        change: if past.is_some() && !year {
            rows.changes(&change, false)
        } else {
            Vec::new()
        },
    };
    page.stats.push(worth);
    let stats = std::mem::take(&mut page.stats).into_iter();
    page.stats = stats.map(|s| values.together(&rows, s)).collect();
    // the balance sheet says each currency by itself, so its figure is another: this one is of them all
    for s in &mut page.stats {
        if s.key == "worth" && !s.parts.is_empty() {
            s.name = format!("{} · {}", w.net_worth, w.all_converted);
        }
    }

    if going {
        page.todo = todo(&rows, ask);
        let all = notices(&rows);
        let set = book.shared();
        let fine = set.get("alerts_confirmed").as_array();
        let fine: Vec<&str> = (fine.into_iter().flatten())
            .filter_map(|v| v.as_str())
            .collect();
        (page.fine, page.notices) = all.into_iter().partition(|n| fine.contains(&&*n.id));
    }

    // the year's months, or the twelve up to the period's last
    let first = if year {
        range.begin
    } else {
        month(last, -11).unwrap_or(range.begin)
    };
    let end = month(last, 1).and_then(|d| d.add_days(-1)).unwrap_or(last);
    if let Ok(f) = at(&format!("{first} - {end}")) {
        let [income, _, expenses] = income_statement(&f, conversion);
        let months = Asked {
            ask,
            shown: Shown {
                conversion: Conversion::parse(&ask.conversion),
                interval: Interval::Month,
            },
            href: asked.href,
        };
        page.points = rows.flow(&f, &months, &income, &expenses);
    }
    if one_month {
        page.now = time_of(range, Interval::Month);
    }
    page.categories = categories(
        &rows,
        &values,
        expenses,
        old.as_ref().map(|o| &o[2]),
        now.as_ref(),
    );
    let who = by_payee(f, book);
    page.payees = top_payees(&rows, &values, &who, f, conversion);
    page.all_payees = ask.link("/payees/", &[]);
    if year {
        page.facts = facts(&rows, f, conversion, &page.points, [&from, &to]);
        page.largest = largest(&rows, &values, f, conversion);
    }
}

/// What is owned less what is owed at the end of a day, without the accounts Ledger X's settings leave out of it.
fn worth<'a>(
    book: &'a Book,
    conversion: &Conversion,
    prices: &Prices,
    day: Date,
    at: At<'a>,
) -> Totals {
    let [assets, liabilities, ..] = book.ledger.options.root_names();
    let set = book.shared();
    let out = set.get("networth_exclude").as_array();
    let out: Vec<&str> = (out.into_iter().flatten())
        .filter_map(|v| v.as_str())
        .collect();
    let mut b = Balance::default();
    let Ok(f) = at("") else {
        return Totals::default();
    };
    for d in f.entries.iter().take_while(|d| d.date <= day) {
        if let Kind::Transaction { postings, .. } = &d.kind {
            let own = |p: &&Posting| {
                (under(&p.account, assets) || under(&p.account, liabilities))
                    && !out.iter().any(|x| under(&p.account, x))
            };
            sum(postings.iter().filter(own), &mut b);
        }
    }
    conversion.apply(&b, prices, Some(day))
}

fn todo(rows: &Rows, ask: &Ask) -> Vec<Todo> {
    let (book, w) = (rows.book, rows.w);
    let today = ask.today;
    let page = |path: &str| ask.link_at(path, "", "", &[]);
    let mut out = Vec::new();
    for c in cards(book, today) {
        let standing = c.standing(today);
        if standing == Standing::Settled {
            continue;
        }
        let b = bill(rows, &c);
        out.push(Todo {
            name: b.title,
            note: format!("{} {}", b.standing, b.due),
            late: standing == Standing::Late,
            href: b.href,
            amount: Some(b.left),
            count: 0,
        });
    }
    let mut count = |name: &str, path, count| {
        if count > 0 {
            out.push(Todo {
                name: name.to_owned(),
                note: String::new(),
                late: false,
                href: page(path),
                amount: None,
                count,
            });
        }
    };
    count(w.planning, "/planning/", plan::due(book, today));
    count(w.to_reconcile, "/accounts/", checks(book, today).len());
    out
}

/// A number in a transaction's likeness, as Ledger X writes it: at least two decimals and at most ten.
fn number_text(n: Decimal) -> String {
    let n = n
        .quantize(Decimal::new(false, 1, -10))
        .unwrap_or(n)
        .to_fixed();
    let (whole, part) = n.split_once('.').unwrap_or((&n, ""));
    let part = part.trim_end_matches('0');
    format!("{whole}.{part:0<2}")
}

/// What a transaction looks like apart from where it is: the same words as Ledger X's, as both keep what was looked at
/// in one list.
fn likeness(d: &Directive) -> String {
    let Kind::Transaction {
        payee,
        narration,
        postings,
        ..
    } = &d.kind
    else {
        return String::new();
    };
    let mut all: Vec<String> = (postings.iter())
        .map(|p| {
            let u = p.units.as_ref();
            let n = u.and_then(|u| u.number.as_option().copied());
            let c = u.and_then(|u| u.currency.as_option());
            format!(
                "{} {} {}",
                p.account,
                number_text(n.unwrap_or(Decimal::ZERO)),
                c.map_or("", String::as_str)
            )
        })
        .collect();
    all.sort_unstable();
    let payee = payee.as_deref().unwrap_or("");
    format!("{}|{payee}|{narration}|{}", d.date, all.join(";"))
}

fn called(d: &Directive) -> String {
    let Kind::Transaction {
        payee, narration, ..
    } = &d.kind
    else {
        return String::new();
    };
    let payee = payee.as_deref().filter(|p| !p.is_empty());
    payee.unwrap_or(narration).to_owned()
}

/// What looks unusual today in the whole ledger, the latest first.
fn notices(rows: &Rows) -> Vec<Notice> {
    let (book, w, ask) = (rows.book, rows.w, rows.ask);
    let today = ask.today;
    let entries = &book.ledger.directives;
    let since = today.add_days(-DAYS).unwrap_or(today);
    let [.., expenses] = book.ledger.options.root_names();
    let main = book.operating_currencies.first();
    let prices = Prices::new(entries.iter().map(|d| &**d));
    let in_main = Conversion::parse(main.map_or("units", String::as_str));
    // what is spent, at the day's price in the first operating currency
    let spent = |ps: &[Posting], day: Date| {
        let t = in_main.apply(&of(ps, expenses)?, &prices, Some(day));
        Some(main.map_or(Decimal::ZERO, |c| find(&t, c).unwrap_or(Decimal::ZERO)))
    };
    let link = |i: usize| {
        let id = book.ids[i]?;
        Some((entries[i].date.to_string(), ask.link(&entry_path(id), &[])))
    };
    let mut out: Vec<(Date, Notice)> = Vec::new();
    let mut alike: Vec<(String, Vec<usize>)> = Vec::new();
    let mut place: HashMap<String, usize> = HashMap::new();
    let large = finding::large(book);
    // each category's sums, this month's and those of the six before
    let this = first_of(today);
    let mut months: BTreeMap<String, [Decimal; 7]> = BTreeMap::new();
    for (i, d) in entries.iter().enumerate() {
        let Kind::Transaction { postings, tags, .. } = &d.kind else {
            continue;
        };
        if d.date > today {
            break;
        }
        let back = (i64::from(this.year) - i64::from(d.date.year)) * 12 + i64::from(this.month)
            - i64::from(d.date.month);
        if main.is_some()
            && let Some(back @ 0..=6) = usize::try_from(back).ok()
        {
            for p in postings {
                let mut parts = p.account.match_indices(':').map(|(i, _)| i);
                let Some(_) = parts.next().filter(|_| under(&p.account, expenses)) else {
                    continue;
                };
                let group = &p.account[..parts.next().unwrap_or(p.account.len())];
                let n = spent(std::slice::from_ref(p), d.date).unwrap_or(Decimal::ZERO);
                let of = months.entry(group.to_owned()).or_insert([Decimal::ZERO; 7]);
                of[back] = of[back] + n;
            }
        }
        if d.date < since || book.ids[i].is_none() {
            continue;
        }
        if !tags.iter().any(|t| t == "transfer" || t == "fx") {
            let like = likeness(d);
            let at = *place.entry(like.clone()).or_insert_with(|| {
                alike.push((like, Vec::new()));
                alike.len() - 1
            });
            alike[at].1.push(i);
        }
        if let (Some(least), Some(n), Some(c)) = (large, spent(postings, d.date), main)
            && n >= least
            && !n.is_zero()
        {
            out.push((
                d.date,
                Notice {
                    id: format!("large|{}", likeness(d)),
                    kind: w.large,
                    name: called(d),
                    href: String::new(),
                    entries: link(i).into_iter().collect(),
                    note: String::new(),
                    amount: rows.named(n, c),
                },
            ));
        }
    }
    for (like, all) in alike.into_iter().filter(|(_, all)| all.len() > 1) {
        let d = &entries[all[0]];
        let Kind::Transaction { postings, .. } = &d.kind else {
            continue;
        };
        let units = |p: &&Posting| {
            let u = p.units.as_ref()?;
            Some((*u.number.as_option()?, u.currency.as_option()?.clone()))
        };
        let more = |p: &&Posting| units(p).is_some_and(|(n, _)| n > Decimal::ZERO);
        let one = postings.iter().find(more).or(postings.first());
        let (n, c) = one
            .and_then(|p| units(&p))
            .unwrap_or((Decimal::ZERO, String::new()));
        out.push((
            d.date,
            Notice {
                id: format!("dup|{like}"),
                kind: w.maybe_twice,
                name: called(d),
                href: String::new(),
                note: format!("×{}", all.len()),
                entries: all.iter().filter_map(|i| link(*i)).collect(),
                amount: rows.named(n, &c),
            },
        ));
    }
    let number = |n: u128| Decimal::new(false, n, 0);
    let six = number(6);
    if let (true, Some(c)) = (book.shared().there(), main) {
        for (group, [now, before @ ..]) in &months {
            let some = Decimal::new(false, 5, -3);
            let all = before.iter().fold(Decimal::ZERO, |a, n| a + *n);
            // three of the six months or more, half as much again as they were, and well above
            if before.iter().filter(|n| **n > some).count() < 3
                || *now * number(4) <= all
                || *now * six - all < number(ABOVE) * six
            {
                continue;
            }
            let day = name_of(today);
            let mean = rows.named(divided(all, 6), c);
            out.push((
                today,
                Notice {
                    id: format!("cat|{day}|{group}"),
                    kind: w.above_usual,
                    name: rows.book.label(group, w).to_owned(),
                    href: ask.link_at(&crate::page::account_path(group), &day, "", &[]),
                    entries: Vec::new(),
                    note: format!("{day} · {} {}", w.usually, mean.text),
                    amount: rows.named(*now, c),
                },
            ));
        }
    }
    for r in &plan::plans(book).rules {
        let Some(s) = &r.sub else { continue };
        let paid = |i: usize| {
            let (n, c) = subs::paid(&entries[i], s, expenses)?;
            if c == s.currency {
                return Some((n, false));
            }
            let mut b = Balance::default();
            if let Kind::Transaction { postings, .. } = &entries[i].kind {
                let one = postings.iter().find(|p| {
                    let u = p.units.as_ref();
                    u.is_some_and(|u| {
                        u.number.as_option() == Some(&n)
                            && u.currency.as_option().is_some_and(|x| x == c)
                    })
                });
                sum(one, &mut b);
            }
            let to = Conversion::parse(&s.currency).apply(&b, &prices, Some(entries[i].date));
            Some((find(&to, &s.currency).unwrap_or(n), true))
        };
        let plain = |i: &&usize| !s.topups.contains(i) && !s.refunds.contains(i);
        let mut own = s.charges.iter().filter(plain).rev();
        let (kind, word, i) = if s.status == Status::Active {
            let Some(&i) = own.next() else { continue };
            let Some((n, other)) = paid(i) else { continue };
            let off = (n - s.number).abs();
            let far = s.number * Decimal::new(false, if other { 5 } else { 1 }, -2);
            let least = Decimal::new(false, 1, -2);
            if r.varies || entries[i].date < s.since || off <= far.max(least) {
                continue;
            }
            ("priceChanged", w.new_price, i)
        } else {
            let late = own.find(|i| entries[**i].date > s.state_since);
            let Some(&i) = late else { continue };
            ("chargedWhileInactive", w.after_stop, i)
        };
        let day = entries[i].date;
        let Some((n, c)) = subs::paid(&entries[i], s, expenses) else {
            continue;
        };
        if day < since || day > today {
            continue;
        }
        let was = rows.named(s.number, &s.currency);
        out.push((
            day,
            Notice {
                id: format!("sub|{}|{kind}|{day}", r.name),
                kind: word,
                name: r.name.clone(),
                href: ask.link_at("/planning/", "", "", &[]),
                entries: link(i).into_iter().collect(),
                note: if s.status == Status::Active {
                    format!("{} {} {}", w.usually, was.text, was.currency)
                } else {
                    String::new()
                },
                amount: rows.named(n, c),
            },
        ));
    }
    out.sort_by(|(a, x), (b, y)| b.cmp(a).then_with(|| x.id.cmp(&y.id)));
    out.into_iter().map(|(_, n)| n).collect()
}

/// The largest first, with bars.
fn ranking(values: &Values, all: impl Fn(&str) -> Vec<Ranked>) -> Vec<Ranking> {
    let mut out = Vec::new();
    for c in values.ranked() {
        let mut top = all(c);
        top.retain(|r| !r.amount.exact.is_zero());
        top.sort_by(|a, b| (b.amount.exact.cmp(&a.amount.exact)).then_with(|| a.name.cmp(&b.name)));
        if top.is_empty() {
            continue;
        }
        let positive = |n: Decimal| {
            if n.is_sign_negative() {
                Decimal::ZERO
            } else {
                n
            }
        };
        let sum = (top.iter()).fold(Decimal::ZERO, |a, r| a + positive(r.amount.exact));
        for r in &mut top {
            let n = positive(r.amount.exact);
            r.width = format!("{:.1}", percent(n, sum));
            r.share = format!("{:.0}%", percent(n, sum));
        }
        let rest = top.split_off(top.len().min(TOP));
        out.push(Ranking {
            currency: c.clone(),
            top,
            rest,
        });
    }
    out
}

fn categories(
    rows: &Rows,
    values: &Values,
    expenses: &TreeNode,
    old: Option<&TreeNode>,
    now: Option<&[TreeNode; 3]>,
) -> Vec<Ranking> {
    let set = rows.book.shared();
    let mut names: Vec<&str> = expenses.children.iter().map(|n| &*n.account).collect();
    let gone = old.iter().flat_map(|o| &o.children).map(|n| &*n.account);
    names.extend(gone.filter(|a| node(expenses, a).is_none()));
    ranking(values, |c| {
        let sum =
            |n: Option<&TreeNode>| n.map_or(Decimal::ZERO, |n| values.of(&n.balance_children, c));
        let one = |account: &&str| {
            let own = node(expenses, account);
            let n = sum(own);
            let change = old.map(|old| {
                let now = now.map_or(n, |now| sum(node(&now[2], account)));
                now - sum(node(old, account))
            });
            let last = rows.book.label(account, rows.w);
            Ranked {
                name: set.style_of("titles", account).unwrap_or(last).to_owned(),
                account: (*account).to_owned(),
                href: rows.href(account),
                note: change
                    .filter(|n| !n.is_zero())
                    .map_or(String::new(), |n| rows.signed(n, c)),
                amount: rows.amount(n, c),
                parts: own.map_or(Vec::new(), |n| values.parts(rows, &n.balance_children, c)),
                width: String::new(),
                share: String::new(),
            }
        };
        names.iter().map(one).collect()
    })
}

#[derive(Default)]
struct Payee {
    count: usize,
    padded: bool,
    last: Option<Date>,
    spent: Balance,
    received: Balance,
}

fn by_payee<'f>(f: &'f Filtered, book: &Book) -> BTreeMap<&'f str, Payee> {
    group_payees(f, book, |_, _| {})
}

fn group_payees<'f>(
    f: &'f Filtered,
    book: &Book,
    mut record: impl FnMut(&'f str, &'f Directive),
) -> BTreeMap<&'f str, Payee> {
    let [.., income, expenses] = book.ledger.options.root_names();
    let mut all: BTreeMap<&str, Payee> = BTreeMap::new();
    for d in f
        .entries
        .iter()
        .filter(|d| f.range.is_none_or(|r| r.begin <= d.date && d.date < r.end))
    {
        let Kind::Transaction {
            payee: Some(payee),
            postings,
            flag,
            ..
        } = &d.kind
        else {
            continue;
        };
        // those Fava opens a period with aren't anyone's
        if payee.trim().is_empty() || *flag == 'S' {
            continue;
        }
        record(payee.trim(), d);
        let p = all.entry(payee.trim()).or_default();
        p.count += 1;
        p.padded |= payee.trim() != payee;
        p.last = Some(d.date);
        sum(
            postings.iter().filter(|p| under(&p.account, expenses)),
            &mut p.spent,
        );
        sum(
            postings.iter().filter(|p| under(&p.account, income)),
            &mut p.received,
        );
    }
    all
}

/// The payees whose names, as written, a filter for a plain name would mix up or miss: those alike but for their
/// letters' case, and those with spaces around them.
fn unlike(all: &BTreeMap<&str, Payee>) -> HashSet<String> {
    let mut seen: HashMap<String, usize> = HashMap::new();
    for name in all.keys() {
        *seen.entry(name.to_lowercase()).or_default() += 1;
    }
    let twice = |name: &&str| seen[&name.to_lowercase()] > 1;
    (all.iter())
        .filter(|(name, p)| p.padded || twice(name))
        .map(|(name, _)| (*name).to_owned())
        .collect()
}

/// The journal of one payee's entries.
fn of_payee(ask: &Ask, payee: &str, unlike: &HashSet<String>) -> Option<String> {
    let quote = ['"', '\''].into_iter().find(|q| !payee.contains(*q))?;
    let mut exact = String::new();
    for c in payee.chars() {
        if c.is_ascii_punctuation() {
            exact.push('\\');
        }
        exact.push(c);
    }
    let own = if unlike.contains(payee) {
        format!("payee:{quote}^\\s*(?-i:{exact})\\s*$")
    } else {
        format!("payee:{quote}^{exact}$")
    };
    let filter = if ask.filter.is_empty() {
        format!("{own}{quote}")
    } else {
        format!("{} {own}{quote}", ask.filter)
    };
    Some(ask.link_at(JOURNAL, &ask.time, &filter, &[]))
}

fn top_payees(
    rows: &Rows,
    values: &Values,
    all: &BTreeMap<&str, Payee>,
    f: &Filtered,
    conversion: &Conversion,
) -> Vec<Ranking> {
    let day = f.price_date();
    let unlike = unlike(all);
    let sums: Vec<(&str, usize, Totals)> = (all.iter())
        .map(|(name, p)| (*name, p.count, conversion.apply(&p.spent, &f.prices, day)))
        .collect();
    let mut out = ranking(values, |c| {
        (sums.iter())
            .map(|(name, count, t)| Ranked {
                name: (*name).to_owned(),
                account: String::new(),
                href: of_payee(rows.ask, name, &unlike),
                note: format!("×{count}"),
                amount: rows.amount(values.of(t, c), c),
                parts: values.parts(rows, t, c),
                width: String::new(),
                share: String::new(),
            })
            .filter(|r| !r.amount.exact.is_sign_negative())
            .collect()
    });
    // the others have a page of their own
    out.iter_mut().for_each(|r| r.rest.clear());
    out
}

fn facts(
    rows: &Rows,
    f: &Filtered,
    conversion: &Conversion,
    points: &[Points],
    [from, to]: [&Totals; 2],
) -> Vec<Fact> {
    let (book, w, ask) = (rows.book, rows.w, rows.ask);
    let day = f.price_date();
    let [.., income, expenses] = book.ledger.options.root_names();
    let Some(range) = f.range else {
        return Vec::new();
    };
    let fact = |name, amounts: Vec<Amount>| Fact {
        name,
        href: None,
        amounts,
        note: String::new(),
    };
    let mut out = Vec::new();
    // the months there have been
    let gone = if range.begin <= ask.today && ask.today < range.end {
        ask.today.month
    } else {
        12
    };
    let mut mean = Vec::new();
    let mut ends: [Vec<(String, Amount)>; 2] = Default::default();
    for p in points {
        let spent = |i: usize| p.rows[i].cells[1].exact;
        let all = (0..p.rows.len()).fold(Decimal::ZERO, |a, i| a + spent(i));
        if !all.is_zero() {
            mean.push(rows.amount(divided(all, gone), &p.currency));
        }
        let used = || (0..p.rows.len()).filter(|i| spent(*i) > Decimal::ZERO);
        // the first of as much
        let most = used().rev().max_by_key(|i| spent(*i));
        let least = used().min_by_key(|i| spent(*i));
        for (end, i) in ends.iter_mut().zip([most, least]) {
            end.extend(i.map(|i| (p.rows[i].name.clone(), rows.amount(spent(i), &p.currency))));
        }
    }
    if !mean.is_empty() {
        out.push(fact(w.a_month_spent, mean));
    }
    // in the first currency: one line each
    for (name, end) in [w.dearest, w.cheapest].into_iter().zip(ends) {
        if let Some((month, amount)) = end.into_iter().next() {
            out.push(Fact {
                href: Some(ask.link_at("/overview/", &month, &ask.filter, &[])),
                note: month,
                ..fact(name, vec![amount])
            });
        }
    }
    for (a, b) in rows
        .whole(from, false)
        .into_iter()
        .zip(rows.whole(to, false))
    {
        if !(a.exact.is_zero() && b.exact.is_zero()) {
            out.push(fact(w.worth_over, vec![a, b]));
        }
    }
    let claims = book.claims();
    let (mut subscribed, mut invested) = (Balance::default(), Balance::default());
    let (mut out_for, mut back) = (Balance::default(), Balance::default());
    for d in &f.entries {
        let Kind::Transaction {
            postings,
            links,
            flag,
            ..
        } = &d.kind
        else {
            continue;
        };
        if d.date < range.begin || d.date >= range.end || *flag == 'S' {
            continue;
        }
        if links.iter().any(|l| l.starts_with("sub-")) || d.meta.get(subs::META).is_some() {
            sum(
                postings.iter().filter(|p| under(&p.account, expenses)),
                &mut subscribed,
            );
        }
        for p in postings {
            let earns = |part: &str| {
                let words = [
                    "interest",
                    "dividend",
                    "dividends",
                    "gains",
                    "investment",
                    "investments",
                ];
                words.iter().any(|x| part.eq_ignore_ascii_case(x))
            };
            if under(&p.account, income) && p.account.split(':').skip(1).any(earns) {
                add_posting(&mut invested, p);
            }
            if claims.iter().any(|c| under(&p.account, c)) {
                let n = p.units.as_ref().and_then(|u| u.number.as_option());
                let paid = n.is_some_and(|n| n.is_sign_negative());
                add_posting(if paid { &mut back } else { &mut out_for }, p);
            }
        }
    }
    let shown = |b: &Balance, turned: bool| -> Vec<Amount> {
        let t = conversion.apply(b, &f.prices, day);
        let all = t.iter().filter(|(_, n)| !n.is_zero());
        all.map(|(c, n)| rows.amount(if turned { -*n } else { *n }, c))
            .collect()
    };
    let mut add = |name, path: &str, amounts: Vec<Amount>| {
        if !amounts.is_empty() {
            out.push(Fact {
                href: Some(ask.link_at(path, "", "", &[])),
                ..fact(name, amounts)
            });
        }
    };
    if pay::any(book) {
        let years = pay::years(book, rows, [w.deducted, w.income_tax, w.net_pay]);
        let own = years
            .into_iter()
            .find(|y| y.year == i32::from(range.begin.year));
        add(w.pay, "/people/", own.map_or(Vec::new(), |y| y.gross));
    }
    add(w.subscriptions, "/planning/", shown(&subscribed, false));
    let mut both = shown(&out_for, false);
    both.extend(shown(&back, true));
    add(w.advanced_back, "/claims/", both);
    let mut one = fact(w.investment_income, shown(&invested, rows.turned(true)));
    if !one.amounts.is_empty() {
        one.href = rows.href(income);
        out.push(one);
    }
    out
}

fn largest(rows: &Rows, values: &Values, f: &Filtered, conversion: &Conversion) -> Vec<Large> {
    let (book, ask) = (rows.book, rows.ask);
    let [.., expenses] = book.ledger.options.root_names();
    let (Some(range), Some(c)) = (f.range, rows.main.first()) else {
        return Vec::new();
    };
    let place: HashMap<*const Directive, usize> = (book.ledger.directives.iter().enumerate())
        .map(|(i, d)| (std::sync::Arc::as_ptr(d), i))
        .collect();
    let mut all: Vec<(Decimal, usize)> = Vec::new();
    for d in f
        .entries
        .iter()
        .filter(|d| range.begin <= d.date && d.date < range.end)
    {
        let Kind::Transaction { postings, .. } = &d.kind else {
            continue;
        };
        let (Some(b), Some(i)) = (
            of(postings, expenses),
            place.get(&std::sync::Arc::as_ptr(d)),
        ) else {
            continue;
        };
        let t = conversion.apply(&b, &f.prices, f.price_date());
        let n = values.of(&t, c);
        if n > Decimal::ZERO {
            all.push((n, *i));
        }
    }
    all.sort_by(|(a, i), (b, j)| b.cmp(a).then(i.cmp(j)));
    (all.into_iter())
        .filter_map(|(n, i)| {
            let d = &book.ledger.directives[i];
            Some(Large {
                date: d.date.to_string(),
                href: ask.link(&entry_path(book.ids[i]?), &[]),
                name: called(d),
                amount: rows.amount(n, c),
            })
        })
        .take(LARGEST)
        .collect()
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
        let all = group_payees(f, book, |name, d| {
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
                    href: of_payee(asked.ask, name, &unlike),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_written_as_ledger_x_does() {
        for (n, text) in [
            ("5", "5.00"),
            ("-12.5", "-12.50"),
            ("0.125", "0.125"),
            ("3.10000", "3.10"),
            ("1.00000000004", "1.00"),
        ] {
            assert_eq!(number_text(Decimal::from_python_str(n).unwrap()), text);
        }
    }
}
