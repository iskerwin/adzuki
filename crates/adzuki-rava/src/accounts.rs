//! Accounts (docs/accounts.md): opened, changed, closed; cards' bills and what is paid on them; balances checked
//! against the bank's; and prices written by hand or asked for.

use std::collections::{BTreeMap, HashMap, HashSet};

use adzuki_core::data::{Directive, Kind, MetaValue, PostingCost};
use adzuki_core::{Date, Decimal, FileId};
use adzuki_dues::accounts::{self as terms, Card, Check, Standing};
use adzuki_edit::intent::{self, NewPosting, NewTxn, quoted};
use adzuki_edit::{TextEdit, apply, marks};
use adzuki_engine::Parsed;
use adzuki_syntax::{parse, parse_date};
use askama::Template;
use serde_json::{Value, json};

use crate::book::Book;
use crate::edit::{Desk, Done, No, entry_source, no_line, short, source, style, text, was};
use crate::money::veiled;
use crate::page::{Amount, Ask, Rows, Shell, html};
use crate::shared::COLORS;
use crate::words::Words;
use crate::{Response, icons, quick};

/// The booking methods to choose from; an account with another keeps it.
const BOOKINGS: [&str; 5] = ["STRICT", "FIFO", "LIFO", "HIFO", "NONE"];

fn under(account: &str, root: &str) -> bool {
    (account.strip_prefix(root)).is_some_and(|r| r.is_empty() || r.starts_with(':'))
}

fn zero() -> Decimal {
    Decimal::new(false, 0, 0)
}

/// What was typed for an amount, which may be a sum; `None` for anything else.
pub fn typed(book: &Book, text: &str, currency: &str) -> Option<Decimal> {
    let text = quick::ungrouped(text.trim())?.replace('\u{2212}', "-");
    let (minus, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, &*text),
    };
    let n = match Decimal::from_literal(digits) {
        Some(n) => n,
        None => Decimal::from_literal(&quick::sum(book, digits, currency)?)?,
    };
    Some(if minus { -n } else { n })
}

fn above_zero(book: &Book, text: &str, currency: &str) -> Option<Decimal> {
    typed(book, text, currency).filter(|n| !n.is_zero() && !n.is_sign_negative())
}

/// The value of an `open` as the form has it.
fn said(v: Option<&MetaValue>) -> String {
    match v {
        Some(MetaValue::Str(s) | MetaValue::Account(s)) => s.clone(),
        Some(MetaValue::Number(n)) => n.to_fixed(),
        Some(MetaValue::Amount(a)) => match (a.number.as_option(), a.currency.as_option()) {
            (Some(n), Some(c)) => format!("{} {c}", n.to_fixed()),
            _ => String::new(),
        },
        Some(MetaValue::Bool(b)) => if *b { "1" } else { "" }.to_owned(),
        _ => String::new(),
    }
}

/// What the form of an account has.
#[derive(Default)]
pub struct Form {
    /// The entry that opens it; none for a new one.
    pub id: String,
    pub was: String,
    pub account: String,
    pub date: String,
    pub name: String,
    pub currencies: String,
    pub booking: String,
    pub bookings: Vec<String>,
    pub statement_day: String,
    pub due_day: String,
    pub limit: String,
    pub overdrawn: bool,
    /// Those of what one has and what one owes.
    pub roots: [String; 2],
    /// What it may have: `asset`, `debt`, `other`, or any for a new one.
    pub kind: &'static str,
}

impl Form {
    fn of(book: &Book, a: &terms::Account) -> Option<Self> {
        let id = book.ids[a.entry]?;
        let [assets, liabilities, ..] = book.ledger.options.root_names();
        let mut bookings: Vec<String> = BOOKINGS.map(str::to_owned).to_vec();
        let booking = a.booking.unwrap_or("").to_owned();
        if !booking.is_empty() && !bookings.contains(&booking) {
            bookings.push(booking.clone());
        }
        let day = |k| {
            a.day(k)
                .map_or_else(|| said(a.meta.get(k)), |d| d.to_string())
        };
        Some(Self {
            id: id.0.to_string(),
            was: was(book, &book.ledger.directives[a.entry]),
            account: a.name.to_owned(),
            date: a.opened.to_string(),
            name: said(a.meta.get(terms::NAME)),
            currencies: a.currencies.join(", "),
            booking,
            bookings,
            statement_day: day(terms::STATEMENT_DAY),
            due_day: day(terms::DUE_DAY),
            limit: said(a.meta.get(terms::LIMIT)),
            overdrawn: a.may_be_overdrawn(),
            roots: roots(book),
            kind: if under(a.name, assets) {
                "asset"
            } else if under(a.name, liabilities) {
                "debt"
            } else {
                "other"
            },
        })
    }

    fn new(book: &Book, today: Date) -> Self {
        Self {
            roots: roots(book),
            date: today.to_string(),
            bookings: BOOKINGS.map(str::to_owned).to_vec(),
            kind: "any",
            ..Self::default()
        }
    }
}

fn roots(book: &Book) -> [String; 2] {
    let [assets, liabilities, ..] = book.ledger.options.root_names();
    [assets.to_owned(), liabilities.to_owned()]
}

