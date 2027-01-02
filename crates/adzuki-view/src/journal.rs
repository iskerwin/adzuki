//! What the entries of a journal come to.

use std::collections::BTreeMap;

use adzuki_core::data::{Amount as Units, Directive, Kind, Maybe, MetaValue, Posting};
use adzuki_core::{Date, Decimal};
use adzuki_engine::Parsed;
use adzuki_report::Filtered;
use adzuki_report::filter::Filters;
use adzuki_report::inventory::{Balance, Conversion, Totals, add_posting};
use adzuki_report::journal::listed;
use adzuki_report::prices::Prices;
use adzuki_report::search::{Names, Search};

use crate::facts::Facts;
use crate::figures::{Amount, Figures};
use crate::icons;
use crate::whole::Whole;

/// Where the entries that sum up the time before and after a period say they are from.
pub const SUMS: [&str; 3] = ["<summarize>", "<transfer_balances>", "<conversions>"];

/// What a transaction is, by the accounts it is between.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    Earned,
    Spent,
    /// Money that comes back to an expense.
    Refunded,
    /// From one of one's own accounts to another.
    Moved,
}

pub fn category(ledger: &Parsed, postings: &[Posting]) -> Option<Category> {
    let [assets, liabilities, _, income, expenses] = ledger.options.root_names();
    let root = |p: &Posting| p.account.split(':').next().unwrap_or("").to_owned();
    let has = |name: &str| postings.iter().any(|p| root(p) == name);
    match (has(income), has(expenses)) {
        (true, false) => Some(Category::Earned),
        // money that comes back to an expense is a refund, not an expense
        (false, true) if refunds(postings, expenses) => Some(Category::Refunded),
        (false, true) => Some(Category::Spent),
        (false, false) => (postings.len() == 2
            && postings
                .iter()
                .all(|p| [assets, liabilities].contains(&&*root(p))))
        .then_some(Category::Moved),
        (true, true) => None,
    }
}

/// Whether every expense of a transaction with an amount goes below zero.
fn refunds(postings: &[Posting], expenses: &str) -> bool {
    let mut of = postings
        .iter()
        .filter(|p| p.account.split(':').next() == Some(expenses))
        .filter_map(|p| p.units.as_ref().and_then(parts))
        .peekable();
    of.peek().is_some() && of.all(|(n, _)| n.is_sign_negative() && !n.is_zero())
}

pub fn parts(a: &Units) -> Option<(Decimal, &str)> {
    match (&a.number, &a.currency) {
        (Maybe::Some(n), Maybe::Some(c)) => Some((*n, c)),
        _ => None,
    }
}

/// What a transaction moved: its postings that add to an account, each converted on its day.
pub fn moved(d: &Directive, f: &Filtered, conversion: &Conversion) -> Totals {
    let mut sum = Totals::default();
    if let Kind::Transaction { postings, .. } = &d.kind {
        for p in postings {
            let mut one = Balance::default();
            add_posting(&mut one, p);
            for (c, n) in conversion.apply(&one, &f.prices, Some(d.date)).iter() {
                if !n.is_sign_negative() {
                    sum.add(c, *n);
                }
            }
        }
    }
    sum
}

/// The entries of a journal, the oldest first. What a search or a day finds (`found`) is what was entered, not what
/// sums up the time before.
pub fn entries<'f>(f: &'f Filtered, found: bool) -> Vec<&'f Directive> {
    listed(f)
        .filter(|d| !found || !SUMS.contains(&&*d.meta.file))
        .filter(|d| !found || f.range.is_none_or(|r| d.date >= r.begin))
        .collect()
}

/// The search typed into the journal, which finds an account by its other names too.
pub fn search(facts: &Facts, whole: &Whole, text: &str, today: Date) -> Search {
    let mut names = Names::new();
    if !text.trim().is_empty() {
        for a in &facts.accounts {
            let parts = a.split(':').skip(1);
            let mut own: Vec<String> = parts
                .filter_map(icons::chinese)
                .map(str::to_owned)
                .collect();
            let above = a.match_indices(':').map(|(i, _)| &a[..i]);
            let titled = above.chain([a.as_str()]);
            own.extend(
                titled.filter_map(|g| Some(whole.settings.style_of("titles", g)?.to_owned())),
            );
            names.insert(a.clone(), own);
        }
        for d in &whole.ledger.directives {
            if let Kind::Open { account, .. } = &d.kind
                && let Some(MetaValue::Str(s)) = d.meta.get("name")
            {
                names.entry(account.clone()).or_default().push(s.clone());
            }
        }
    }
    Search::new(text, today, names)
}

