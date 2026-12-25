//! Money between people. What was paid for or lent to someone is on one receivable account, each posting saying who
//! with `person:`; what was borrowed is on an account of theirs under the loans account, its `name:` who they are.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use adzuki_core::data::{Directive, Kind, Meta, Posting};
use adzuki_core::{Date, Decimal};
use adzuki_edit::intent::{NewPosting, NewTxn, quoted};
use adzuki_report::cashflow::named_accounts;

use crate::{Sums, add, last_part, said, under, units};

pub const PERSON: &str = "person";

/// The accounts of money between people, as the ledger names them.
#[derive(Clone, Debug, Default)]
pub struct Accounts {
    pub receivable: Option<String>,
    pub loans: Option<String>,
    /// What an employer paid short or over.
    pub employer: Option<String>,
}

impl Accounts {
    pub fn read(entries: &[Arc<Directive>]) -> Self {
        let one = |key| {
            named_accounts(entries.iter().map(|d| &**d), key)
                .into_iter()
                .next()
        };
        Self {
            receivable: one("people"),
            loans: one("loans"),
            employer: one("employer"),
        }
    }

    /// Whether money between people has a place.
    pub fn any(&self) -> bool {
        self.receivable.is_some() || self.loans.is_some()
    }
}

#[derive(Clone, Debug, Default)]
pub struct Person {
    /// Empty for what names nobody.
    pub name: String,
    /// What they owe; less than nothing is owed to them.
    pub net: Sums,
    /// Their transactions, latest first: which of the entries, and what each came to.
    pub entries: Vec<(usize, Sums)>,
    /// Their loan account, an open one if there is.
    pub loan: Option<String>,
    pub last: Option<Date>,
}

impl Person {
    pub fn settled(&self) -> bool {
        self.net.is_empty()
    }
}

/// The names given to accounts and whether they are closed.
struct Names<'a> {
    open: HashMap<&'a str, &'a Meta>,
    closed: Vec<&'a str>,
}

impl<'a> Names<'a> {
    fn read(entries: &'a [Arc<Directive>]) -> Self {
        let mut out = Self {
            open: HashMap::new(),
            closed: Vec::new(),
        };
        for d in entries {
            match &d.kind {
                Kind::Open { account, .. } => {
                    out.open.insert(account, &d.meta);
                }
                Kind::Close { account } => out.closed.push(account),
                _ => {}
            }
        }
        out
    }

    fn of(&self, account: &str) -> Option<&'a str> {
        said(self.open.get(account)?.get("name"))
    }
}

/// Their account under the loans one, without what is below it.
fn theirs<'a>(account: &'a str, loans: &str) -> Option<&'a str> {
    let rest = account.strip_prefix(loans)?.strip_prefix(':')?;
    let key = rest.split(':').next()?;
    Some(&account[..loans.len() + 1 + key.len()])
}

fn who<'a>(p: &'a Posting, accounts: &Accounts, names: &Names<'a>) -> Option<&'a str> {
    if let Some(r) = &accounts.receivable
        && under(&p.account, r)
    {
        return Some(match said(p.meta_get(PERSON)) {
            Some(n) => n,
            None if p.account == *r => "",
            None => names.of(&p.account).unwrap_or(last_part(&p.account)),
        });
    }
    let own = theirs(&p.account, accounts.loans.as_deref()?)?;
    Some(names.of(own).unwrap_or(last_part(own)))
}

/// Everyone, who still owes or is owed first, then the latest.
pub fn people(entries: &[Arc<Directive>], accounts: &Accounts) -> Vec<Person> {
    let names = Names::read(entries);
    let mut all: BTreeMap<&str, Person> = BTreeMap::new();
    if let Some(loans) = &accounts.loans {
        let mut own: Vec<&str> = names.open.keys().copied().collect();
        own.sort_unstable();
        for a in own {
            let Some(person) = theirs(a, loans) else {
                continue;
            };
            let name = names.of(person).unwrap_or(last_part(person));
            let p = all.entry(name).or_default();
            let gone = |a: &str| names.closed.contains(&a);
            if p.loan.as_deref().is_none_or(|had| gone(had) && !gone(a)) {
                p.loan = Some(a.to_owned());
            }
        }
    }
    for (i, d) in entries.iter().enumerate() {
        let Kind::Transaction { postings, .. } = &d.kind else {
            continue;
        };
        let mut here: Vec<(&str, Sums)> = Vec::new();
        for p in postings {
            let Some(name) = who(p, accounts, &names) else {
                continue;
            };
            let Some((n, c)) = units(p) else {
                continue;
            };
            let at = here.iter().position(|(x, _)| *x == name);
            let at = at.unwrap_or_else(|| {
                here.push((name, Sums::new()));
                here.len() - 1
            });
            add(&mut here[at].1, c, n);
        }
        for (name, sums) in here {
            let p = all.entry(name).or_default();
            for (c, n) in &sums {
                add(&mut p.net, c, *n);
            }
            p.entries.push((i, sums));
            p.last = Some(d.date);
        }
    }
    let mut out: Vec<Person> = (all.into_iter())
        .map(|(name, mut p)| {
            name.clone_into(&mut p.name);
            p.net.retain(|(_, n)| !n.is_zero());
            p.entries.reverse();
            p
        })
        .collect();
    out.sort_by_key(|p| (p.settled(), std::cmp::Reverse(p.last)));
    out
}