/// A card's latest bill as the pages show it.
pub struct Bill {
    pub account: String,
    pub href: String,
    pub title: String,
    pub closed: Date,
    pub due: Date,
    pub guessed: bool,
    pub standing: &'static str,
    pub class: &'static str,
    pub billed: Amount,
    pub left: Amount,
    pub least_left: Amount,
    pub least_guessed: bool,
    pub paid: Amount,
    pub unbilled: Amount,
    pub free: Option<Amount>,
    pub currency: String,
    /// Exactly what is left, to pay.
    pub open: String,
    /// The bank's figures as they were written.
    pub owed: String,
    pub least: String,
    pub settled: bool,
}

/// What an account is called: its `name`, or else its last parts.
pub fn title(book: &Book, account: &str) -> String {
    let named = book.ledger.directives.iter().find_map(|d| match &d.kind {
        Kind::Open { account: a, .. } if a == account => Some(said(d.meta.get(terms::NAME))),
        _ => None,
    });
    let own = || {
        let parts: Vec<&str> = account.split(':').skip(1).collect();
        // the group says little: `Liabilities:CreditCard:Blue` is `Blue`
        let from = usize::from(parts.len() > 1);
        parts[from..].join(" ")
    };
    named.filter(|n| !n.trim().is_empty()).unwrap_or_else(own)
}

pub fn cards(book: &Book, today: Date) -> Vec<Card> {
    let base = book.operating_currencies.first().map(String::as_str);
    let liabilities = book.ledger.options.root_names()[1];
    terms::cards(&book.ledger.directives, liabilities, base, today)
}

pub fn checks(book: &Book, today: Date) -> Vec<Check> {
    let base = book.operating_currencies.first().map(String::as_str);
    let [assets, liabilities, ..] = book.ledger.options.root_names();
    terms::checks(&book.ledger.directives, [assets, liabilities], base, today)
}

pub fn bill(rows: &Rows, c: &Card) -> Bill {
    let (book, w, ask) = (rows.book, rows.w, rows.ask);
    let a = |n| rows.named(n, &c.currency);
    let standing = c.standing(ask.today);
    let written = c.bill.map(|_| (c.billed, c.least_guessed));
    Bill {
        href: ask.to_account(&c.account),
        title: title(book, &c.account),
        closed: c.closed,
        due: c.due,
        guessed: c.due_guessed,
        standing: match standing {
            Standing::Settled => w.bill_settled,
            Standing::LeastPaid => w.bill_least_paid,
            Standing::Due => w.bill_due,
            Standing::Late => w.bill_late,
        },
        class: if standing == Standing::Late {
            "bad"
        } else {
            ""
        },
        billed: a(c.billed),
        left: a(c.left()),
        least_left: a(c.least_left()),
        least_guessed: c.least_guessed,
        paid: a(c.paid),
        unbilled: a(c.unbilled),
        free: c.limit.map(|l| a(l - c.owed)),
        currency: c.currency.clone(),
        open: c.left().to_fixed(),
        owed: written.map_or(String::new(), |(n, _)| n.to_fixed()),
        least: match written {
            Some((_, false)) => c.least.to_fixed(),
            _ => String::new(),
        },
        settled: standing == Standing::Settled,
        account: c.account.clone(),
    }
}

/// What the page of one account has of its own, besides Fava's.
pub struct Own {
    pub form: Option<Form>,
    /// Closed: its day, and the entry that says so.
    pub closed: Option<(Date, String, String)>,
    pub bill: Option<Bill>,
    /// The account the card is mostly paid from.
    pub from: String,
    pub today: Date,
}

impl Own {
    pub fn read(book: &Book, name: &str, w: &Words, ask: &Ask) -> Option<Self> {
        let all = terms::accounts(&book.ledger.directives);
        let used = || book.known.contains(name) && !posted(book, name).is_empty();
        let Some(a) = all.iter().find(|a| a.name == name) else {
            // used, and never opened
            return used().then(|| Self {
                form: Some(Form {
                    account: name.to_owned(),
                    date: posted(book, name),
                    ..Form::new(book, ask.today)
                }),
                closed: None,
                bill: None,
                from: String::new(),
                today: ask.today,
            });
        };
        let rows = Rows::plain(book, w, ask);
        let assets = book.ledger.options.root_names()[0];
        let card = cards(book, ask.today)
            .into_iter()
            .find(|c| c.account == name);
        Some(Self {
            form: Form::of(book, a),
            closed: a.closed.and_then(|(i, day)| {
                let id = book.ids[i]?.0.to_string();
                Some((day, id, was(book, &book.ledger.directives[i])))
            }),
            from: card
                .as_ref()
                .and_then(|_| terms::pays(&book.ledger.directives, name, assets))
                .unwrap_or_default(),
            bill: card.map(|c| bill(&rows, &c)),
            today: ask.today,
        })
    }
}

/// The day of the first posting to an account; empty without any.
fn posted(book: &Book, account: &str) -> String {
    let first = book.ledger.directives.iter().find(|d| match &d.kind {
        Kind::Transaction { postings, .. } => postings.iter().any(|p| p.account == account),
        _ => false,
    });
    first.map_or(String::new(), |d| d.date.to_string())
}