/// The first day of `2026-07`.
pub fn month_of(s: &str) -> Option<Date> {
    let (y, m) = s.split_once('-')?;
    let digits = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_digit());
    (digits(y, 4) && digits(m, 2)).then_some(())?;
    Date::new(y.parse().ok()?, m.parse().ok()?, 1)
}

/// A month's days, each with what was spent and came in, and how much that is beside the month's other days.
pub struct Calendar {
    /// The month shown, `2026-07`.
    pub month: String,
    pub spent: Vec<Amount>,
    pub received: Vec<Amount>,
    pub left: Vec<Amount>,
    /// Always six, from a Monday, so that turning the months moves nothing.
    pub weeks: Vec<Vec<Cell>>,
}

pub enum Cell {
    Day(Day),
    /// A day of the month before or after, only to be seen.
    Other(u8),
}

pub struct Day {
    pub date: Date,
    /// 1 to 3, or 0 for nothing.
    pub spent_level: u8,
    pub received_level: u8,
    pub spent: Vec<Amount>,
    pub received: Vec<Amount>,
    /// How many transactions there are.
    pub count: usize,
}

#[derive(Default)]
struct Flow {
    spent: Totals,
    received: Totals,
    count: usize,
}

/// The month asked for, or this one, or the last there is something in.
pub fn calendar(f: &Figures, of: &Filters, month: &str) -> Calendar {
    let found = of.apply(&f.ledger.directives);
    let found: Vec<&Directive> = (found.iter().map(|d| &**d))
        .filter(|d| matches!(d.kind, Kind::Transaction { .. }))
        .collect();
    let first = month_of(&month).unwrap_or_else(|| {
        // this month, unless it has nothing
        let this = |d: Date| (d.year, d.month) == (f.today.year, f.today.month);
        let has = found.iter().any(|d| this(d.date));
        let last = found.last().filter(|_| !has).map(|d| d.date);
        let of = last.unwrap_or(f.today);
        Date { day: 1, ..of }
    });
    let step = |by: i64| {
        let n = i64::from(first.year) * 12 + i64::from(first.month) - 1 + by;
        Date::new(n.div_euclid(12), n.rem_euclid(12) + 1, 1)
    };
    let next = step(1).unwrap_or(first);
    let days = flows(f, found.iter().filter(|d| d.date >= first && d.date < next));
    let main = (f.facts.operating_currencies.first()).map_or("", String::as_str);
    let most = |of: fn(&Flow) -> &Totals| {
        let all = days.values().map(|d| in_currency(of(d), main));
        all.max().unwrap_or(Decimal::ZERO)
    };
    let (most_spent, most_received) = (most(|f| &f.spent), most(|f| &f.received));
    let shown = |t: &Totals| -> Vec<Amount> {
        let all = t.iter().filter(|(_, n)| !n.is_zero());
        all.map(|(c, n)| f.amount(*n, c)).collect()
    };
    let one = |date: Date| {
        let flow = days.get(&date);
        Day {
            date,
            spent_level: flow.map_or(0, |f| level(&f.spent, main, most_spent)),
            received_level: flow.map_or(0, |f| level(&f.received, main, most_received)),
            spent: flow.map_or_else(Vec::new, |f| shown(&f.spent)),
            received: flow.map_or_else(Vec::new, |f| shown(&f.received)),
            count: flow.map_or(0, |f| f.count),
        }
    };
    let ends =
        |d: &Date| (28..=31).rfind(|n| Date::new(d.year.into(), d.month.into(), *n).is_some());
    let last = step(-1).as_ref().and_then(ends).unwrap_or(31) as u8;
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
    Calendar {
        month: name(first),
        spent: shown(&sums.spent),
        received: shown(&sums.received),
        left: shown(&net),
        weeks,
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
fn flows<'a>(f: &Figures, found: impl Iterator<Item = &'a &'a Directive>) -> BTreeMap<Date, Flow> {
    let main = f.facts.operating_currencies.first();
    let conversion = Conversion::parse(main.map_or("units", String::as_str));
    let prices = Prices::new(f.ledger.directives.iter().map(|d| &**d));
    let [.., income, expenses] = f.ledger.options.root_names();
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
