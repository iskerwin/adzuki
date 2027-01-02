//! The accounts, one account and the journal for an app: the same numbers as Rava's, without its words.

use std::ops::Range;

use adzuki_core::data::{CustomType, Directive, Kind, Meta, MetaValue, Posting, PostingCost};
use adzuki_core::{Date, Decimal};
use adzuki_dues::accounts as terms;
use adzuki_report::filter::Filters;
use adzuki_report::inventory::Conversion;
use adzuki_settings::Settings;
use adzuki_view::figures::Figures;
use adzuki_view::journal::{self as view, parts};
use adzuki_view::period::{chosen_interval, interval_name, neighbor};
use adzuki_view::statement::{Shown, filtered, filters};
use adzuki_view::{Whole, account as one, accounts as all, money};

use crate::overview::{BillStanding, PageEntry, standing};
use crate::snapshot::{
    CurrencyTree, LedgerSnapshot, PageAmount, PageLanguage, RootKind, StatementProblem,
    StatementSection, count, date, figure, figures, root, section, tree,
};

/// A card's bill that isn't paid.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct AccountOwed {
    pub standing: BillStanding,
    pub due: String,
    /// What is left to pay, where the balance beside it is another amount.
    pub left: Option<PageAmount>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct AccountHolder {
    pub account: String,
    /// Its name without its group's.
    pub short: String,
    /// The name it was given, unless that is what `short` says.
    pub title: String,
    /// Which of four patterns its card has, and the letter on it.
    pub pattern: u32,
    pub letter: String,
    pub holds: Vec<PageAmount>,
    pub debt: bool,
    pub closed: bool,
    /// Open, and nothing in it.
    pub empty: bool,
    pub card: bool,
    pub bill: Option<AccountOwed>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct AccountGroup {
    /// `Assets:Bank`, or the root.
    pub id: String,
    pub root: Option<RootKind>,
    /// What it is called under the root; empty for a root.
    pub part: String,
    /// The symbol and colour `ledger-x.json` gives it, if any.
    pub symbol: String,
    pub color: String,
    /// The colour of its cards; empty for what comes and goes.
    pub face: String,
    pub accounts: Vec<AccountHolder>,
}

/// An account with postings that was never opened.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct AccountUnopened {
    pub account: String,
    pub first: String,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Accounts {
    pub groups: Vec<AccountGroup>,
    pub unopened: Vec<AccountUnopened>,
    /// The accounts to reconcile today, each once.
    pub to_check: Vec<String>,
    pub closed: u32,
    pub empty: u32,
}

/// A card's latest bill.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct AccountBill {
    pub standing: BillStanding,
    pub closed: String,
    pub due: String,
    /// Whether the days, and the least to pay, are worked out rather than written.
    pub due_guessed: bool,
    pub least_guessed: bool,
    pub billed: PageAmount,
    pub left: PageAmount,
    pub least_left: PageAmount,
    pub paid: PageAmount,
    pub unbilled: PageAmount,
    pub free: Option<PageAmount>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, uniffi::Enum)]
pub enum AccountLook {
    #[default]
    Journal,
    Changes,
    Balances,
}