struct Waits {
    check: Check,
    title: String,
    href: String,
    now: Amount,
    then: Amount,
    /// The exact balance, to say it is still the one that was seen.
    exact: String,
    debt: bool,
}

/// A number that is always the same for a name (FNV-1a).
fn number(name: &str) -> usize {
    let mut h = 0x811c_9dc5_u32;
    for b in name.bytes() {
        h = (h ^ u32::from(b)).wrapping_mul(0x0100_0193);
    }
    (h >> 8) as usize
}

struct One {
    account: String,
    /// Its card's, when it is drawn as one: the pattern and the letter on it.
    pattern: usize,
    letter: String,
    title: String,
    href: String,
    holds: Vec<Amount>,
    debt: bool,
    closed: bool,
    /// Open, and nothing in it.
    empty: bool,
    /// It is a card, and its bill if that isn't paid.
    card: bool,
    bill: Option<Owed>,
    /// Its name without its group's.
    short: String,
}

/// A card's bill on the account's own row.
struct Owed {
    standing: &'static str,
    class: &'static str,
    due: Date,
    /// What is left to pay, where the balance beside it is another amount.
    left: Option<Amount>,
}

struct Group {
    /// `Assets:Bank`, or the root.
    id: String,
    name: String,
    icon: &'static str,
    symbol: String,
    color: String,
    styled: bool,
    /// The colour of its cards: its own, or always the same one.
    face: &'static str,
    accounts: Vec<One>,
}

#[derive(Template)]
#[template(path = "accounts.html")]
struct Page<'a> {
    w: &'a Words,
    shell: Shell<'a>,
    icons: &'static str,
    waits: Vec<Waits>,
    groups: Vec<Group>,
    /// Used and never opened, with the first day.
    unopened: Vec<(String, String)>,
    closed: usize,
    empty: usize,
    form: Form,
    symbols: Vec<(&'static str, &'static str)>,
    colors: Vec<&'static str>,
}

