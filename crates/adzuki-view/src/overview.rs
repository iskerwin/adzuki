//! A month or a year at a glance, what there is to do and to look at, and who was paid (docs/insight.md).

use std::collections::{BTreeMap, HashMap, HashSet};

use adzuki_core::data::{Directive, Kind, Posting};
use adzuki_core::{Date, Decimal};
use adzuki_diag::Lang;
use adzuki_dues::accounts::Standing;
use adzuki_engine::EntryId;
use adzuki_plan::Plans;
use adzuki_plan::subs::{self, Status};
use adzuki_report::inventory::{Balance, Conversion, Totals, add_posting};
use adzuki_report::period::{DateRange, Interval};
use adzuki_report::prices::Prices;
use adzuki_report::tree::{TreeNode, is_under as under};
use adzuki_report::{Filtered, income_statement};

use crate::figures::{Amount, Figures, StatKind, find, main_currencies, node, place};
use crate::period::{neighbor, time_of};
use crate::statement::{Points, Shown};
use crate::whole::{Whole, title};

/// How many of a ranking are shown at once, and of the largest expenses.
const TOP: usize = 8;
const LARGEST: usize = 5;
/// How far back something is worth a look.
const DAYS: i64 = 30;
/// A category's month is more than usual from half as much again on, and this much above it.
const ABOVE: u128 = 300;

/// The ledger in another time, with the page's other filters.
pub type At<'a> = &'a dyn Fn(&str) -> Option<Filtered<'a>>;

/// A ledger with its settings, and who looks at it when.
#[derive(Clone, Copy)]
pub struct Source<'a> {
    pub whole: Whole<'a>,
    /// Which entry each directive is; `None` for one a plugin made.
    pub ids: &'a [Option<EntryId>],
    pub lang: Lang,
    pub today: Date,
}

/// One of a ranking: a category by its account, or a payee.
#[derive(Clone, Debug, PartialEq)]
pub struct Ranked {
    pub name: String,
    /// Empty for a payee.
    pub account: String,
    /// The filter that finds a payee's entries; `None` for a category, or a name no filter can say.
    pub filter: Option<String>,
    pub amount: Amount,
    /// What of it is in other currencies, as booked.
    pub parts: Vec<Amount>,
    /// In percent of the whole.
    pub share: f64,
    /// The change since the period before, unless there is none.
    pub change: Option<Amount>,
    /// How many entries a payee has.
    pub count: usize,
}

/// One currency's ranking: those shown at once, and the others.
#[derive(Clone, Debug, PartialEq)]
pub struct Ranking {
    pub currency: String,
    pub top: Vec<Ranked>,
    pub rest: Vec<Ranked>,
}

/// A headline number as one amount where there are prices.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Headline {
    pub kind: StatKind,
    pub amounts: Vec<Amount>,
    /// Those in other currencies that the first is made of.
    pub parts: Vec<Amount>,
    /// What it holds in currencies it neither shows nor counts in.
    pub besides: Vec<Amount>,
    pub change: Vec<Amount>,
}