/// What a journal is of. An empty text is its default.
#[derive(Clone, Debug, Default, PartialEq, Eq, uniffi::Record)]
pub struct JournalQuery {
    pub time: String,
    pub account: String,
    pub filter: String,
    pub conversion: String,
    pub interval: String,
    /// Rava's search (docs/search.md); only the journal has one.
    pub search: String,
    /// Which entries of the list to send: `first` counts from its top, the newest entry, or with `oldest` the oldest.
    pub first: u32,
    pub most: u32,
    pub oldest: bool,
    /// The text of `ledger-x.json` as it is now, if the ledger has one.
    pub settings: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum JournalKind {
    Transaction,
    Balance,
    Open,
    Close,
    Pad,
    Note,
    Document,
    Event,
    Query,
    Commodity,
    Custom,
    Price,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum JournalCategory {
    Earned,
    Spent,
    /// Money that comes back to an expense.
    Refunded,
    /// From one of one's own accounts to another.
    Moved,
}

/// A line of metadata.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct JournalNote {
    pub key: String,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct JournalPosting {
    pub account: String,
    pub flag: String,
    /// With all its digits, as it is written.
    pub units: String,
    pub currency: String,
    pub cost: String,
    pub price: String,
    pub notes: Vec<JournalNote>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct JournalItem {
    pub entry: PageEntry,
    /// Whether it is one that sums up the time before or after the period, not one of the ledger's.
    pub sums: bool,
    pub kind: JournalKind,
    pub flag: String,
    pub category: Option<JournalCategory>,
    pub payee: String,
    /// The narration, the comment, or what else it says.
    pub text: String,
    pub accounts: Vec<String>,
    /// What a balance checks, and by how much it is off.
    pub checked: Option<PageAmount>,
    pub off: Option<PageAmount>,
    pub tags: Vec<String>,
    pub links: Vec<String>,
    /// What changed hands, or for an account the change to it.
    pub change: Vec<PageAmount>,
    /// For an account, its balance after the entry.
    pub balance: Vec<PageAmount>,
    pub postings: Vec<JournalPosting>,
    pub notes: Vec<JournalNote>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Journal {
    /// How many entries there are, and those asked for.
    pub total: u32,
    pub items: Vec<JournalItem>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct JournalDay {
    pub number: u32,
    /// Empty for a day of the month before or after, only to be seen.
    pub date: String,
    /// How much there is beside the month's other days: 1 to 3, or 0 for nothing.
    pub spent_level: u32,
    pub received_level: u32,
    pub spent: Vec<PageAmount>,
    pub received: Vec<PageAmount>,
    pub count: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct JournalMonth {
    pub month: String,
    pub spent: Vec<PageAmount>,
    pub received: Vec<PageAmount>,
    pub left: Vec<PageAmount>,
    /// Six weeks from a Monday, one day after another.
    pub days: Vec<JournalDay>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum AccountFigureKind {
    /// What an income or expenses account comes to.
    Total,
    Balance,
    Up,
    Down,
    Change,
    Budget,
    Left,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct AccountFigure {
    pub kind: AccountFigureKind,
    pub amounts: Vec<PageAmount>,
    pub besides: Vec<PageAmount>,
    pub change: Vec<PageAmount>,
}

/// A point of an account's chart.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct AccountPoint {
    /// The day, or the interval as a query's `time` takes it.
    pub time: String,
    /// By main currency; none where the account has none.
    pub cells: Vec<Option<PageAmount>>,
    /// What the budgets allow, by the currencies that have one.
    pub budgets: Vec<PageAmount>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct AccountCell {
    pub amount: Option<PageAmount>,
    pub budget: Option<PageAmount>,
    /// Whether more was spent than that.
    pub over: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct AccountRow {
    pub account: String,
    /// Empty for an account's own postings.
    pub name: String,
    pub known: bool,
    pub depth: u32,
    pub own: bool,
    pub parent: bool,
    /// By interval, in each the currencies there is something in.
    pub cells: Vec<Vec<AccountCell>>,
}

/// An account and those under it by interval, the last first.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct AccountWide {
    pub columns: Vec<String>,
    pub rows: Vec<AccountRow>,
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct AccountPage {
    pub title: String,
    pub main: Vec<String>,
    /// The period the change is since.
    pub since: Option<String>,
    pub figures: Vec<AccountFigure>,
    pub interval: String,
    /// The balance over time, and the change in each interval.
    pub balances: Vec<AccountPoint>,
    pub changes: Vec<AccountPoint>,
    pub budgeted: Vec<String>,
    pub below: Option<StatementSection>,
    /// `below` in each currency alone, without sections where there is nothing of it under the account.
    pub trees: Vec<CurrencyTree>,
    pub journal: Journal,
    pub wide: Option<AccountWide>,
    /// The latest bill of a card, and the account it is mostly paid from.
    pub bill: Option<AccountBill>,
    pub from: String,
}

/// The places among `total`, the oldest first, of the entries a query asks for.
fn places(q: &JournalQuery, total: usize) -> Range<usize> {
    let first = (q.first as usize).min(total);
    let last = first.saturating_add(q.most as usize).min(total);
    if q.oldest {
        first..last
    } else {
        total - last..total - first
    }
}

fn exact(n: Decimal) -> String {
    money::group(&n.to_fixed())
}

fn value(v: &MetaValue) -> String {
    match v {
        MetaValue::Str(s) | MetaValue::Account(s) => s.clone(),
        MetaValue::Number(n) => n.to_string(),
        MetaValue::Date(d) => d.to_string(),
        MetaValue::Bool(b) => if *b { "TRUE" } else { "FALSE" }.to_owned(),
        MetaValue::Null | MetaValue::Tolerances(_) => String::new(),
        MetaValue::Amount(a) => {
            parts(a).map_or(String::new(), |(n, c)| format!("{} {c}", exact(n)))
        }
    }
}

/// What the ledger says of an entry, without what Beancount's loader and plugins note for themselves.
fn notes(m: &Meta) -> Vec<JournalNote> {
    let said = (m.entries.iter())
        .filter(|(k, _)| !k.starts_with("__") && k != "filename" && k != "lineno");
    said.map(|(k, v)| JournalNote {
        key: k.clone(),
        value: value(v),
    })
    .collect()
}

fn posting(p: &Posting) -> JournalPosting {
    let units = p.units.as_ref().and_then(parts);
    let cost = match &p.cost {
        Some(PostingCost::Cost(c)) => {
            let mut s = format!("{} {}", exact(c.number), c.currency);
            if let Some(d) = c.date {
                s += &format!(", {d}");
            }
            if let Some(l) = c.label.as_ref().filter(|l| !l.is_empty()) {
                s += &format!(", \"{l}\"");
            }
            s
        }
        _ => String::new(),
    };
    let price = p.price.as_ref().and_then(parts);
    JournalPosting {
        account: p.account.clone(),
        flag: p.flag.map_or(String::new(), String::from),
        units: units.map_or(String::new(), |(n, _)| exact(n)),
        currency: units.map_or(String::new(), |(_, c)| c.to_owned()),
        cost,
        price: price.map_or(String::new(), |(n, c)| format!("{} {c}", exact(n))),
        notes: p.meta.as_ref().map_or_else(Vec::new, notes),
    }
}

/// An entry without the amounts beside it. With `turned`, what a balance checks has the sign the account's page has.
fn item(f: &Figures, d: &Directive, turned: bool) -> JournalItem {
    let mut x = JournalItem {
        entry: PageEntry {
            file: d.meta.file.to_string(),
            line: d.meta.line,
            date: d.date.to_string(),
        },
        sums: view::SUMS.contains(&&*d.meta.file),
        kind: JournalKind::Transaction,
        flag: String::new(),
        category: None,
        payee: String::new(),
        text: String::new(),
        accounts: Vec::new(),
        checked: None,
        off: None,
        tags: Vec::new(),
        links: Vec::new(),
        change: Vec::new(),
        balance: Vec::new(),
        postings: Vec::new(),
        notes: notes(&d.meta),
    };
    match &d.kind {
        Kind::Transaction {
            flag,
            payee,
            narration,
            tags,
            links,
            postings,
        } => {
            x.flag = flag.to_string();
            x.category = view::category(f.ledger, postings).map(|c| match c {
                view::Category::Earned => JournalCategory::Earned,
                view::Category::Spent => JournalCategory::Spent,
                view::Category::Refunded => JournalCategory::Refunded,
                view::Category::Moved => JournalCategory::Moved,
            });
            x.payee = payee.clone().unwrap_or_default();
            x.text.clone_from(narration);
            x.tags = tags.iter().cloned().collect();
            x.links = links.iter().cloned().collect();
            x.postings = postings.iter().map(posting).collect();
        }
        Kind::Balance {
            account,
            amount,
            diff_amount,
            ..
        } => {
            x.kind = JournalKind::Balance;
            x.accounts = vec![account.clone()];
            let turned = turned && f.turned(f.credit(account));
            let shown = |a: Option<&adzuki_core::data::Amount>| {
                let (n, c) = parts(a?)?;
                Some(figure(&f.amount(if turned { -n } else { n }, c)))
            };
            x.checked = shown(Some(amount));
            x.off = shown(diff_amount.as_ref());
        }
        Kind::Open { account, .. } => {
            x.kind = JournalKind::Open;
            x.accounts = vec![account.clone()];
        }
        Kind::Close { account } => {
            x.kind = JournalKind::Close;
            x.accounts = vec![account.clone()];
        }
        Kind::Pad {
            account,
            source_account,
        } => {
            x.kind = JournalKind::Pad;
            x.accounts = vec![account.clone(), source_account.clone()];
        }
        Kind::Note {
            account,
            comment,
            tags,
            links,
        } => {
            x.kind = JournalKind::Note;
            x.accounts = vec![account.clone()];
            x.text.clone_from(comment);
            x.tags = tags.iter().cloned().collect();
            x.links = links.iter().cloned().collect();
        }
        Kind::Document {
            account,
            filename,
            tags,
            links,
        } => {
            x.kind = JournalKind::Document;
            x.accounts = vec![account.clone()];
            x.text.clone_from(filename);
            x.tags = tags.iter().cloned().collect();
            x.links = links.iter().cloned().collect();
        }
        Kind::Event { kind, description } => {
            x.kind = JournalKind::Event;
            x.text = format!("{kind}: {description}");
        }
        Kind::Query { name, .. } => {
            x.kind = JournalKind::Query;
            x.text.clone_from(name);
        }
        Kind::Commodity { currency } => {
            x.kind = JournalKind::Commodity;
            x.text.clone_from(currency);
        }
        Kind::Custom { kind, values } => {
            x.kind = JournalKind::Custom;
            x.text.clone_from(kind);
            for (v, t) in values.iter().flatten() {
                if *t == CustomType::Account {
                    x.accounts.push(value(v));
                } else {
                    x.text = format!("{} {}", x.text, value(v));
                }
            }
        }
        Kind::Price { .. } => x.kind = JournalKind::Price,
    }
    x
}

impl LedgerSnapshot {
    pub(crate) fn whole_figures(&self, language: PageLanguage, today: Date) -> Figures<'_> {
        Figures {
            ledger: &self.ledger,
            facts: self.facts(),
            lang: language.lang(),
            today,
            end: None,
            main: &[],
            sorted: false,
        }
    }

    pub(crate) fn day(&self, today: String) -> Result<Date, StatementProblem> {
        let day = date(&today).ok_or(StatementProblem::Today { text: today })?;
        if self.ledger.unread.is_empty() {
            return Ok(day);
        }
        let files = self.ledger.unread.clone();
        Err(StatementProblem::Incomplete { files })
    }

    pub(crate) fn whole<'a>(&'a self, settings: &'a Settings) -> Whole<'a> {
        Whole {
            ledger: &self.ledger,
            facts: self.facts(),
            settings,
        }
    }

    fn found(
        &self,
        q: &JournalQuery,
        set: &Settings,
        day: Date,
    ) -> Result<Filters, StatementProblem> {
        let all = filters(&q.account, &q.filter)?;
        let search = view::search(self.facts(), &self.whole(set), &q.search, day);
        Ok(all.with_search(search))
    }
}

pub(crate) fn conversion(asked: &str) -> Conversion {
    Conversion::parse(if asked.is_empty() { "at_cost" } else { asked })
}

#[uniffi::export]
impl LedgerSnapshot {
    /// Every account by its group, with what it holds at the end of `today`. `settings` is the text of `ledger-x.json`.
    pub fn accounts(
        &self,
        settings: Option<String>,
        language: PageLanguage,
        today: String,
    ) -> Result<Accounts, StatementProblem> {
        let day = self.day(today)?;
        let settings = Settings::from_text(settings);
        let whole = self.whole(&settings);
        let page = all::accounts(&self.whole_figures(language, day), &whole);
        let mut to_check: Vec<String> = Vec::new();
        for c in whole.checks(day) {
            if !to_check.contains(&c.account) {
                to_check.push(c.account);
            }
        }
        let holder = |x: all::Holder| AccountHolder {
            account: x.account,
            short: x.short,
            title: x.title,
            pattern: count(x.pattern),
            letter: x.letter,
            holds: figures(&x.holds),
            debt: x.debt,
            closed: x.closed,
            empty: x.empty,
            card: x.card,
            bill: x.bill.map(|b| AccountOwed {
                standing: standing(b.standing),
                due: b.due.to_string(),
                left: b.left.as_ref().map(figure),
            }),
        };
        let group = |g: all::Group| AccountGroup {
            root: g.root.map(root),
            part: g.part,
            symbol: g.symbol,
            color: g.color.to_owned(),
            face: g.face.to_owned(),
            accounts: g.accounts.into_iter().map(holder).collect(),
            id: g.id,
        };
        Ok(Accounts {
            groups: page.groups.into_iter().map(group).collect(),
            unopened: (page.unopened.into_iter())
                .map(|(account, first)| AccountUnopened {
                    account,
                    first: first.to_string(),
                })
                .collect(),
            to_check,
            closed: count(page.closed),
            empty: count(page.empty),
        })
    }

    /// The journal of a period, as Rava shows it.
    pub fn journal(
        &self,
        query: JournalQuery,
        language: PageLanguage,
        today: String,
    ) -> Result<Journal, StatementProblem> {
        let day = self.day(today)?;
        let settings = Settings::from_text(query.settings.clone());
        let of = self.found(&query, &settings, day)?;
        let f = filtered(&self.ledger, self.facts(), &query.time, &of, day)?;
        let conversion = conversion(&query.conversion);
        let base = self.whole_figures(language, day);
        let all = view::entries(&f, !query.search.trim().is_empty());
        let mut items: Vec<JournalItem> = (all[places(&query, all.len())].iter())
            .map(|d| JournalItem {
                change: (view::moved(d, &f, &conversion).iter())
                    .map(|(c, n)| figure(&base.amount(*n, c)))
                    .collect(),
                ..item(&base, d, false)
            })
            .collect();
        if !query.oldest {
            items.reverse();
        }
        Ok(Journal {
            total: count(all.len()),
            items,
        })
    }

    /// The days of `month`, or when it is empty of this month or the last there is something in. Of `query` only the
    /// filters and the search count.
    pub fn calendar(
        &self,
        query: JournalQuery,
        month: String,
        language: PageLanguage,
        today: String,
    ) -> Result<JournalMonth, StatementProblem> {
        let day = self.day(today)?;
        let settings = Settings::from_text(query.settings.clone());
        let of = self.found(&query, &settings, day)?;
        let all = view::calendar(&self.whole_figures(language, day), &of, &month);
        let one = |c: view::Cell| match c {
            view::Cell::Day(d) => JournalDay {
                number: d.date.day.into(),
                date: d.date.to_string(),
                spent_level: d.spent_level.into(),
                received_level: d.received_level.into(),
                spent: figures(&d.spent),
                received: figures(&d.received),
                count: count(d.count),
            },
            view::Cell::Other(n) => JournalDay {
                number: n.into(),
                date: String::new(),
                spent_level: 0,
                received_level: 0,
                spent: Vec::new(),
                received: Vec::new(),
                count: 0,
            },
        };
        Ok(JournalMonth {
            month: all.month,
            spent: figures(&all.spent),
            received: figures(&all.received),
            left: figures(&all.left),
            days: all.weeks.into_iter().flatten().map(one).collect(),
        })
    }

    /// One account as Rava shows it; `None` when the ledger says nothing of it. Of `query`, `search` has no part.
    pub fn account(
        &self,
        name: String,
        look: AccountLook,
        query: JournalQuery,
        language: PageLanguage,
        today: String,
    ) -> Result<Option<AccountPage>, StatementProblem> {
        let day = self.day(today)?;
        let (facts, lang) = (self.facts(), language.lang());
        let of = filters(&query.account, &query.filter)?;
        let at = |time: &str| filtered(&self.ledger, facts, time, &of, day);
        let f = at(&query.time)?;
        let shown = Shown {
            conversion: conversion(&query.conversion),
            interval: chosen_interval(&query.interval, &f),
        };
        let asked = one::Asked {
            name: &name,
            shown: &shown,
            look: match look {
                AccountLook::Journal => one::Look::Journal,
                AccountLook::Changes => one::Look::Changes,
                AccountLook::Balances => one::Look::Balances,
            },
        };
        let base = Figures {
            lang,
            ..self.whole_figures(language, day)
        };
        let before = || {
            let time = neighbor(&query.time, -1)?;
            let f = at(&time).ok()?;
            Some((time, f))
        };
        let range = |total| places(&query, total);
        let Some(page) = one::account(&base, &f, &asked, &range, &before) else {
            return Ok(None);
        };
        let mut items: Vec<JournalItem> = (page.found.iter())
            .map(|x| JournalItem {
                change: figures(&x.change),
                balance: figures(&x.balance),
                ..item(&base, x.entry, true)
            })
            .collect();
        if !query.oldest {
            items.reverse();
        }
        let settings = Settings::from_text(query.settings.clone());
        let whole = self.whole(&settings);
        let card = whole.cards(day).into_iter().find(|c| c.account == name);
        let assets = self.ledger.options.root_names()[0];
        let from =
            (card.as_ref()).and_then(|_| terms::pays(&self.ledger.directives, &name, assets));
        Ok(Some(AccountPage {
            title: adzuki_view::whole::title(&self.ledger, &name),
            main: page.main,
            since: page.since,
            figures: page.figures.iter().map(headline).collect(),
            interval: interval_name(shown.interval).to_owned(),
            balances: page.balances.iter().map(point).collect(),
            changes: page.changes.iter().map(point).collect(),
            budgeted: page.budgeted,
            below: page.below.map(section),
            trees: page.trees.into_iter().map(tree).collect(),
            journal: Journal {
                total: count(page.total),
                items,
            },
            wide: page.wide.map(wide),
            bill: card.map(|c| bill(&all::bill(&base, &c))),
            from: from.unwrap_or_default(),
        }))
    }
}

fn headline(x: &one::Figure) -> AccountFigure {
    AccountFigure {
        kind: match x.kind {
            one::FigureKind::Total => AccountFigureKind::Total,
            one::FigureKind::Balance => AccountFigureKind::Balance,
            one::FigureKind::Up => AccountFigureKind::Up,
            one::FigureKind::Down => AccountFigureKind::Down,
            one::FigureKind::Change => AccountFigureKind::Change,
            one::FigureKind::Budget => AccountFigureKind::Budget,
            one::FigureKind::Left => AccountFigureKind::Left,
        },
        amounts: figures(&x.amounts),
        besides: figures(&x.besides),
        change: figures(&x.change),
    }
}

fn point(x: &one::Step) -> AccountPoint {
    AccountPoint {
        time: x.name.clone(),
        cells: x.cells.iter().map(|c| c.as_ref().map(figure)).collect(),
        budgets: figures(&x.budgets),
    }
}

fn wide(w: one::Wide) -> AccountWide {
    let cell = |c: one::WideCell| AccountCell {
        amount: c.amount.as_ref().map(figure),
        budget: c.budget.as_ref().map(figure),
        over: c.over,
    };
    let row = |r: one::WideRow| AccountRow {
        account: r.account,
        name: r.name,
        known: r.known,
        depth: count(r.depth),
        own: r.own,
        parent: r.parent,
        cells: (r.cells.into_iter())
            .map(|c| c.into_iter().map(cell).collect())
            .collect(),
    };
    AccountWide {
        columns: w.columns,
        rows: w.rows.into_iter().map(row).collect(),
    }
}

fn bill(b: &all::Bill) -> AccountBill {
    AccountBill {
        standing: standing(b.standing),
        closed: b.closed.to_string(),
        due: b.due.to_string(),
        due_guessed: b.due_guessed,
        least_guessed: b.least_guessed,
        billed: figure(&b.billed),
        left: figure(&b.left),
        least_left: figure(&b.least_left),
        paid: figure(&b.paid),
        unbilled: figure(&b.unbilled),
        free: b.free.as_ref().map(figure),
    }
}
