//! What others owe (docs/daily.md): advances to claim, the claims and the sheet of one, and money between people and
//! with an employer.

use std::collections::BTreeSet;
use std::sync::Arc;

use adzuki_core::data::{Directive, Kind, MetaValue, Posting};
use adzuki_core::{Date, Decimal};
use adzuki_dues::Sums;
use adzuki_dues::claims::{self as claim, Advance, Batch, Claims, Line};
use adzuki_dues::people::{Accounts, Difference, Person, employer, people};
use adzuki_dues::settle;
use adzuki_engine::Parsed;

/// A claim or petty cash, in one currency.
pub struct Open {
    pub of: Batch,
    /// Where petty cash that is left came in; empty else.
    pub into: String,
}

impl Open {
    /// Something is still to come back.
    pub fn owed(&self) -> bool {
        !self.of.settled() && !self.of.open().is_sign_negative()
    }

    /// Petty cash not spent yet.
    pub fn left(&self) -> bool {
        !self.of.settled() && self.of.open().is_sign_negative() && self.of.float()
    }
}

pub struct Claiming {
    /// What no claim has yet, and what it comes to.
    pub waiting: Vec<Advance>,
    pub totals: Sums,
    /// What waits for too long to be listed.
    pub older: Sums,
    pub batches: Vec<Open>,
    /// A link for a new claim, of today.
    pub next: String,
    /// Who paid last, and where it came in.
    pub payer: String,
    pub into: String,
}

fn add(to: &mut Sums, currency: &str, n: Decimal) {
    match to.iter_mut().find(|(c, _)| c == currency) {
        Some((_, sum)) => *sum = *sum + n,
        None => to.push((currency.to_owned(), n)),
    }
}

/// The claims on `accounts`, of a ledger read whole.
pub fn claiming(ledger: &Parsed, accounts: &[String], today: Date) -> Claiming {
    let entries = &ledger.directives;
    let all = Claims::read(entries, accounts, today);
    let mut totals = Sums::new();
    for a in &all.waiting {
        add(&mut totals, &a.currency, a.number);
    }
    let (payer, into) = last_payment(entries, accounts, ledger.options.root_names()[0]);
    let batch = |b: Batch| Open {
        into: if !b.settled() && b.float() {
            came_into(entries, accounts, &b.link).unwrap_or_else(|| into.clone())
        } else {
            String::new()
        },
        of: b,
    };
    Claiming {
        batches: all.batches.into_iter().map(batch).collect(),
        waiting: all.waiting,
        totals,
        older: all.older,
        next: next_link(entries, today),
        payer,
        into,
    }
}

pub struct SheetLine<'a> {
    pub line: Line,
    /// Its documents, each by its whole path.
    pub documents: Vec<&'a str>,
    /// Petty cash handed back: neither spent nor paid to you.
    pub returned: bool,
}

/// What is under one claim's link.
pub struct Sheet<'a> {
    pub payer: String,
    /// What was paid in advance, and what it comes to; then the money that came back.
    pub lines: Vec<SheetLine<'a>>,
    pub totals: Sums,
    pub back: Vec<SheetLine<'a>>,
    /// Each document once, with the first entry it belongs to; then the claim's own.
    pub documents: Vec<(Option<usize>, &'a str)>,
}

/// The sheet of `link`; none when nothing is under it. `files` are the ledger's documents: each one's account and its
/// whole path.
pub fn sheet<'a>(
    ledger: &'a Parsed,
    files: &'a [(String, String)],
    accounts: &[String],
    link: &str,
) -> Option<Sheet<'a>> {
    let mut out = Sheet {
        payer: String::new(),
        lines: Vec::new(),
        totals: Sums::new(),
        back: Vec::new(),
        documents: Vec::new(),
    };
    let mut seen = BTreeSet::new();
    let [.., income, expenses] = ledger.options.root_names();
    let all = claim::sheet(&ledger.directives, accounts, [income, expenses], link);
    let payee = |l: &Line| match &ledger.directives[l.entry].kind {
        Kind::Transaction { payee, .. } => payee.clone().unwrap_or_default(),
        _ => String::new(),
    };
    let handed: Vec<String> = all.iter().filter(|l| l.back).map(payee).collect();
    for mut l in all {
        // money given to who handed the petty cash over, for nothing named
        let returned = link.starts_with("float-")
            && !l.back
            && !l.number.is_sign_negative()
            && l.category.is_none()
            && l.voucher.is_none()
            && handed.contains(&payee(&l));
        if returned {
            (l.back, l.number) = (true, -l.number);
        }
        let own = documents(ledger, files, &ledger.directives[l.entry]);
        let new = own.iter().filter(|f| seen.insert(**f));
        (out.documents).extend(new.map(|f| (Some(l.entry), *f)));
        let list = if l.back {
            if out.payer.is_empty() {
                out.payer = payee(&l);
            }
            &mut out.back
        } else {
            add(&mut out.totals, &l.currency, l.number);
            &mut out.lines
        };
        list.push(SheetLine {
            line: l,
            documents: own,
            returned,
        });
    }
    let whole = with_link(ledger, |l| l == link);
    let new = whole.into_iter().filter(|f| seen.insert(*f));
    out.documents.extend(new.map(|f| (None, f)));
    (!out.lines.is_empty() || !out.back.is_empty()).then_some(out)
}