pub fn render(book: &Book, w: &Words, shell: Shell, ask: &Ask) -> Response {
    let mut page = Page {
        w,
        shell,
        icons: include_str!("../static/icons.svg"),
        waits: Vec::new(),
        groups: Vec::new(),
        unopened: Vec::new(),
        closed: 0,
        empty: 0,
        form: Form::new(book, ask.today),
        symbols: icons::SYMBOLS.to_vec(),
        colors: COLORS.to_vec(),
    };
    if !book.ledger.unread.is_empty() {
        return html(200, &page);
    }
    let rows = Rows::plain(book, w, ask);
    let [assets, liabilities, ..] = book.ledger.options.root_names();
    let waiting = if veiled() {
        Vec::new()
    } else {
        checks(book, ask.today)
    };
    for c in waiting {
        page.waits.push(Waits {
            title: title(book, &c.account),
            href: ask.to_account(&c.account),
            now: rows.named(c.now, &c.currency),
            then: rows.named(c.then, &c.currency),
            exact: c.now.to_fixed(),
            debt: under(&c.account, liabilities),
            check: c,
        });
    }
    let cards = cards(book, ask.today);
    let mut held: HashMap<&str, BTreeMap<&str, Decimal>> = HashMap::new();
    for d in &book.ledger.directives {
        // as of today, like all else here
        let Kind::Transaction { postings, .. } = &d.kind else {
            continue;
        };
        if d.date > ask.today {
            break;
        }
        for p in postings {
            let Some(u) = &p.units else { continue };
            if let (Some(n), Some(c)) = (u.number.as_option(), u.currency.as_option()) {
                let sum = held.entry(&p.account).or_default();
                let sum = sum.entry(c).or_insert_with(zero);
                *sum = *sum + *n;
            }
        }
    }
    let set = book.shared();
    let all = terms::accounts(&book.ledger.directives);
    let names: HashMap<&str, String> = (all.iter())
        .map(|a| (a.name, said(a.meta.get(terms::NAME))))
        .collect();
    let roots = book.ledger.options.root_names();
    for a in &all {
        let own = under(a.name, assets) || under(a.name, liabilities);
        let id = if own {
            a.name.splitn(3, ':').take(2).collect::<Vec<_>>().join(":")
        } else {
            a.name.split(':').next().unwrap_or("").to_owned()
        };
        let closed = !a.open_on(ask.today);
        page.closed += usize::from(closed);
        let title = names.get(a.name).cloned().unwrap_or_default();
        let leaf = a.name.rsplit(':').next().unwrap_or("");
        let said = if title.is_empty() { leaf } else { &title };
        let letter = said.chars().next().map_or(String::new(), String::from);
        let holds: Vec<Amount> = (held.get(a.name).into_iter().flatten())
            .filter(|(_, n)| own && !n.is_zero())
            .map(|(c, n)| {
                let turned = rows.turned(rows.credit(a.name));
                rows.named(if turned { -*n } else { *n }, c)
            })
            .collect();
        let card = cards.iter().find(|c| c.account == a.name);
        let owed = card
            .map(|c| (c, bill(&rows, c)))
            .filter(|(_, b)| !b.settled);
        let owed = owed.map(|(c, b)| {
            let sum = held.get(a.name).and_then(|h| h.get(&*c.currency));
            let same = sum.is_some_and(|n| -*n == c.left());
            Owed {
                standing: b.standing,
                class: b.class,
                due: b.due,
                left: (!same).then_some(b.left),
            }
        });
        // a card with a bill to pay is never out of sight, whatever its own balance
        let empty = own && !closed && holds.is_empty() && owed.is_none();
        page.empty += usize::from(empty);
        let rest = a.name.strip_prefix(&*id).and_then(|r| r.strip_prefix(':'));
        // N26, called N26, is said once
        let title = if Some(title.as_str()) == rest {
            String::new()
        } else {
            title
        };
        let one = One {
            short: rest.unwrap_or(leaf).to_owned(),
            account: a.name.to_owned(),
            pattern: number(a.name) % 4,
            letter,
            title,
            href: ask.to_account(a.name),
            holds,
            debt: under(a.name, liabilities) && rows.turned(rows.credit(a.name)),
            closed,
            empty,
            card: card.is_some(),
            bill: owed,
        };
        if let Some(g) = page.groups.iter_mut().find(|g| g.id == id) {
            g.accounts.push(one);
            continue;
        }
        let symbol = set.style_of("icons", &id).unwrap_or("");
        let usual = if under(&id, liabilities) {
            "credit-card"
        } else {
            "landmark"
        };
        let color = set.style_of("colors", &id).unwrap_or("");
        page.groups.push(Group {
            name: {
                let (root, part) = id.split_once(':').unwrap_or((&id, ""));
                let words = [w.assets, w.liabilities, w.equity, w.income, w.expenses];
                let at = roots.iter().position(|r| *r == root);
                let root = at.map_or(root, |i| words[i]);
                // what the state keeps for one is no fee paid to it
                let known = match part {
                    "Government" if at == Some(0) => Some("社保医保"),
                    _ => icons::chinese(part),
                };
                let known = known.filter(|_| w.lang.starts_with("zh"));
                match known.unwrap_or(part) {
                    "" => root.to_owned(),
                    part => format!("{root} · {part}"),
                }
            },
            icon: icons::of_symbol(symbol).unwrap_or_else(|| icons::picture(&id, usual)),
            symbol: symbol.to_owned(),
            color: COLORS
                .iter()
                .find(|c| **c == color)
                .copied()
                .unwrap_or("")
                .to_owned(),
            styled: own && id.contains(':'),
            face: match COLORS.iter().find(|c| **c == color) {
                _ if !own => "",
                Some(c) => c,
                None => COLORS[number(&id) % COLORS.len()],
            },
            accounts: vec![one],
            id,
        });
    }
    // what one has and owes before what comes and goes
    page.groups.sort_by_key(|g| {
        let root = g.id.split(':').next().unwrap_or("");
        roots.iter().position(|r| *r == root)
    });
    let mut unopened: BTreeMap<&str, Date> = BTreeMap::new();
    for d in &book.ledger.directives {
        if let Kind::Transaction { postings, .. } = &d.kind {
            for p in postings {
                if !names.contains_key(&*p.account) {
                    unopened.entry(&p.account).or_insert(d.date);
                }
            }
        }
    }
    let unopened = unopened.into_iter();
    page.unopened = unopened
        .map(|(a, d)| (a.to_owned(), d.to_string()))
        .collect();
    html(200, &page)
}

// ── what would go wrong ──

/// The balances at the end of each day they change.
type Days<'a> = BTreeMap<(&'a str, &'a str), Vec<(Date, Decimal)>>;

fn days<'a>(ledger: &'a Parsed, roots: [&str; 2]) -> Days<'a> {
    let mut out = Days::new();
    for d in &ledger.directives {
        let Kind::Transaction { postings, .. } = &d.kind else {
            continue;
        };
        for p in postings {
            let own = roots.iter().any(|r| under(&p.account, r));
            let (Some(u), true, None) = (&p.units, own, &p.cost) else {
                continue;
            };
            let (Some(n), Some(c)) = (u.number.as_option(), u.currency.as_option()) else {
                continue;
            };
            let all = out.entry((&p.account, c)).or_default();
            match all.last_mut() {
                Some((day, sum)) if *day == d.date => *sum = *sum + *n,
                last => {
                    let had = last.map_or_else(zero, |(_, sum)| *sum);
                    all.push((d.date, had + *n));
                }
            }
        }
    }
    out
}

