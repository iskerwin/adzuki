//! The journal's search box, what is kept and offered beside it, and its calendar (docs/search.md).

use std::collections::{BTreeMap, BTreeSet};

use adzuki_core::data::{Directive, Kind, MetaValue};
use adzuki_core::{Date, Decimal};
use adzuki_report::filter::Filters;
use adzuki_report::inventory::{Balance, Conversion, Totals, add_posting};
use adzuki_report::prices::Prices;
use adzuki_report::search::{Names, Search, toggled, words};

use crate::book::Book;
use crate::icons;
use crate::page::{Amount, Ask, JOURNAL, Rows};
use crate::words::Words;

/// What a single expense has to come to for Ledger X to call it large, unless the settings say.
const LARGE: u128 = 2000;

/// What makes a single expense a large one; none is without Ledger X's settings, or with a zero in them.
pub fn large(book: &Book) -> Option<Decimal> {
    let set = book.shared();
    let n = match set.get("large_expense") {
        v if v.is_null() => set.there().then(|| Decimal::new(false, LARGE, 0)),
        v => Decimal::from_literal(&v.to_string()),
    };
    n.filter(|n| !n.is_zero())
}

/// The search typed into the journal, which finds an account by its other names too.
pub fn search(book: &Book, text: &str, today: Date) -> Search {
    let mut names = Names::new();
    if !text.trim().is_empty() {
        let set = book.shared();
        for a in &book.accounts {
            let parts = a.split(':').skip(1);
            let mut own: Vec<String> = parts
                .filter_map(icons::chinese)
                .map(str::to_owned)
                .collect();
            let above = a.match_indices(':').map(|(i, _)| &a[..i]);
            let titled = above.chain([a.as_str()]);
            own.extend(titled.filter_map(|g| Some(set.style_of("titles", g)?.to_owned())));
            names.insert(a.clone(), own);
        }
        for d in &book.ledger.directives {
            if let Kind::Open { account, .. } = &d.kind
                && let Some(MetaValue::Str(s)) = d.meta.get("name")
            {
                names.entry(account.clone()).or_default().push(s.clone());
            }
        }
    }
    Search::new(text, today, names)
}

pub struct Chip {
    pub name: String,
    pub href: String,
    pub on: bool,
}

pub struct Kept {
    pub name: String,
    pub query: String,
}

pub struct Finding {
    pub text: String,
    /// What the box's form keeps.
    pub hidden: Vec<(&'static str, String)>,
    pub kept: Vec<Kept>,
    pub kept_chips: Vec<Chip>,
    pub chips: Vec<Chip>,
    /// Whether what is searched for could be kept.
    pub new: bool,
    /// Opens the calendar, or closes it.
    pub turn: String,
    pub calendar: Option<Calendar>,
}

impl Finding {
    pub fn read(book: &Book, w: &Words, ask: &Ask, of: Option<&Filters>) -> Self {
        let set = book.shared();
        let order = ("order", ask.order());
        let to = |search: &str| {
            let own = [("search", search), ("month", &*ask.month), order];
            ask.link(JOURNAL, &own)
        };
        let text = ask.search.trim();
        let typed = words(text);
        let chip = |name: &str, word: &str| Chip {
            name: name.to_owned(),
            href: to(&toggled(text, word)),
            on: typed.iter().any(|t| t == word),
        };
        let kept = set.get("searches").as_array().into_iter().flatten();
        let kept: Vec<Kept> = kept
            .filter_map(|s| {
                let at = |k: &str| s[k].as_str().map(str::to_owned);
                Some(Kept {
                    name: at("name")?,
                    query: at("query").filter(|q| !q.trim().is_empty())?,
                })
            })
            .collect();
        let kept_chips = kept.iter().map(|k| {
            let on = k.query.trim() == text;
            Chip {
                name: k.name.clone(),
                href: to(if on { "" } else { &k.query }),
                on,
            }
        });
        let mut used = BTreeSet::new();
        let mut pending = false;
        for d in &book.ledger.directives {
            if let Kind::Transaction { flag, tags, .. } = &d.kind {
                pending |= *flag == '!';
                used.extend(tags.iter().map(String::as_str));
            }
        }
        let mut chips = vec![chip(w.this_month, w.this_month_word)];
        if let Some(n) = large(book).filter(|_| !crate::money::veiled()) {
            chips.push(chip(w.large, &format!(">{}", n.to_fixed())));
        }
        if pending {
            chips.push(chip(w.pending, "!"));
        }
        if let Some(a) = book.claims().first() {
            chips.push(chip(w.claims, &format!("account:{a}")));
        }
        for t in ["refund", "transfer", "fx", "reimbursed"] {
            if used.contains(t) {
                let t = format!("#{t}");
                chips.push(chip(&t, &t));
            }
        }
        // one kept under a usual one's name takes its place
        chips.retain(|c| !kept.iter().any(|k| k.name == c.name));
        let time = ask.time_beside_calendar();
        let open = !ask.month.is_empty();
        let month = if open { "" } else { "latest" };
        let mut hidden = ask.params();
        hidden.push(order_of(ask));
        if open {
            // what is found may be of other months, and not of the day chosen
            hidden.push(("month", "latest".to_owned()));
            for (k, v) in &mut hidden {
                if *k == "time" {
                    time.clone_into(v);
                }
            }
        }
        hidden.retain(|(_, v)| !v.is_empty());
        Self {
            hidden,
            kept_chips: kept_chips.collect(),
            chips,
            new: !text.is_empty() && !kept.iter().any(|k| k.query.trim() == text),
            kept,
            turn: ask.link_at(
                JOURNAL,
                if open { time } else { &ask.time },
                &ask.filter,
                &[("month", month), order],
            ),
            calendar: of
                .filter(|_| open)
                .map(|of| Calendar::read(book, w, ask, of)),
            text: ask.search.clone(),
        }
    }
}

fn order_of(ask: &Ask) -> (&'static str, String) {
    ("order", ask.order().to_owned())
}

impl Ask {
    /// The time asked for, unless it is a day: with the calendar open, that is one chosen on it.
    fn time_beside_calendar(&self) -> &str {
        if day(&self.time).is_some() {
            ""
        } else {
            &self.time
        }
    }
}

fn day(s: &str) -> Option<Date> {
    let (month, d) = s.rsplit_once('-')?;
    let first = month_of(month)?;
    let d = (d.len() == 2).then(|| d.parse().ok()).flatten()?;
    Date::new(first.year.into(), first.month.into(), d)
}

/// The first day of `2026-07`.
fn month_of(s: &str) -> Option<Date> {
    let (y, m) = s.split_once('-')?;
    let digits = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_digit());
    (digits(y, 4) && digits(m, 2)).then_some(())?;
    Date::new(y.parse().ok()?, m.parse().ok()?, 1)
}