fn with_link(ledger: &Parsed, fits: impl Fn(&str) -> bool) -> Vec<&str> {
    let all = ledger.directives.iter();
    all.filter_map(|d| match &d.kind {
        Kind::Document {
            filename, links, ..
        } if links.iter().any(|l| fits(l)) => Some(&**filename),
        _ => None,
    })
    .collect()
}

/// A transaction's own documents: those it names, and those with one of its links. A link that ties a group together
/// (a claim, petty cash, refunds, a subscription, a month's pay) doesn't make a document this one's.
pub fn documents<'a>(
    ledger: &'a Parsed,
    files: &'a [(String, String)],
    d: &Directive,
) -> Vec<&'a str> {
    const GROUPS: [&str; 5] = ["reimburse", "float-", "refund", "sub-", "salary-"];
    let Kind::Transaction {
        links, postings, ..
    } = &d.kind
    else {
        return Vec::new();
    };
    let own = |l: &str| links.contains(l) && !GROUPS.iter().any(|g| l.starts_with(g));
    let mut out = with_link(ledger, own);
    let accounts: Vec<&str> = postings.iter().map(|p| &*p.account).collect();
    let metas = std::iter::once(&d.meta).chain(postings.iter().filter_map(|p| p.meta.as_ref()));
    for (k, v) in metas.flat_map(|m| &m.entries) {
        if let (true, MetaValue::Str(s)) = (k.starts_with("document"), v) {
            out.extend(adzuki_papers::named(files, s, &d.meta.file, &accounts));
        }
    }
    let mut seen = BTreeSet::new();
    out.retain(|f| seen.insert(*f));
    out
}

/// Who paid last, and where it came in.
fn last_payment(entries: &[Arc<Directive>], accounts: &[String], assets: &str) -> (String, String) {
    let found = entries.iter().rev().find_map(|d| {
        let Kind::Transaction {
            payee,
            tags,
            postings,
            ..
        } = &d.kind
        else {
            return None;
        };
        let into = postings.iter().find(|p| {
            let n = p.units.as_ref().and_then(|u| u.number.as_option());
            !accounts.contains(&p.account)
                && (p.account.strip_prefix(assets)).is_some_and(|r| r.starts_with(':'))
                && n.is_some_and(|n| !n.is_sign_negative())
        })?;
        (tags.contains("reimbursement"))
            .then(|| (payee.clone().unwrap_or_default(), into.account.clone()))
    });
    found.unwrap_or_default()
}

/// The account petty cash came into.
fn came_into(entries: &[Arc<Directive>], accounts: &[String], link: &str) -> Option<String> {
    entries.iter().rev().find_map(|d| {
        let Kind::Transaction {
            links, postings, ..
        } = &d.kind
        else {
            return None;
        };
        let less = |n: &Decimal| n.is_sign_negative() && !n.is_zero();
        let number = |p: &Posting| p.units.as_ref().and_then(|u| u.number.as_option()).copied();
        let mine = |p: &&Posting| accounts.contains(&p.account);
        let handed = |p: &Posting| number(p).is_some_and(|n| less(&n));
        (links.contains(link) && postings.iter().filter(mine).any(handed)).then_some(())?;
        let into = postings.iter().find(|p| !mine(p) && !handed(p))?;
        Some(into.account.clone())
    })
}

/// A link for a new claim, of today.
fn next_link(entries: &[Arc<Directive>], today: Date) -> String {
    let day = today.to_string().replace('-', "");
    let used = |l: &String| {
        let has = |d: &Arc<Directive>| matches!(&d.kind, Kind::Transaction { links, .. } if links.contains(l));
        entries.iter().any(has)
    };
    let first = format!("reimburse-{day}");
    let more = (2..).map(|i| format!("{first}-{i}"));
    std::iter::once(first.clone())
        .chain(more)
        .find(|l| !used(l))
        .expect("one of them is free")
}

/// What is open with an employer for a month's pay, and where that month's came in.
pub fn months(ledger: &Parsed, account: &str) -> Vec<(Difference, String)> {
    let entries = &ledger.directives;
    let roots = ledger.options.root_names();
    let into = |d: &Difference| settle::paid(entries, d.link.as_deref(), account, roots).1;
    let all = employer(entries, account).into_iter();
    all.map(|d| (into(&d), d)).map(|(i, d)| (d, i)).collect()
}

/// Someone money was lent to or borrowed from.
pub struct Theirs {
    pub person: Person,
    /// What they owe, and what is owed to them, both above zero.
    pub owes: Sums,
    pub owed: Sums,
}

pub fn everyone(ledger: &Parsed, accounts: &Accounts) -> Vec<Theirs> {
    let one = |person: Person| {
        let net = person.net.iter().cloned();
        let (owed, owes): (Sums, Sums) = net.partition(|(_, n)| n.is_sign_negative());
        Theirs {
            person,
            owes,
            owed: owed.into_iter().map(|(c, n)| (c, -n)).collect(),
        }
    };
    let all = people(&ledger.directives, accounts).into_iter();
    all.map(one).collect()
}