/// The accounts that a change makes hold less than nothing, or owe more than their limit, each on the first day it
/// does. One that was as low there before isn't said again. Nothing is said of what an account holds unless the ledger
/// is one of Ledger X's, which marks those that may be overdrawn.
pub fn strained(book: &Book, after: &Parsed, w: &Words) -> Vec<String> {
    let [assets, liabilities, ..] = after.options.root_names();
    let known = terms::accounts(&after.directives);
    let of = |a: &str| known.iter().find(|x| x.name == a);
    let minds = book.shared().there();
    if !minds && !known.iter().any(|a| a.meta.get(terms::LIMIT).is_some()) {
        return Vec::new();
    }
    let (before, now) = (
        days(&book.ledger, [assets, liabilities]),
        days(after, [assets, liabilities]),
    );
    let hair = Decimal::new(false, 5, -3);
    // money others owe: less than nothing is owed to them
    let owing = format!("{assets}:Receivable");
    let mut out = Vec::new();
    for ((account, currency), all) in &now {
        let floor = if under(account, assets) {
            let may = of(account).is_some_and(terms::Account::may_be_overdrawn);
            if !minds || may || account.starts_with(&owing) {
                continue;
            }
            zero()
        } else {
            let Some(limit) = of(account).and_then(|a| a.limit(currency)) else {
                continue;
            };
            -limit
        };
        let old = before.get(&(*account, *currency));
        let old = old.map_or(&[][..], Vec::as_slice);
        let was = |day: Date| {
            let i = old.partition_point(|(d, _)| *d <= day);
            if i == 0 { zero() } else { old[i - 1].1 }
        };
        let low = (all.iter()).find(|(d, n)| *n < floor - hair && *n < was(*d) - hair);
        if let Some((day, n)) = low {
            let n = crate::money::show(book, *n, currency);
            let mut line = format!("{day} {}: {n} {currency}", title(book, account));
            if !floor.is_zero() {
                let limit = crate::money::show(book, -floor, currency);
                line.push_str(&format!(" ({} {limit})", w.credit_limit));
            }
            out.push(line);
        }
    }
    out
}

// ── writing ──

fn wrong(s: &str) -> No {
    No::Wrong(s.to_owned())
}

fn date_of(v: &Value, w: &Words) -> Result<Date, No> {
    let read = parse_date(text(v, "date").trim());
    let date = read.and_then(|(y, m, d)| Date::new(y.into(), m.into(), d.into()));
    date.ok_or_else(|| wrong(w.bad_date))
}

/// The account's own fields as they go in its `open`, checked.
struct Fields {
    name: Option<String>,
    currencies: Vec<String>,
    booking: Option<String>,
    statement_day: Option<String>,
    due_day: Option<String>,
    limit: Option<String>,
    overdrawn: Option<String>,
}

impl Fields {
    fn read(v: &Value, w: &Words) -> Result<Self, No> {
        let field = |k| Some(text(v, k).trim()).filter(|s| !s.is_empty());
        let day = |k| match field(k) {
            None => Ok(None),
            Some(s) => {
                let n: Option<u8> = s.parse().ok().filter(|n| (1..=31).contains(n));
                n.map(|n| Some(n.to_string()))
                    .ok_or_else(|| wrong(w.bad_month_day))
            }
        };
        let codes = text(v, "currencies").replace(',', " ");
        let mut currencies: Vec<String> = Vec::new();
        for c in codes.split_whitespace() {
            if !currencies.iter().any(|x| x == c) {
                currencies.push(c.to_owned());
            }
        }
        let limit = match field("limit") {
            None => None,
            Some(s) => {
                let s = s.replace(',', "");
                let (n, c) = s.split_once(' ').unwrap_or((&s, ""));
                let n = Decimal::from_literal(n).filter(|n| !n.is_zero() && !n.is_sign_negative());
                let n = n.ok_or_else(|| wrong(w.bad_amount))?.to_fixed();
                let c = c.trim();
                Some(if c.is_empty() {
                    n
                } else {
                    quoted(&format!("{n} {c}"))
                })
            }
        };
        Ok(Self {
            name: field("name").map(quoted),
            currencies,
            booking: field("booking").map(str::to_owned),
            statement_day: day("statement_day")?,
            due_day: day("due_day")?,
            limit,
            overdrawn: (v["overdrawn"] == true).then(|| "TRUE".to_owned()),
        })
    }

    fn meta(&self) -> [(&'static str, &Option<String>); 5] {
        [
            (terms::NAME, &self.name),
            (terms::STATEMENT_DAY, &self.statement_day),
            (terms::DUE_DAY, &self.due_day),
            (terms::LIMIT, &self.limit),
            (terms::OVERDRAWN, &self.overdrawn),
        ]
    }
}

/// The one `open` in a text, of this account; what the parser doesn't read is an error.
pub fn opens(text: &str, account: &str) -> bool {
    let read = parse(FileId(0), "", text);
    let fine = |m: &str| m.starts_with("Invalid account name");
    read.errors.iter().all(|e| fine(&e.message))
        && matches!(read.directives.as_slice(),
            [d] if matches!(&d.kind, Kind::Open { account: a, .. } if a == account))
}

impl Desk<'_> {
    /// A new entry of one line or more, put where it goes.
    fn put_one(&self, book: &Book, v: &Value, day: Date, text: &str, account: &str) -> Done {
        let one = [(day, format!("{text}\n"), vec![account.to_owned()])];
        let put = self.put(book, "", &one)?;
        let file = put.last().map_or(String::new(), |p| short(book, &p.file));
        let put = put.into_iter().map(|p| (p.file, p.now)).collect();
        let mut done = self.write(book, put, Some(v["force"] == true))?;
        done["file"] = json!(file);
        done["text"] = json!(text);
        Ok(done)
    }