/// What is open with an employer for one month's pay, or for what names no month.
#[derive(Clone, Debug)]
pub struct Difference {
    /// The month's `^salary-…`.
    pub link: Option<String>,
    pub currency: String,
    /// More than nothing is owed by them.
    pub number: Decimal,
    pub last: Date,
}

/// The months not settled with an employer, in the order they came up. A payment that names several months closes the
/// one it equals, or else goes to the first.
pub fn employer(entries: &[Arc<Directive>], account: &str) -> Vec<Difference> {
    let mut out: Vec<Difference> = Vec::new();
    for d in entries {
        let Kind::Transaction {
            links, postings, ..
        } = &d.kind
        else {
            continue;
        };
        let mut months: Vec<&String> = links.iter().filter(|l| l.starts_with("salary-")).collect();
        months.sort_unstable();
        let mut closed: Vec<&String> = Vec::new();
        for p in postings.iter().filter(|p| under(&p.account, account)) {
            let Some((n, c)) = units(p) else {
                continue;
            };
            let closes = |l: &&&String| {
                let of = |x: &&Difference| x.link.as_ref() == Some(**l) && x.currency == c;
                !closed.contains(*l)
                    && out
                        .iter()
                        .find(of)
                        .is_some_and(|x| (x.number + n).is_zero())
            };
            let exact = (months.len() > 1)
                .then(|| months.iter().find(closes))
                .flatten();
            closed.extend(exact);
            let link = exact.or(months.first()).map(|l| (*l).clone());
            match out.iter_mut().find(|x| x.link == link && x.currency == c) {
                Some(x) => (x.number, x.last) = (x.number + n, d.date),
                None => out.push(Difference {
                    link,
                    currency: c.to_owned(),
                    number: n,
                    last: d.date,
                }),
            }
        }
    }
    out.retain(|x| !x.number.is_zero());
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Deal {
    /// Money goes to them, and they owe it.
    Lend,
    /// They pay it back.
    Collect,
    /// Money comes from them, and is owed.
    Borrow,
    /// It is paid back to them.
    Repay,
}

#[derive(Clone, Debug)]
pub struct Loan {
    pub deal: Deal,
    pub date: Date,
    pub name: String,
    pub number: Decimal,
    pub currency: String,
    /// The account the money leaves or comes into.
    pub account: String,
    pub narration: String,
    /// The last part of a new loan account.
    pub key: String,
}

/// Why a loan can't be written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lacks {
    /// The ledger doesn't name the account.
    Receivable,
    Loans,
    /// They have no loan account, and their name can't be the last part of one.
    Key,
    /// That account is someone else's.
    Taken,
}

/// `name` as the last part of an account, if its letters are all ASCII.
pub fn part_of(name: &str) -> Option<String> {
    if !name.is_ascii() {
        return None;
    }
    let words = name.split(|c: char| !c.is_ascii_alphanumeric());
    let part: String = (words.filter(|w| !w.is_empty()))
        .map(|w| w[..1].to_uppercase() + &w[1..])
        .collect();
    (!part.is_empty()).then_some(part)
}

impl Loan {
    /// The transaction, after the `open` of an account the ledger lacks.
    pub fn write(
        &self,
        entries: &[Arc<Directive>],
        accounts: &Accounts,
    ) -> Result<(Option<(String, String)>, NewTxn), Lacks> {
        let names = Names::read(entries);
        let out = matches!(self.deal, Deal::Lend | Deal::Repay);
        let theirs = if out { self.number } else { -self.number };
        let mut meta = Vec::new();
        let (account, name) = if matches!(self.deal, Deal::Lend | Deal::Collect) {
            meta.push((PERSON.to_owned(), quoted(&self.name)));
            let account = accounts.receivable.clone().ok_or(Lacks::Receivable)?;
            (account, None)
        } else {
            let known = people(entries, accounts);
            let had = known.into_iter().find(|p| p.name == self.name);
            let key = || match self.key.trim() {
                "" => part_of(&self.name),
                key => part_of(key).filter(|k| k == key),
            };
            match had.and_then(|p| p.loan) {
                Some(a) => (a, None),
                None => {
                    let loans = accounts.loans.as_ref().ok_or(Lacks::Loans)?;
                    let key = key().ok_or(Lacks::Key)?;
                    let name = (key != self.name).then(|| self.name.clone());
                    let account = format!("{loans}:{key}");
                    if names.open.contains_key(account.as_str()) {
                        return Err(Lacks::Taken);
                    }
                    (account, name)
                }
            }
        };
        let open = (!names.open.contains_key(account.as_str())).then(|| {
            let name = name.map_or(String::new(), |n| format!("  name: {}\n", quoted(&n)));
            (
                account.clone(),
                format!("{} open {account}\n{name}", self.date),
            )
        });
        let post = |account: String, n: Decimal, meta| NewPosting {
            account,
            units: Some((n, self.currency.clone())),
            meta,
            ..Default::default()
        };
        let txn = NewTxn {
            payee: Some(self.name.clone()),
            postings: vec![
                post(account, theirs, meta),
                post(self.account.clone(), -theirs, Vec::new()),
            ],
            ..NewTxn::new(self.date, self.narration.clone())
        };
        Ok((open, txn))
    }
}