/// A month's days, each with whether money was spent and came in, and how much beside the month's other days.
pub struct Calendar {
    pub title: String,
    pub before: [String; 2],
    pub after: [String; 2],
    /// Spent, received, and the difference.
    pub sums: Vec<(&'static str, Vec<Amount>)>,
    pub weekdays: Vec<&'static str>,
    /// Always six, so that turning the months moves nothing.
    pub weeks: Vec<Vec<Cell>>,
}

pub enum Cell {
    Day(Day),
    /// A day of the month before or after, only to be seen.
    Other(u8),
}

pub struct Day {
    pub number: u8,
    pub date: String,
    /// The journal of this day, or without it when it is the one shown.
    pub href: Option<String>,
    /// 1 to 3, or 0 for nothing.
    pub spent: u8,
    pub received: u8,
    pub today: bool,
    pub chosen: bool,
    pub says: String,
}

#[derive(Default)]
struct Flow {
    spent: Totals,
    received: Totals,
    count: usize,
}

impl Calendar {
    fn read(book: &Book, w: &Words, ask: &Ask, of: &Filters) -> Self {
        let found = of.apply(&book.ledger.directives);
        let found: Vec<&Directive> = (found.iter().map(|d| &**d))
            .filter(|d| matches!(d.kind, Kind::Transaction { .. }))
            .collect();
        let first = month_of(&ask.month).unwrap_or_else(|| {
            // this month, unless it has nothing
            let this = |d: Date| (d.year, d.month) == (ask.today.year, ask.today.month);
            let has = found.iter().any(|d| this(d.date));
            let last = found.last().filter(|_| !has).map(|d| d.date);
            let of = last.unwrap_or(ask.today);
            Date { day: 1, ..of }
        });
        let month = |by: i64| {
            let n = i64::from(first.year) * 12 + i64::from(first.month) - 1 + by;
            Date::new(n.div_euclid(12), n.rem_euclid(12) + 1, 1)
        };
        let order = ("order", ask.order());
        let to = |by: i64| {
            let m = month(by).map_or(String::new(), name);
            let time = ask.time_beside_calendar();
            ask.link_at(JOURNAL, time, &ask.filter, &[("month", &m), order])
        };
        let next = month(1).unwrap_or(first);
        let days = flows(
            book,
            found.iter().filter(|d| d.date >= first && d.date < next),
        );
        let main = book.operating_currencies.first().map_or("", String::as_str);
        let most = |f: fn(&Flow) -> &Totals| {
            let all = days.values().map(|d| in_currency(f(d), main));
            all.max().unwrap_or(Decimal::ZERO)
        };
        let (most_spent, most_received) = (most(|f| &f.spent), most(|f| &f.received));
        let rows = Rows::plain(book, w, ask);
        let shown = |t: &Totals| -> Vec<Amount> {
            let all = t.iter().filter(|(_, n)| !n.is_zero());
            all.map(|(c, n)| rows.named(*n, c)).collect()
        };
        let text = |t: &Totals| {
            let all = shown(t);
            let all = all.iter().map(|a| format!("{} {}", a.text, a.currency));
            all.collect::<Vec<_>>().join(", ")
        };
        let this = name(first);
        let one = |date: Date| {
            let flow = days.get(&date);
            let iso = date.to_string();
            let chosen = ask.time == iso;
            let time = if chosen { "" } else { &*iso };
            let own = [("month", &*this), order];
            let mut says = Vec::new();
            if let Some(f) = flow {
                for (name, t) in [(w.expenses, &f.spent), (w.income, &f.received)] {
                    let t = text(t);
                    if !t.is_empty() {
                        says.push(format!("{name} {t}"));
                    }
                }
                if says.is_empty() {
                    says.push(format!("{} {}", w.transactions, f.count));
                }
            }
            Day {
                number: date.day,
                href: (flow.is_some() || chosen)
                    .then(|| ask.link_at(JOURNAL, time, &ask.filter, &own)),
                spent: flow.map_or(0, |f| level(&f.spent, main, most_spent)),
                received: flow.map_or(0, |f| level(&f.received, main, most_received)),
                today: date == ask.today,
                chosen,
                says: says.join(", "),
                date: iso,
            }
        };
        let ends =
            |d: &Date| (28..=31).rfind(|n| Date::new(d.year.into(), d.month.into(), *n).is_some());
        let last = month(-1).as_ref().and_then(ends).unwrap_or(31) as u8;
        let before = first.weekday() as u8;
        let mut cells: Vec<Cell> = (0..before)
            .map(|i| Cell::Other(last + 1 + i - before))
            .collect();
        let dates = std::iter::successors(Some(first), |d| d.next_day());
        cells.extend(dates.take_while(|d| *d < next).map(|d| Cell::Day(one(d))));
        cells.extend((1..).map(Cell::Other).take(42 - cells.len()));
        let mut weeks = Vec::new();
        while !cells.is_empty() {
            weeks.push(cells.drain(..7).collect());
        }
        let mut sums = Flow::default();
        let mut net = Totals::default();
        for f in days.values() {
            for (c, n) in f.spent.iter() {
                sums.spent.add(c, *n);
                net.add(c, -*n);
            }
            for (c, n) in f.received.iter() {
                sums.received.add(c, *n);
                net.add(c, *n);
            }
        }
        Self {
            before: [to(-12), to(-1)],
            after: [to(1), to(12)],
            sums: vec![
                (w.expenses, shown(&sums.spent)),
                (w.income, shown(&sums.received)),
                (w.left_over, shown(&net)),
            ],
            weekdays: w.weekdays.split(' ').collect(),
            weeks,
            title: this,
        }
    }
}

fn name(d: Date) -> String {
    d.to_string()[..7].to_owned()
}

fn in_currency(t: &Totals, currency: &str) -> Decimal {
    let own = t.iter().find(|(c, _)| *c == currency);
    own.map_or(Decimal::ZERO, |(_, n)| *n)
}

/// How large a day's money is beside the month's most. What has no price in the main currency is just there.
fn level(t: &Totals, main: &str, most: Decimal) -> u8 {
    let n = in_currency(t, main);
    let thousandths = |n: Decimal, k: u128| n * Decimal::new(false, k, 0);
    if n <= Decimal::ZERO {
        return u8::from(t.iter().any(|(_, n)| *n > Decimal::ZERO));
    }
    match () {
        // a third and two thirds of the way up, on a scale that lifts what is small
        () if thousandths(n, 1000) <= thousandths(most, 208) => 1,
        () if thousandths(n, 1000) <= thousandths(most, 560) => 2,
        () => 3,
    }
}

/// What was spent and received each day, in the first operating currency where there is a price. A transaction with an
/// expense is spending (a refund lowers it), else one with income is income; any other is neither.
fn flows<'a>(book: &Book, found: impl Iterator<Item = &'a &'a Directive>) -> BTreeMap<Date, Flow> {
    let main = book.operating_currencies.first();
    let conversion = Conversion::parse(main.map_or("units", String::as_str));
    let prices = Prices::new(book.ledger.directives.iter().map(|d| &**d));
    let [.., income, expenses] = book.ledger.options.root_names();
    let under = |a: &str, root: &str| {
        a.strip_prefix(root)
            .is_some_and(|r| r.is_empty() || r.starts_with(':'))
    };
    let mut days: BTreeMap<Date, Flow> = BTreeMap::new();
    for d in found {
        let Kind::Transaction { postings, .. } = &d.kind else {
            continue;
        };
        let flow = days.entry(d.date).or_default();
        flow.count += 1;
        let of = |root: &str| {
            let mut b = Balance::default();
            let all = postings.iter().filter(|p| under(&p.account, root));
            all.map(|p| add_posting(&mut b, p))
                .count()
                .gt(&0)
                .then_some(b)
        };
        let (b, into, spent) = match (of(expenses), of(income)) {
            (Some(b), _) => (b, &mut flow.spent, true),
            (None, Some(b)) => (b, &mut flow.received, false),
            (None, None) => continue,
        };
        for (c, n) in conversion.apply(&b, &prices, Some(d.date)).iter() {
            into.add(c, if spent { *n } else { -*n });
        }
    }
    days
}