    /// An account opened, changed, closed or opened again.
    pub fn account(&self, v: &Value) -> Done {
        let (book, w) = (self.book(), self.w());
        if !no_line(v) {
            return Err(wrong(w.not_an_entry));
        }
        if !book.ledger.unread.is_empty() {
            return Err(No::NotThere);
        }
        let account = text(v, "account").trim();
        let all = terms::accounts(&book.ledger.directives);
        let known = all.iter().find(|a| a.name == account);
        match text(v, "do") {
            "open" => {
                let roots = book.ledger.options.root_names();
                let below = |r: &&str| account.strip_prefix(*r).is_some_and(|x| x.len() > 1);
                if !roots.iter().any(below) {
                    return Err(wrong(w.bad_account));
                }
                if known.is_some() {
                    return Err(No::Wrong(format!("{} {account}", w.account_there)));
                }
                let day = date_of(v, w)?;
                let fields = Fields::read(v, w)?;
                let mut now = format!("{day} open {account}\n");
                let codes = &fields.currencies;
                if let Some(e) =
                    marks::set_open(&now, 0..now.len(), codes, fields.booking.as_deref())
                {
                    now = apply(&now, &[e]);
                }
                let given = fields.meta();
                for (key, value) in given.iter().filter(|(_, v)| v.is_some()) {
                    let e = marks::set_meta(&now, 0..now.len(), key, value.as_deref());
                    now = apply(&now, &e.into_iter().collect::<Vec<_>>());
                }
                let now = adzuki_edit::format(&now, style(&book));
                if !opens(&now, account) {
                    return Err(wrong(w.bad_account));
                }
                self.put_one(&book, v, day, now.trim_end(), account)
            }
            "change" => {
                let (i, file, span) = self.entry(&book, v)?;
                let a = all.iter().find(|a| a.entry == i).ok_or(No::NotThere)?;
                let had = Form::of(&book, a).ok_or(No::NotThere)?;
                let day = date_of(v, w)?;
                let fields = Fields::read(v, w)?;
                let src = source(&book, file).ok_or(No::NotThere)?;
                // what the form of this account doesn't have isn't changed
                let same = |k: &str, old: &str| v[k].is_null() || text(v, k).trim() == old;
                let mut now = src.to_owned();
                // each edit moves the end of the entry, never its beginning
                let mut end = span.end;
                let put = |now: &mut String, e: Option<TextEdit>, end: &mut usize| {
                    if let Some(e) = e {
                        *end = *end + e.text.len() - e.range.len();
                        *now = apply(now, &[e]);
                    }
                };
                if !same("currencies", &had.currencies) || !same("booking", &had.booking) {
                    let kept = a.currencies.to_vec();
                    let codes = if v["currencies"].is_null() {
                        &kept
                    } else {
                        &fields.currencies
                    };
                    let booking = if v["booking"].is_null() {
                        a.booking
                    } else {
                        fields.booking.as_deref()
                    };
                    let e = marks::set_open(&now, span.start..end, codes, booking);
                    put(&mut now, e, &mut end);
                }
                let old = [
                    ("name", &*had.name),
                    ("statement_day", &had.statement_day),
                    ("due_day", &had.due_day),
                    ("limit", &had.limit),
                    ("overdrawn", if had.overdrawn { "1" } else { "" }),
                ];
                for ((key, value), (field, old)) in fields.meta().into_iter().zip(old) {
                    let untouched = if field == "overdrawn" {
                        v[field].is_null() || value.is_some() == had.overdrawn
                    } else {
                        same(field, old)
                    };
                    if untouched {
                        continue;
                    }
                    let e = marks::set_meta(&now, span.start..end, key, value.as_deref());
                    put(&mut now, e, &mut end);
                }
                if !opens(&intent::entry_text(&now, span.start..end), a.name) {
                    return Err(wrong(w.not_an_entry));
                }
                if day != a.opened {
                    // the same entry under another day, where that day's go
                    let at = {
                        // it may be written shorter, as 2026-1-2
                        let len = now[span.start..].find(char::is_whitespace);
                        span.start..span.start + len.ok_or(No::NotThere)?
                    };
                    let e = TextEdit::replace(at, day.to_string());
                    put(&mut now, Some(e), &mut end);
                    let moved = intent::move_to_date(&now, span.start..end, day);
                    let mut edits = moved.edits;
                    edits.sort_by_key(|e| e.range.start);
                    now = apply(&now, &edits);
                }
                if now == src {
                    return Err(wrong(w.nothing_to_change));
                }
                self.write(
                    &book,
                    vec![(file.to_owned(), now)],
                    Some(v["force"] == true),
                )
            }
            "close" => {
                let a = known.ok_or(No::NotThere)?;
                let day = date_of(v, w)?;
                if a.closed.is_some() || day < a.opened {
                    return Err(wrong(w.bad_date));
                }
                self.put_one(&book, v, day, &format!("{day} close {account}"), account)
            }
            "rename" => self.rename(v),
            "reopen" => {
                let (i, ..) = self.entry(&book, v)?;
                match &book.ledger.directives[i].kind {
                    Kind::Close { .. } => self.delete_entry(v),
                    _ => Err(No::NotThere),
                }
            }
            _ => Err(No::NotThere),
        }
    }