/// The period the changes are since.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Since {
    pub name: String,
    /// Only its days up to today's are compared.
    pub same_days: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FactKind {
    MonthSpent,
    Dearest,
    Cheapest,
    /// Two amounts: at the period's start and at its end.
    WorthOver,
    Pay,
    Subscriptions,
    /// What was advanced, then what came back.
    Advanced,
    Investment,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fact {
    pub kind: FactKind,
    pub amounts: Vec<Amount>,
    /// The month it is about, `2026-12`, if it is about one.
    pub month: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Large {
    pub date: Date,
    /// Its place in the ledger.
    pub entry: usize,
    pub name: String,
    pub amount: Amount,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Overview {
    pub range: DateRange,
    pub year: bool,
    pub month: bool,
    /// Whether today is in it.
    pub going: bool,
    /// The currencies with a column, the first leading.
    pub main: Vec<String>,
    pub since: Option<Since>,
    pub stats: Vec<Headline>,
    /// How much of the income is left, in percent.
    pub kept: Option<f64>,
    /// The year's months, or the twelve up to the period's last.
    pub points: Vec<Points>,
    pub categories: Vec<Ranking>,
    pub payees: Vec<Ranking>,
    /// Of a year only, as the largest are.
    pub facts: Vec<Fact>,
    pub largest: Vec<Large>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Todo {
    /// A card's bill that isn't settled.
    Bill {
        account: String,
        title: String,
        standing: Standing,
        due: Date,
        left: Amount,
    },
    /// Planned entries to write.
    Planned(usize),
    /// Accounts to reconcile.
    Reconcile(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeKind {
    Large,
    MaybeTwice,
    AboveUsual,
    NewPrice,
    AfterStop,
}

/// Something worth a look.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    /// What Ledger X's `alerts_confirmed` knows it by.
    pub id: String,
    pub kind: NoticeKind,
    pub name: String,
    /// The category above its usual, and the month it is.
    pub account: String,
    pub month: String,
    /// The places in the ledger of the entries it is about.
    pub entries: Vec<usize>,
    /// How many entries are alike.
    pub times: usize,
    pub usual: Option<Amount>,
    pub amount: Amount,
    /// Whether it was looked at.
    pub fine: bool,
}

/// What there is to do and to look at today, whatever the period.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Waiting {
    pub todo: Vec<Todo>,
    pub notices: Vec<Notice>,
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
    fn together(&self, rows: &Figures, mut s: Headline) -> Headline {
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
            s.change = shown(rows.whole(&apart(&change), false));
        }
        s
    }

    /// The amounts in it that are in other currencies.
    fn parts(&self, rows: &Figures, t: &Totals, c: &str) -> Vec<Amount> {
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

fn is_whole(r: DateRange, i: Interval) -> bool {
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

/// The overview of the period `f` was chosen by; `None` when it names none, or there is no currency to say it in.
/// `months` is how the chart's amounts are converted.
pub fn overview<'a>(
    source: &Source<'a>,
    f: &Filtered,
    [conversion, months]: [&Conversion; 2],
    time: &str,
    at: At<'a>,
) -> Option<Overview> {
    let Source { whole, today, .. } = *source;
    let facts = whole.facts;
    let range = f.range?;
    let year = is_whole(range, Interval::Year);
    let going = range.begin <= today && today < range.end;
    let [income, net, expenses] = income_statement(f, conversion);
    let roots = [income, expenses];
    let before = range.begin.add_days(-1).unwrap_or(range.begin);
    let last = range.end_inclusive();
    let (from, to) = match at("") {
        Some(all) => [before, last]
            .map(|day| worth(&whole, conversion, &f.prices, day, &all))
            .into(),
        None => Default::default(),
    };
    // what is owned counts too, and a month without anything has its zeros
    let used = main_currencies(facts, &roots);
    let own = facts.operating_currencies.iter().enumerate();
    let mut main: Vec<String> = own
        .filter(|(i, c)| *i == 0 || used.contains(c) || find(&to, c).is_some_and(|n| !n.is_zero()))
        .map(|(_, c)| c.clone())
        .collect();
    if main.is_empty() {
        main = used;
    }
    if main.is_empty() {
        main.push(to.iter().next()?.0.to_owned());
    }
    let rows = &Figures {
        main: &main,
        end: Some(range.end),
        sorted: true,
        ..source.figures()
    };
    let [income, expenses] = &roots;

    // a year that goes on, beside the same days of the one before
    let same_days = year && going;
    let past = if same_days {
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
    let past = past.and_then(|(name, time)| Some((name, at(&time)?)));
    let old = past.as_ref().map(|(_, f)| income_statement(f, conversion));
    let until = same_days.then(|| at(&format!("{:04}-01-01 - {today}", today.year)));
    let now = until.flatten().map(|f| income_statement(&f, conversion));
    let values = Values::new(&main, f);
    // the figures are of the whole period, their change of the days there are to compare
    let stat = |kind, n: &TreeNode, i: usize| {
        let mut s = rows.stat(kind, n, old.as_ref().map(|o| &o[i]));
        if let (Some(now), Some(old)) = (&now, &old) {
            s.change = rows.stat(kind, &now[i], Some(&old[i])).change;
        }
        Headline {
            kind,
            amounts: s.amounts,
            parts: Vec::new(),
            besides: s.besides,
            change: s.change,
        }
    };
    let mut kept = None;
    if values.ranked().count() == 1 {
        let [i, n] = [income, &net].map(|x| values.of(&x.balance_children, &main[0]));
        if i.is_sign_negative() && !i.is_zero() {
            kept = Some(percent(n, i));
        }
    }
    let mut change = to.clone();
    for (c, n) in from.iter() {
        change.add(c, -*n);
    }
    let owned = rows.of_totals(StatKind::Worth, &to, false);
    let stats = [
        stat(StatKind::Expenses, expenses, 2),
        stat(StatKind::Income, income, 0),
        stat(StatKind::Net, &net, 1),
        Headline {
            kind: StatKind::Worth,
            amounts: owned.amounts,
            parts: Vec::new(),
            besides: owned.besides,
            change: if past.is_some() && !year {
                rows.whole(&change, false)
            } else {
                Vec::new()
            },
        },
    ];

    let first = if year {
        range.begin
    } else {
        month(last, -11).unwrap_or(range.begin)
    };
    let end = month(last, 1).and_then(|d| d.add_days(-1)).unwrap_or(last);
    let points = at(&format!("{first} - {end}")).map_or_else(Vec::new, |f| {
        let [income, _, expenses] = income_statement(&f, conversion);
        let shown = Shown {
            conversion: months.clone(),
            interval: Interval::Month,
        };
        rows.flow(&f, &shown, &income, &expenses)
    });
    let who = by_payee(f, &whole, |_, _| {});
    Some(Overview {
        range,
        year,
        month: is_whole(range, Interval::Month),
        going,
        since: past.as_ref().map(|(name, _)| Since {
            name: name.clone(),
            same_days,
        }),
        stats: stats.map(|s| values.together(rows, s)).into(),
        kept,
        categories: categories(
            source,
            rows,
            &values,
            expenses,
            old.as_ref().map(|o| &o[2]),
            now.as_ref(),
        ),
        payees: top_payees(rows, &values, &who, f, conversion),
        facts: if year {
            facts_of(source, rows, f, conversion, &points, [&from, &to])
        } else {
            Vec::new()
        },
        largest: if year {
            largest(source, rows, &values, f, conversion)
        } else {
            Vec::new()
        },
        points,
        main: main.clone(),
    })
}

impl<'a> Source<'a> {
    fn figures(&self) -> Figures<'a> {
        Figures {
            ledger: self.whole.ledger,
            facts: self.whole.facts,
            lang: self.lang,
            today: self.today,
            end: None,
            main: &[],
            sorted: false,
        }
    }

    /// What there is to do and to look at today.
    pub fn waiting(&self) -> Waiting {
        let plans = self.whole.plans();
        let set = self.whole.settings.get("alerts_confirmed").as_array();
        let fine: Vec<&str> = (set.into_iter().flatten())
            .filter_map(|v| v.as_str())
            .collect();
        let mut notices = notices(self, &plans);
        for n in &mut notices {
            n.fine = fine.contains(&&*n.id);
        }
        Waiting {
            todo: todo(self, &plans),
            notices,
        }
    }
}

fn todo(source: &Source, plans: &Plans) -> Vec<Todo> {
    let (whole, today) = (source.whole, source.today);
    let mut out = Vec::new();
    for c in whole.cards(today) {
        let standing = c.standing(today);
        if standing != Standing::Settled {
            out.push(Todo::Bill {
                title: title(whole.ledger, &c.account),
                standing,
                due: c.due,
                left: source.figures().amount(c.left(), &c.currency),
                account: c.account,
            });
        }
    }
    let (due, checks) = (whole.due(plans, today), whole.checks(today).len());
    out.extend((due > 0).then_some(Todo::Planned(due)));
    out.extend((checks > 0).then_some(Todo::Reconcile(checks)));
    out
}

/// What is owned less what is owed at the end of a day, without the accounts Ledger X's settings leave out of it.
fn worth(
    whole: &Whole,
    conversion: &Conversion,
    prices: &Prices,
    day: Date,
    all: &Filtered,
) -> Totals {
    let [assets, liabilities, ..] = whole.ledger.options.root_names();
    let out = whole.settings.get("networth_exclude").as_array();
    let out: Vec<&str> = (out.into_iter().flatten())
        .filter_map(|v| v.as_str())
        .collect();
    let mut b = Balance::default();
    for d in all.entries.iter().take_while(|d| d.date <= day) {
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

pub fn called(d: &Directive) -> String {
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
fn notices(source: &Source, plans: &Plans) -> Vec<Notice> {
    let Source {
        whole, ids, today, ..
    } = *source;
    let (ledger, facts) = (whole.ledger, whole.facts);
    let rows = source.figures();
    let entries = &ledger.directives;
    let since = today.add_days(-DAYS).unwrap_or(today);
    let [.., expenses] = ledger.options.root_names();
    let main = facts.operating_currencies.first();
    let prices = Prices::new(entries.iter().map(|d| &**d));
    let in_main = Conversion::parse(main.map_or("units", String::as_str));
    // what is spent, at the day's price in the first operating currency
    let spent = |ps: &[Posting], day: Date| {
        let t = in_main.apply(&of(ps, expenses)?, &prices, Some(day));
        Some(main.map_or(Decimal::ZERO, |c| find(&t, c).unwrap_or(Decimal::ZERO)))
    };
    let made = |kind, id: String, name: String, amount| Notice {
        id,
        kind,
        name,
        account: String::new(),
        month: String::new(),
        entries: Vec::new(),
        times: 1,
        usual: None,
        amount,
        fine: false,
    };
    let mut out: Vec<(Date, Notice)> = Vec::new();
    let mut alike: Vec<(String, Vec<usize>)> = Vec::new();
    let mut place: HashMap<String, usize> = HashMap::new();
    let large = whole.large();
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
        if d.date < since || ids[i].is_none() {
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
                    entries: vec![i],
                    ..made(
                        NoticeKind::Large,
                        format!("large|{}", likeness(d)),
                        called(d),
                        rows.amount(n, c),
                    )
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
                times: all.len(),
                entries: all.iter().copied().filter(|i| ids[*i].is_some()).collect(),
                ..made(
                    NoticeKind::MaybeTwice,
                    format!("dup|{like}"),
                    called(d),
                    rows.amount(n, &c),
                )
            },
        ));
    }
    let number = |n: u128| Decimal::new(false, n, 0);
    let six = number(6);
    if let (true, Some(c)) = (whole.settings.there(), main) {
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
            let mean = rows.amount(divided(all, 6), c);
            out.push((
                today,
                Notice {
                    account: group.clone(),
                    usual: Some(mean),
                    month: day.clone(),
                    ..made(
                        NoticeKind::AboveUsual,
                        format!("cat|{day}|{group}"),
                        facts.label(group, source.lang).to_owned(),
                        rows.amount(*now, c),
                    )
                },
            ));
        }
    }
    for r in &plans.rules {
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
        let (kind, what, i) = if s.status == Status::Active {
            let Some(&i) = own.next() else { continue };
            let Some((n, other)) = paid(i) else { continue };
            let off = (n - s.number).abs();
            let far = s.number * Decimal::new(false, if other { 5 } else { 1 }, -2);
            let least = Decimal::new(false, 1, -2);
            if r.varies || entries[i].date < s.since || off <= far.max(least) {
                continue;
            }
            ("priceChanged", NoticeKind::NewPrice, i)
        } else {
            let late = own.find(|i| entries[**i].date > s.state_since);
            let Some(&i) = late else { continue };
            ("chargedWhileInactive", NoticeKind::AfterStop, i)
        };
        let day = entries[i].date;
        let Some((n, c)) = subs::paid(&entries[i], s, expenses) else {
            continue;
        };
        if day < since || day > today {
            continue;
        }
        let was = rows.amount(s.number, &s.currency);
        out.push((
            day,
            Notice {
                entries: vec![i].into_iter().filter(|i| ids[*i].is_some()).collect(),
                usual: (s.status == Status::Active).then_some(was),
                ..made(
                    what,
                    format!("sub|{}|{kind}|{day}", r.name),
                    r.name.clone(),
                    rows.amount(n, c),
                )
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
            r.share = percent(positive(r.amount.exact), sum);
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
    source: &Source,
    rows: &Figures,
    values: &Values,
    expenses: &TreeNode,
    old: Option<&TreeNode>,
    now: Option<&[TreeNode; 3]>,
) -> Vec<Ranking> {
    let (set, facts) = (source.whole.settings, source.whole.facts);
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
            let last = facts.label(account, rows.lang);
            Ranked {
                name: set.style_of("titles", account).unwrap_or(last).to_owned(),
                account: (*account).to_owned(),
                filter: None,
                change: (change.filter(|n| !n.is_zero())).map(|n| rows.amount(n, c)),
                count: 0,
                amount: rows.amount(n, c),
                parts: own.map_or(Vec::new(), |n| values.parts(rows, &n.balance_children, c)),
                share: 0.0,
            }
        };
        names.iter().map(one).collect()
    })
}

#[derive(Default)]
pub struct Payee {
    pub count: usize,
    padded: bool,
    pub last: Option<Date>,
    pub spent: Balance,
    pub received: Balance,
}

/// Who was paid in the period; `record` is told of each entry.
pub fn by_payee<'f>(
    f: &'f Filtered,
    whole: &Whole,
    mut record: impl FnMut(&'f str, &'f Directive),
) -> BTreeMap<&'f str, Payee> {
    let [.., income, expenses] = whole.ledger.options.root_names();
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
pub fn unlike(all: &BTreeMap<&str, Payee>) -> HashSet<String> {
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

/// The filter that finds one payee's entries; `None` when its name has both kinds of quotes.
pub fn payee_filter(payee: &str, unlike: &HashSet<String>) -> Option<String> {
    let quote = ['"', '\''].into_iter().find(|q| !payee.contains(*q))?;
    let mut exact = String::new();
    for c in payee.chars() {
        if c.is_ascii_punctuation() {
            exact.push('\\');
        }
        exact.push(c);
    }
    Some(if unlike.contains(payee) {
        format!("payee:{quote}^\\s*(?-i:{exact})\\s*${quote}")
    } else {
        format!("payee:{quote}^{exact}${quote}")
    })
}

fn top_payees(
    rows: &Figures,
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
                filter: payee_filter(name, &unlike),
                change: None,
                count: *count,
                amount: rows.amount(values.of(t, c), c),
                parts: values.parts(rows, t, c),
                share: 0.0,
            })
            .filter(|r| !r.amount.exact.is_sign_negative())
            .collect()
    });
    // the others have a page of their own
    out.iter_mut().for_each(|r| r.rest.clear());
    out
}

fn facts_of(
    source: &Source,
    rows: &Figures,
    f: &Filtered,
    conversion: &Conversion,
    points: &[Points],
    [from, to]: [&Totals; 2],
) -> Vec<Fact> {
    let (whole, today) = (source.whole, source.today);
    let day = f.price_date();
    let [.., income, expenses] = whole.ledger.options.root_names();
    let Some(range) = f.range else {
        return Vec::new();
    };
    let fact = |kind, amounts: Vec<Amount>| Fact {
        kind,
        amounts,
        month: String::new(),
    };
    let mut out = Vec::new();
    // the months there have been
    let gone = if range.begin <= today && today < range.end {
        today.month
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
            end.extend(i.map(|i| {
                (
                    time_of(p.rows[i].range, p.interval),
                    rows.amount(spent(i), &p.currency),
                )
            }));
        }
    }
    if !mean.is_empty() {
        out.push(fact(FactKind::MonthSpent, mean));
    }
    // in the first currency: one line each
    for (name, end) in [FactKind::Dearest, FactKind::Cheapest]
        .into_iter()
        .zip(ends)
    {
        if let Some((month, amount)) = end.into_iter().next() {
            out.push(Fact {
                month,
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
            out.push(fact(FactKind::WorthOver, vec![a, b]));
        }
    }
    let claims = whole.claims();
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
    let mut add = |kind, amounts: Vec<Amount>| {
        if !amounts.is_empty() {
            out.push(fact(kind, amounts));
        }
    };
    if whole.pays() {
        let paid = whole.paid();
        let own = paid.get(&i32::from(range.begin.year));
        let gross = own.map(|y| y.gross()).unwrap_or_default();
        let some = gross.iter().filter(|(_, n)| !n.is_zero());
        add(
            FactKind::Pay,
            some.map(|(c, n)| rows.amount(*n, c)).collect(),
        );
    }
    add(FactKind::Subscriptions, shown(&subscribed, false));
    let mut both = shown(&out_for, false);
    both.extend(shown(&back, true));
    add(FactKind::Advanced, both);
    add(FactKind::Investment, shown(&invested, rows.turned(true)));
    out
}

fn largest(
    source: &Source,
    rows: &Figures,
    values: &Values,
    f: &Filtered,
    conversion: &Conversion,
) -> Vec<Large> {
    let (ledger, ids) = (source.whole.ledger, source.ids);
    let [.., expenses] = ledger.options.root_names();
    let (Some(range), Some(c)) = (f.range, rows.main.first()) else {
        return Vec::new();
    };
    let place: HashMap<*const Directive, usize> = (ledger.directives.iter().enumerate())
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
            let d = &ledger.directives[i];
            ids[i]?;
            Some(Large {
                date: d.date,
                entry: i,
                name: called(d),
                amount: rows.amount(n, c),
            })
        })
        .take(LARGEST)
        .collect()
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
