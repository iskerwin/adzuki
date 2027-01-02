//! Every account of a ledger by its group, with what it holds today, and the bills of the cards.

use std::collections::{BTreeMap, HashMap};

use adzuki_core::data::Kind;
use adzuki_core::{Date, Decimal};
use adzuki_diag::Lang;
use adzuki_dues::accounts::{self as terms, Card, Standing};
use adzuki_report::tree::is_under;

use crate::figures::{Amount, Figures, Root};
use crate::icons;
use crate::whole::{Whole, said};

/// The colours a group may have, as `ledger-x.json` names them.
pub const COLORS: [&str; 12] = [
    "red", "orange", "yellow", "green", "mint", "teal", "cyan", "blue", "indigo", "purple", "pink",
    "brown",
];

/// A card's bill that isn't paid, on the account's own row.
pub struct Owed {
    pub standing: Standing,
    pub due: Date,
    /// What is left to pay, where the balance beside it is another amount.
    pub left: Option<Amount>,
}

pub struct Holder {
    pub account: String,
    /// Its name without its group's.
    pub short: String,
    /// The `name:` it was given, unless that is what `short` says.
    pub title: String,
    /// Its card's, when it is drawn as one: which of four patterns, and the letter on it.
    pub pattern: usize,
    pub letter: String,
    pub holds: Vec<Amount>,
    /// Kept as credits and read with the other sign: what is owed.
    pub debt: bool,
    pub closed: bool,
    /// Open, and nothing in it.
    pub empty: bool,
    pub card: bool,
    pub bill: Option<Owed>,
}

pub struct Group {
    /// `Assets:Bank`, or the root.
    pub id: String,
    pub root: Option<Root>,
    /// The root as the ledger writes it.
    pub root_name: String,
    /// What the group under the root is called; empty for a root.
    pub part: String,
    /// The picture and colour it was given, if any.
    pub symbol: String,
    pub color: &'static str,
    /// The picture that goes with its name.
    pub picture: &'static str,
    /// Of what one has or owes, and so with a look of its own.
    pub own: bool,
    /// The colour of its cards: its own, or always the same one. Empty for what comes and goes.
    pub face: &'static str,
    pub accounts: Vec<Holder>,
}

#[derive(Default)]
pub struct Accounts {
    pub groups: Vec<Group>,
    /// Used and never opened, with the first day.
    pub unopened: Vec<(String, Date)>,
    pub closed: usize,
    pub empty: usize,
}

/// A number that is always the same for a name (FNV-1a).
fn number(name: &str) -> usize {
    let mut h = 0x811c_9dc5_u32;
    for b in name.bytes() {
        h = (h ^ u32::from(b)).wrapping_mul(0x0100_0193);
    }
    (h >> 8) as usize
}

/// What each account holds at the end of `today`, by currency.
fn held<'a>(f: &Figures<'a>) -> HashMap<&'a str, BTreeMap<&'a str, Decimal>> {
    let mut held: HashMap<&str, BTreeMap<&str, Decimal>> = HashMap::new();
    for d in &f.ledger.directives {
        let Kind::Transaction { postings, .. } = &d.kind else {
            continue;
        };
        if d.date > f.today {
            break;
        }
        for p in postings {
            let Some(u) = &p.units else { continue };
            if let (Some(n), Some(c)) = (u.number.as_option(), u.currency.as_option()) {
                let sum = held.entry(&p.account).or_default();
                let sum = sum.entry(c).or_insert(Decimal::ZERO);
                *sum = *sum + *n;
            }
        }
    }
    held
}

