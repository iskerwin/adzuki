//! The journal's search box, what is kept and offered beside it, and its calendar (docs/search.md).

use std::collections::BTreeSet;

use adzuki_core::data::Kind;
use adzuki_core::{Date, Decimal};
use adzuki_report::filter::Filters;
use adzuki_report::search::{Search, toggled, words};
use adzuki_view::figures;
use adzuki_view::journal::{self as view, month_of};
use adzuki_view::period::neighbor;

use crate::book::Book;
use crate::page::{Amount, Ask, JOURNAL, Rows};
use crate::words::Words;

/// [`adzuki_view::Whole::large`] with the settings as they are now.
pub fn large(book: &Book) -> Option<Decimal> {
    book.whole(&book.shared()).large()
}

/// The search typed into the journal ([`view::search`]).
pub fn search(book: &Book, text: &str, today: Date) -> Search {
    view::search(&book.facts, &book.whole(&book.shared()), text, today)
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

impl Calendar {
    fn read(book: &Book, w: &Words, ask: &Ask, of: &Filters) -> Self {
        let rows = Rows::plain(book, w, ask);
        let all = view::calendar(&rows.figures(), of, &ask.month);
        let order = ("order", ask.order());
        let to = |by: i32| {
            let m = neighbor(&all.month, by).unwrap_or_default();
            let time = ask.time_beside_calendar();
            ask.link_at(JOURNAL, time, &ask.filter, &[("month", &m), order])
        };
        let text = |all: Vec<figures::Amount>| {
            let all = rows.write_named(all).into_iter();
            let all = all.map(|a| format!("{} {}", a.text, a.currency));
            all.collect::<Vec<_>>().join(", ")
        };
        let one = |d: view::Day| {
            let iso = d.date.to_string();
            let chosen = ask.time == iso;
            let time = if chosen { "" } else { &*iso };
            let own = [("month", &*all.month), order];
            let mut says = Vec::new();
            for (name, t) in [(w.expenses, d.spent), (w.income, d.received)] {
                let t = text(t);
                if !t.is_empty() {
                    says.push(format!("{name} {t}"));
                }
            }
            if says.is_empty() && d.count > 0 {
                says.push(format!("{} {}", w.transactions, d.count));
            }
            Day {
                number: d.date.day,
                href: (d.count > 0 || chosen)
                    .then(|| ask.link_at(JOURNAL, time, &ask.filter, &own)),
                spent: d.spent_level,
                received: d.received_level,
                today: d.date == ask.today,
                chosen,
                says: says.join(", "),
                date: iso,
            }
        };
        let cell = |c| match c {
            view::Cell::Day(d) => Cell::Day(one(d)),
            view::Cell::Other(n) => Cell::Other(n),
        };
        Self {
            before: [to(-12), to(-1)],
            after: [to(1), to(12)],
            sums: vec![
                (w.expenses, rows.write_named(all.spent)),
                (w.income, rows.write_named(all.received)),
                (w.left_over, rows.write_named(all.left)),
            ],
            weekdays: w.weekdays.split(' ').collect(),
            weeks: (all.weeks.into_iter())
                .map(|w| w.into_iter().map(cell).collect())
                .collect(),
            title: all.month.clone(),
        }
    }
}