    /// The balances that agree with the bank's, written as of each account's closing day: all or none.
    pub fn check(&self, v: &Value) -> Done {
        let (book, w) = (self.book(), self.w());
        if !book.ledger.unread.is_empty() {
            return Err(No::NotThere);
        }
        let due = checks(&book, self.today);
        let mut entries = Vec::new();
        for given in v["agreed"].as_array().into_iter().flatten() {
            let (account, currency) = (text(given, "account"), text(given, "currency"));
            let c = due
                .iter()
                .find(|c| c.account == account && c.currency == currency);
            // what the page showed may have been written, or changed, meanwhile
            let c = c.filter(|c| c.now.to_fixed() == text(given, "now"));
            let c = c.ok_or_else(|| No::Changed(title(&book, account)))?;
            let bank = text(given, "bank").trim();
            let agrees = if bank.is_empty() {
                given["same"] == true
            } else {
                let n = typed(&book, bank, currency)
                    .ok_or_else(|| No::Wrong(format!("{} {bank}", w.bad_amount)))?;
                (n - c.now).abs() < Decimal::new(false, 5, -3)
            };
            if !agrees {
                return Err(No::Wrong(format!(
                    "{} {}",
                    w.no_match,
                    title(&book, account)
                )));
            }
            let line = format!(
                "{} balance {account}  {} {currency}\n",
                c.date(),
                c.then.to_fixed()
            );
            let line = adzuki_edit::format(&line, style(&book));
            entries.push((c.date(), line, vec![account.to_owned()]));
        }
        if entries.is_empty() {
            return Err(wrong(w.nothing_to_change));
        }
        let put = self.put(&book, "", &entries)?;
        let put = put.into_iter().map(|p| (p.file, p.now)).collect();
        self.write(&book, put, Some(v["force"] == true))
    }

    /// The bank's figures for a card's latest bill, or a payment on it.
    pub fn card(&self, v: &Value) -> Done {
        let (book, w) = (self.book(), self.w());
        if !no_line(v) || !book.ledger.unread.is_empty() {
            return Err(No::NotThere);
        }
        let account = text(v, "account");
        let found = cards(&book, self.today)
            .into_iter()
            .find(|c| c.account == account);
        let c = found.ok_or(No::NotThere)?;
        let amount = text(v, "amount").trim();
        match text(v, "do") {
            "bill" => {
                // a page from before the next bill
                if c.closed.to_string() != text(v, "closed") {
                    return Err(No::Changed(title(&book, account)));
                }
                let old = c.bill.and_then(|i| book.ids[i]);
                let old = old.and_then(|id| entry_source(&book, id));
                if amount.is_empty() {
                    let (_, file, span, _) = old.ok_or_else(|| wrong(w.bad_amount))?;
                    let src = source(&book, file).ok_or(No::NotThere)?;
                    let now = apply(src, &[intent::delete(src, span)]);
                    return self.write(&book, vec![(file.to_owned(), now)], Some(true));
                }
                let bad = || wrong(w.bad_amount);
                let read = |t: &str| typed(&book, t, &c.currency);
                let owed = read(amount).filter(|n| !n.is_sign_negative());
                let owed = owed.ok_or_else(bad)?;
                let mut line = format!(
                    "{} custom {} {account} {} {}",
                    c.closed,
                    quoted(terms::BILL),
                    owed.to_fixed(),
                    c.currency
                );
                let least = text(v, "least").trim();
                if !least.is_empty() {
                    let least = read(least).filter(|n| !n.is_sign_negative() && *n <= owed);
                    let least = least.ok_or_else(bad)?;
                    line.push_str(&format!(" {} {}", least.to_fixed(), c.currency));
                }
                let Some((_, file, span, _)) = old else {
                    return self.put_one(&book, v, c.closed, &line, account);
                };
                let src = source(&book, file).ok_or(No::NotThere)?;
                let now = apply(src, &[intent::change(src, span, &format!("{line}\n"))]);
                self.write(
                    &book,
                    vec![(file.to_owned(), now)],
                    Some(v["force"] == true),
                )
            }
            "pay" => {
                let from = text(v, "from").trim();
                let assets = book.ledger.options.root_names()[0];
                let fits = book.accounts.contains(from)
                    && !book.closed.contains_key(from)
                    && under(from, assets);
                if !fits {
                    return Err(No::Wrong(format!("{} {from}", w.no_account)));
                }
                let n = above_zero(&book, amount, &c.currency);
                let n = n.ok_or_else(|| wrong(w.bad_amount))?;
                let posting = |account: &str, n: Decimal| NewPosting {
                    account: account.to_owned(),
                    units: Some((n, c.currency.clone())),
                    ..NewPosting::default()
                };
                let txn = NewTxn {
                    payee: Some(w.card_payment.to_owned()),
                    postings: vec![posting(account, n), posting(from, -n)],
                    ..NewTxn::new(date_of(v, w)?, title(&book, account))
                };
                self.put_txn(&book, v, Vec::new(), &txn)
            }
            _ => Err(No::NotThere),
        }
    }