pub fn accounts(f: &Figures, whole: &Whole) -> Accounts {
    let mut page = Accounts::default();
    let directives = &f.ledger.directives;
    let cards: Vec<Card> = whole.cards(f.today);
    let held = held(f);
    let all = terms::accounts(directives);
    let names: HashMap<&str, String> = (all.iter())
        .map(|a| (a.name, said(a.meta.get(terms::NAME))))
        .collect();
    let roots = f.ledger.options.root_names();
    let [assets, liabilities, ..] = roots;
    for a in &all {
        let own = is_under(a.name, assets) || is_under(a.name, liabilities);
        let id = if own {
            a.name.splitn(3, ':').take(2).collect::<Vec<_>>().join(":")
        } else {
            a.name.split(':').next().unwrap_or("").to_owned()
        };
        let closed = !a.open_on(f.today);
        page.closed += usize::from(closed);
        let title = names.get(a.name).cloned().unwrap_or_default();
        let leaf = a.name.rsplit(':').next().unwrap_or("");
        let called = if title.is_empty() { leaf } else { &title };
        let letter = called.chars().next().map_or(String::new(), String::from);
        let credit = f.credit(a.name);
        let holds: Vec<Amount> = (held.get(a.name).into_iter().flatten())
            .filter(|(_, n)| own && !n.is_zero())
            .map(|(c, n)| f.amount(f.read(*n, credit), c))
            .collect();
        let card = cards.iter().find(|c| c.account == a.name);
        let owed = card.filter(|c| c.standing(f.today) != Standing::Settled);
        let bill = owed.map(|c| {
            let sum = held.get(a.name).and_then(|h| h.get(&*c.currency));
            let same = sum.is_some_and(|n| -*n == c.left());
            Owed {
                standing: c.standing(f.today),
                due: c.due,
                left: (!same).then(|| f.amount(c.left(), &c.currency)),
            }
        });
        // a card with a bill to pay is never out of sight, whatever its own balance
        let empty = own && !closed && holds.is_empty() && bill.is_none();
        page.empty += usize::from(empty);
        let rest = a.name.strip_prefix(&*id).and_then(|r| r.strip_prefix(':'));
        // N26, called N26, is said once
        let title = if Some(title.as_str()) == rest {
            String::new()
        } else {
            title
        };
        let one = Holder {
            short: rest.unwrap_or(leaf).to_owned(),
            account: a.name.to_owned(),
            pattern: number(a.name) % 4,
            letter,
            title,
            holds,
            debt: is_under(a.name, liabilities) && f.turned(credit),
            closed,
            empty,
            card: card.is_some(),
            bill,
        };
        if let Some(g) = page.groups.iter_mut().find(|g| g.id == id) {
            g.accounts.push(one);
            continue;
        }
        page.groups.push(group(f, whole, id, own, one));
    }
    // what one has and owes before what comes and goes
    page.groups
        .sort_by_key(|g| roots.iter().position(|r| *r == g.root_name));
    let mut unopened: BTreeMap<&str, Date> = BTreeMap::new();
    for d in directives {
        if let Kind::Transaction { postings, .. } = &d.kind {
            for p in postings {
                if !names.contains_key(&*p.account) {
                    unopened.entry(&p.account).or_insert(d.date);
                }
            }
        }
    }
    let unopened = unopened.into_iter();
    page.unopened = unopened.map(|(a, d)| (a.to_owned(), d)).collect();
    page
}

fn group(f: &Figures, whole: &Whole, id: String, own: bool, first: Holder) -> Group {
    let [_, liabilities, ..] = f.ledger.options.root_names();
    let (root_name, part) = id.split_once(':').unwrap_or((&id, ""));
    let root = f.root(root_name);
    let known = match part {
        // what the state keeps for one is no fee paid to it
        "Government" if root == Some(Root::Assets) => Some("社保医保"),
        _ => icons::chinese(part),
    };
    let known = known.filter(|_| f.lang == Lang::Zh);
    let usual = if is_under(&id, liabilities) {
        "credit-card"
    } else {
        "landmark"
    };
    let symbol = whole.settings.style_of("icons", &id).unwrap_or("");
    let color = whole.settings.style_of("colors", &id).unwrap_or("");
    let color = COLORS.iter().find(|c| **c == color).copied();
    Group {
        root,
        root_name: root_name.to_owned(),
        part: known.unwrap_or(part).to_owned(),
        symbol: symbol.to_owned(),
        color: color.unwrap_or(""),
        picture: icons::of_symbol(symbol).unwrap_or_else(|| icons::picture(&id, usual)),
        own,
        face: match color {
            _ if !own => "",
            Some(c) => c,
            None => COLORS[number(&id) % COLORS.len()],
        },
        accounts: vec![first],
        id,
    }
}

/// A card's latest bill.
pub struct Bill {
    pub standing: Standing,
    pub closed: Date,
    pub due: Date,
    /// Whether the days, and the least to pay, are worked out rather than written.
    pub due_guessed: bool,
    pub least_guessed: bool,
    pub billed: Amount,
    pub left: Amount,
    pub least_left: Amount,
    pub paid: Amount,
    pub unbilled: Amount,
    /// What of the limit is free.
    pub free: Option<Amount>,
}

pub fn bill(f: &Figures, c: &Card) -> Bill {
    let a = |n| f.amount(n, &c.currency);
    Bill {
        standing: c.standing(f.today),
        closed: c.closed,
        due: c.due,
        due_guessed: c.due_guessed,
        least_guessed: c.least_guessed,
        billed: a(c.billed),
        left: a(c.left()),
        least_left: a(c.least_left()),
        paid: a(c.paid),
        unbilled: a(c.unbilled),
        free: c.limit.map(|l| a(l - c.owed)),
    }
}