    /// Prices of one day; one the ledger has for that day and pair is written over.
    pub fn prices(&self, v: &Value) -> Done {
        let (book, w) = (self.book(), self.w());
        if !no_line(v) || !book.ledger.unread.is_empty() {
            return Err(No::NotThere);
        }
        let chosen = date_of(v, w)?;
        let known = pairs(&book);
        let mut new = Vec::new();
        let mut over: Vec<(String, TextEdit)> = Vec::new();
        let mut given = HashSet::new();
        for p in v["prices"].as_array().into_iter().flatten() {
            let (base, quote, typed) = (text(p, "base"), text(p, "quote"), text(p, "price"));
            if typed.trim().is_empty() {
                continue;
            }
            if !known.iter().any(|k| k.base == base && k.quote == quote) {
                return Err(No::NotThere);
            }
            let n = Decimal::from_literal(&typed.trim().replace(',', ""));
            // a price is above zero: a negative one would turn a value's sign
            let n = n.filter(|n| !n.is_zero() && !n.is_sign_negative());
            let n = n.ok_or_else(|| No::Wrong(format!("{} {typed}", w.bad_amount)))?;
            // one that was asked for is of its own day
            let day = if text(p, "date").is_empty() {
                chosen
            } else {
                date_of(p, w)?
            };
            // a pair has one price a day
            if !given.insert((base, quote, day)) {
                return Err(No::NotThere);
            }
            let line = format!("{day} price {base}  {} {quote}\n", n.to_fixed());
            let line = adzuki_edit::format(&line, style(&book));
            let had = |d: &Directive| {
                d.date == day
                    && matches!(&d.kind, Kind::Price { currency, amount }
                    if currency == base && amount.currency.as_option().is_some_and(|c| c == quote))
            };
            // of two the last counts
            let had = book.ledger.directives.iter().rposition(|d| had(d));
            let had = had.and_then(|i| entry_source(&book, book.ids[i]?));
            match had {
                Some((_, file, span, _)) => {
                    let src = source(&book, file).ok_or(No::NotThere)?;
                    over.push((file.to_owned(), intent::change(src, span, &line)));
                }
                None => new.push((day, line, Vec::new())),
            }
        }
        if new.is_empty() && over.is_empty() {
            return Err(wrong(w.nothing_to_change));
        }
        let put = self.put_with(&book, "", &new, over)?;
        let put = put.into_iter().map(|p| (p.file, p.now)).collect();
        self.write(&book, put, Some(v["force"] == true))
    }
}

/// A commodity, what its price is in, and the last one there is.
pub struct Pair {
    pub base: String,
    pub quote: String,
    pub last: Option<(Date, Decimal)>,
}

/// What to give prices for: what is held at cost, then the other currencies held, then what else had a price.
pub fn pairs(book: &Book) -> Vec<Pair> {
    let mut at_cost: BTreeMap<(&str, &str), Decimal> = BTreeMap::new();
    let mut held: BTreeMap<&str, Decimal> = BTreeMap::new();
    let mut last: BTreeMap<(&str, &str), (Date, Decimal)> = BTreeMap::new();
    let [assets, liabilities, ..] = book.ledger.options.root_names();
    for d in &book.ledger.directives {
        match &d.kind {
            Kind::Transaction { postings, .. } => {
                for p in postings {
                    let own = under(&p.account, assets) || under(&p.account, liabilities);
                    let Some(u) = p.units.as_ref().filter(|_| own) else {
                        continue;
                    };
                    let (Some(n), Some(c)) = (u.number.as_option(), u.currency.as_option()) else {
                        continue;
                    };
                    let sum = match match &p.cost {
                        Some(PostingCost::Cost(c)) => Some(&*c.currency),
                        _ => None,
                    } {
                        Some(q) => at_cost.entry((c, q)).or_insert_with(zero),
                        None => held.entry(c).or_insert_with(zero),
                    };
                    *sum = *sum + *n;
                }
            }
            Kind::Price { currency, amount } => {
                if let (Some(n), Some(q)) = (amount.number.as_option(), amount.currency.as_option())
                {
                    last.insert((currency, q), (d.date, *n));
                }
            }
            _ => {}
        }
    }
    let mut out: Vec<(&str, &str)> = Vec::new();
    out.extend(
        (at_cost.iter())
            .filter(|(_, n)| !n.is_zero())
            .map(|(k, _)| *k),
    );
    if let Some(base) = book.operating_currencies.first() {
        let mine: Vec<&str> = out.iter().map(|(c, _)| *c).collect();
        let money = |c: &str| c.len() == 3 && c.bytes().all(|b| b.is_ascii_uppercase());
        let foreign = held.iter().filter(|(c, n)| {
            money(c) && n.abs() > Decimal::new(false, 5, -3) && !mine.contains(*c)
        });
        let foreign: Vec<_> = foreign.map(|(c, _)| (*c, &**base)).collect();
        out.extend(foreign);
    }
    for k in last.keys() {
        if out.len() < 40 && !out.contains(k) {
            out.push(*k);
        }
    }
    out.retain(|(a, b)| a != b);
    let one = |(base, quote): (&str, &str)| Pair {
        last: last.get(&(base, quote)).copied(),
        base: base.to_owned(),
        quote: quote.to_owned(),
    };
    out.into_iter().map(one).collect()
}
