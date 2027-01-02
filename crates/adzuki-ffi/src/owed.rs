//! The payees, what others owe, pay and the documents for an app: the same numbers as Rava's.

use std::collections::BTreeSet;

use adzuki_core::data::{Directive, Kind};
use adzuki_core::{Date, Decimal};
use adzuki_dues::claims::Advance;
use adzuki_settings::Settings;
use adzuki_view::figures::{self, Figures};
use adzuki_view::statement::{filtered, filters};
use adzuki_view::{owed as view, pay, payees as paid};

use crate::journal::conversion;
use crate::overview::PageEntry;
use crate::snapshot::{
    LedgerSnapshot, PageAmount, PageLanguage, StatementProblem, StatementQuery, count, figure,
    figures,
};

/// An entry as a row names it.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct OwedEntry {
    pub entry: PageEntry,
    pub payee: String,
    pub narration: String,
}

/// What went to a payee and came from it, in a month or with one entry.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PayeeFlow {
    /// `2026-07` of a month, or the entry's day.
    pub date: String,
    /// The entry, if it is of one, and what that says.
    pub entry: Option<PageEntry>,
    pub narration: String,
    pub spent: Vec<PageAmount>,
    pub received: Vec<PageAmount>,
    pub count: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PagePayee {
    pub name: String,
    /// The filter that finds its entries; empty when there can be none.
    pub filter: String,
    pub spent: Vec<PageAmount>,
    pub received: Vec<PageAmount>,
    pub count: u32,
    pub last: String,
    /// The first month first.
    pub months: Vec<PayeeFlow>,
    /// The last entries, the latest first.
    pub recent: Vec<PayeeFlow>,
}

/// An advance no claim has yet.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ClaimAdvance {
    pub entry: OwedEntry,
    pub category: String,
    pub voucher: String,
    pub amount: PageAmount,
}

/// A claim or petty cash, in one currency.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ClaimBatch {
    pub link: String,
    pub petty_cash: bool,
    pub first: String,
    pub last: String,
    pub payer: String,
    pub count: u32,
    pub advanced: PageAmount,
    pub received: PageAmount,
    pub open: PageAmount,
    pub settled: bool,
    /// Something is still to come back.
    pub owed: bool,
    /// Petty cash not spent yet, and where that came in.
    pub left: bool,
    pub into: String,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PageClaims {
    /// The claims accounts; with none there is nothing to claim on.
    pub accounts: Vec<String>,
    pub waiting: Vec<ClaimAdvance>,
    pub totals: Vec<PageAmount>,
    /// What waits for too long to be listed.
    pub older: Vec<PageAmount>,
    pub batches: Vec<ClaimBatch>,
    /// A link for a new claim, of today.
    pub next: String,
    /// Who paid last, and where it came in.
    pub payer: String,
    pub into: String,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ClaimLine {
    pub entry: OwedEntry,
    /// What it was paid with.
    pub other: String,
    pub category: String,
    /// What it would be for, when that isn't written.
    pub usual: String,
    pub voucher: String,
    /// Its documents, each by its whole path.
    pub documents: Vec<String>,
    /// What it was for can be filled in.
    pub fill: bool,
    /// Petty cash handed back.
    pub returned: bool,
    pub amount: PageAmount,
}

/// A document of a claim, with the first entry it belongs to; the claim's own has none.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ClaimDocument {
    pub path: String,
    pub entry: Option<OwedEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ClaimSheet {
    pub payer: String,
    pub lines: Vec<ClaimLine>,
    pub totals: Vec<PageAmount>,
    /// The money that came back.
    pub back: Vec<ClaimLine>,
    pub documents: Vec<ClaimDocument>,
}

/// What is open with an employer for one month's pay.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct EmployerMonth {
    /// Empty when no month is named.
    pub link: String,
    pub last: String,
    /// They were paid too much.
    pub owed: bool,
    /// Above zero.
    pub amount: PageAmount,
    /// Where that month's pay came in.
    pub into: String,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PersonEntry {
    pub entry: OwedEntry,
    pub amounts: Vec<PageAmount>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PagePerson {
    /// Empty for those nobody named.
    pub name: String,
    pub settled: bool,
    /// What they owe, and what is owed to them.
    pub owes: Vec<PageAmount>,
    pub owed: Vec<PageAmount>,
    pub last: String,
    /// The latest first.
    pub entries: Vec<PersonEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PagePeople {
    /// Whether the ledger has accounts of money between people.
    pub lending: bool,
    pub employer: Vec<EmployerMonth>,
    pub people: Vec<PagePerson>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PayslipItem {
    pub name: String,
    pub account: String,
    pub deduct: bool,
    /// What a new month begins with, as it is typed.
    pub value: String,
}

/// An employer's payslip, as a new month begins with it.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PagePayslip {
    pub employer: String,
    /// The day of the last pay.
    pub last: String,
    pub month: String,
    pub days: String,
    pub into: String,
    /// The middle of its link, if there is one.
    pub slug: String,
    pub items: Vec<PayslipItem>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PayEarned {
    pub name: String,
    pub amounts: Vec<PageAmount>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PayYear {
    pub year: i32,
    pub months: u32,
    pub gross: Vec<PageAmount>,
    pub earned: Vec<PayEarned>,
    /// Below zero: what was taken off, and the tax.
    pub deducted: Vec<PageAmount>,
    pub tax: Vec<PageAmount>,
    pub net: Vec<PageAmount>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PagePay {
    pub slips: Vec<PagePayslip>,
    /// The latest first.
    pub years: Vec<PayYear>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PageDocument {
    pub path: String,
    pub name: String,
    pub date: String,
    pub account: String,
    pub label: String,
    pub tags: Vec<String>,
    pub links: Vec<String>,
    /// The entries it belongs to.
    pub entries: Vec<OwedEntry>,
}

fn sums(of: &Figures, all: &adzuki_dues::Sums) -> Vec<PageAmount> {
    let one = |(c, n): &(String, Decimal)| figure(&of.amount(*n, c));
    all.iter().map(one).collect()
}

impl LedgerSnapshot {
    fn named(&self, i: usize) -> OwedEntry {
        let (payee, narration) = match &self.ledger.directives[i].kind {
            Kind::Transaction {
                payee, narration, ..
            } => (payee.clone().unwrap_or_default(), narration.clone()),
            _ => Default::default(),
        };
        OwedEntry {
            entry: self.entry(i),
            payee,
            narration,
        }
    }

    fn claim_line(&self, of: &Figures, l: view::SheetLine) -> ClaimLine {
        let (x, returned) = (l.line, l.returned);
        let last = |a: String| a.rsplit(':').next().unwrap_or("").to_owned();
        ClaimLine {
            entry: self.named(x.entry),
            other: x.other.map(last).unwrap_or_default(),
            category: x.category.unwrap_or_default(),
            usual: x.usual.unwrap_or_default(),
            voucher: x.voucher.unwrap_or_default(),
            documents: l.documents.into_iter().map(str::to_owned).collect(),
            fill: !x.number.is_sign_negative(),
            returned,
            amount: figure(&of.amount(x.number, &x.currency)),
        }
    }

    /// The documents, each one's account and its whole path.
    fn files(&self) -> Vec<(String, String)> {
        let file = |d: &std::sync::Arc<Directive>| match &d.kind {
            Kind::Document {
                account, filename, ..
            } => Some((account.clone(), filename.clone())),
            _ => None,
        };
        self.ledger.directives.iter().filter_map(file).collect()
    }
}

fn entry_of(d: &Directive) -> PageEntry {
    PageEntry {
        file: d.meta.file.to_string(),
        line: d.meta.line,
        date: d.date.to_string(),
    }
}

fn flow(x: paid::Flow, month: bool) -> PayeeFlow {
    let d = x.entry;
    let (date, entry, narration) = if month {
        let month = format!("{:04}-{:02}", d.date.year, d.date.month);
        (month, None, String::new())
    } else {
        let said = match &d.kind {
            Kind::Transaction { narration, .. } => narration.clone(),
            _ => String::new(),
        };
        (d.date.to_string(), Some(entry_of(d)), said)
    };
    PayeeFlow {
        date,
        entry,
        narration,
        spent: figures(&x.spent),
        received: figures(&x.received),
        count: count(x.count),
    }
}

fn day(d: Option<Date>) -> String {
    d.map_or_else(String::new, |d| d.to_string())
}

fn slip(s: pay::Slip) -> PagePayslip {
    let items = s.t.items.into_iter().zip(s.values);
    PagePayslip {
        employer: s.t.employer,
        last: s.last,
        month: s.month,
        days: s.days,
        into: s.into,
        slug: s.known,
        items: items
            .map(|(i, value)| PayslipItem {
                name: i.name,
                account: i.account,
                deduct: i.deduct,
                value,
            })
            .collect(),
    }
}

fn year(y: pay::Year) -> PayYear {
    let earned = |(name, a): (String, Vec<figures::Amount>)| PayEarned {
        name,
        amounts: figures(&a),
    };
    PayYear {
        year: y.year,
        months: count(y.months),
        gross: figures(&y.gross),
        earned: y.earned.into_iter().map(earned).collect(),
        deducted: figures(&y.off),
        tax: figures(&y.tax),
        net: figures(&y.net),
    }
}

#[uniffi::export]
impl LedgerSnapshot {
    /// Everyone paid in the period, where most was spent first. `settings` is the text of `ledger-x.json`.
    pub fn payees(
        &self,
        query: StatementQuery,
        settings: Option<String>,
        language: PageLanguage,
        today: String,
    ) -> Result<Vec<PagePayee>, StatementProblem> {
        let today = self.day(today)?;
        let settings = Settings::from_text(settings);
        let only = filters(&query.account, &query.filter)?;
        let f = filtered(&self.ledger, self.facts(), &query.time, &only, today)?;
        let of = self.whole_figures(language, today);
        let conversion = conversion(&query.conversion);
        let one = |p: paid::Payee| PagePayee {
            name: p.name.to_owned(),
            filter: p.filter.unwrap_or_default(),
            spent: figures(&p.spent),
            received: figures(&p.received),
            count: count(p.count),
            last: day(p.last),
            months: p.months.into_iter().map(|x| flow(x, true)).collect(),
            recent: p.recent.into_iter().map(|x| flow(x, false)).collect(),
        };
        let all = paid::payees(&of, &f, &self.whole(&settings), &conversion, true);
        Ok(all.into_iter().map(one).collect())
    }

    /// What was paid in advance and the claims for it.
    pub fn claims(
        &self,
        settings: Option<String>,
        language: PageLanguage,
        today: String,
    ) -> Result<PageClaims, StatementProblem> {
        let today = self.day(today)?;
        let settings = Settings::from_text(settings);
        let of = self.whole_figures(language, today);
        let accounts = self.whole(&settings).claims();
        let all = view::claiming(&self.ledger, &accounts, today);
        let advance = |a: Advance| ClaimAdvance {
            entry: self.named(a.entry),
            category: a.category.unwrap_or_default(),
            voucher: a.voucher.unwrap_or_default(),
            amount: figure(&of.amount(a.number, &a.currency)),
        };
        let batch = |x: view::Open| {
            let (owed, left, b) = (x.owed(), x.left(), x.of);
            let amount = |n| figure(&of.amount(n, &b.currency));
            ClaimBatch {
                petty_cash: b.float(),
                first: b.first.to_string(),
                last: b.last.to_string(),
                count: count(b.count),
                advanced: amount(b.advanced),
                received: amount(b.received),
                open: amount(b.open()),
                settled: b.settled(),
                owed,
                left,
                into: x.into,
                payer: b.payer.unwrap_or_default(),
                link: b.link,
            }
        };
        Ok(PageClaims {
            waiting: all.waiting.into_iter().map(advance).collect(),
            totals: sums(&of, &all.totals),
            older: sums(&of, &all.older),
            batches: all.batches.into_iter().map(batch).collect(),
            next: all.next,
            payer: all.payer,
            into: all.into,
            accounts,
        })
    }

    /// What is under one claim's link; none when nothing is.
    pub fn claim(
        &self,
        link: String,
        settings: Option<String>,
        language: PageLanguage,
        today: String,
    ) -> Result<Option<ClaimSheet>, StatementProblem> {
        let today = self.day(today)?;
        let settings = Settings::from_text(settings);
        let of = self.whole_figures(language, today);
        let accounts = self.whole(&settings).claims();
        let files = self.files();
        let Some(s) = view::sheet(&self.ledger, &files, &accounts, &link) else {
            return Ok(None);
        };
        let all = |lines: Vec<view::SheetLine>| {
            let lines = lines.into_iter();
            lines.map(|l| self.claim_line(&of, l)).collect()
        };
        let document = |(i, path): (Option<usize>, &str)| ClaimDocument {
            path: path.to_owned(),
            entry: i.map(|i| self.named(i)),
        };
        Ok(Some(ClaimSheet {
            payer: s.payer,
            totals: sums(&of, &s.totals),
            lines: all(s.lines),
            back: all(s.back),
            documents: s.documents.into_iter().map(document).collect(),
        }))
    }

    /// Who owes or is owed, and what is open with an employer.
    pub fn people(
        &self,
        settings: Option<String>,
        language: PageLanguage,
        today: String,
    ) -> Result<PagePeople, StatementProblem> {
        let today = self.day(today)?;
        let settings = Settings::from_text(settings);
        let of = self.whole_figures(language, today);
        let accounts = self.whole(&settings).owing();
        let open = (accounts.employer.as_deref()).map(|a| view::months(&self.ledger, a));
        let month = |(d, into): (adzuki_dues::people::Difference, String)| EmployerMonth {
            link: d.link.unwrap_or_default(),
            last: d.last.to_string(),
            owed: d.number.is_sign_negative(),
            amount: figure(&of.amount(d.number.abs(), &d.currency)),
            into,
        };
        let person = |x: view::Theirs| {
            let p = x.person;
            let entry = |(i, all): &(usize, adzuki_dues::Sums)| PersonEntry {
                entry: self.named(*i),
                amounts: sums(&of, all),
            };
            PagePerson {
                settled: p.settled(),
                owes: sums(&of, &x.owes),
                owed: sums(&of, &x.owed),
                last: day(p.last),
                entries: p.entries.iter().map(entry).collect(),
                name: p.name,
            }
        };
        let people = view::everyone(&self.ledger, &accounts).into_iter();
        Ok(PagePeople {
            lending: accounts.any(),
            employer: open.into_iter().flatten().map(month).collect(),
            people: people.map(person).collect(),
        })
    }

    /// Pay by its payslip, and each year's; none when the ledger has nothing of it.
    pub fn pay(
        &self,
        settings: Option<String>,
        language: PageLanguage,
        today: String,
    ) -> Result<Option<PagePay>, StatementProblem> {
        let today = self.day(today)?;
        let settings = Settings::from_text(settings);
        let whole = self.whole(&settings);
        if !whole.pays() {
            return Ok(None);
        }
        let of = self.whole_figures(language, today);
        Ok(Some(PagePay {
            slips: pay::slips(&whole, today).into_iter().map(slip).collect(),
            years: pay::years(&of, &whole).into_iter().map(year).collect(),
        }))
    }

    /// The documents of the period, the latest first.
    pub fn documents(
        &self,
        query: StatementQuery,
        language: PageLanguage,
        today: String,
    ) -> Result<Vec<PageDocument>, StatementProblem> {
        let today = self.day(today)?;
        let only = filters(&query.account, &query.filter)?;
        let f = filtered(&self.ledger, self.facts(), &query.time, &only, today)?;
        let own = adzuki_papers::linked(&self.ledger.directives);
        let lang = language.lang();
        let sorted = |all: BTreeSet<String>| all.into_iter().collect::<Vec<_>>();
        let one = |d: &std::sync::Arc<Directive>| {
            let Kind::Document {
                account,
                filename,
                tags,
                links,
            } = &d.kind
            else {
                return None;
            };
            let entries = own.get(filename).into_iter().flatten();
            Some(PageDocument {
                path: filename.clone(),
                name: filename.rsplit('/').next().unwrap_or("").to_owned(),
                date: d.date.to_string(),
                account: account.clone(),
                label: self.facts().label(account, lang).to_owned(),
                tags: sorted(tags.iter().map(|t| t.to_string()).collect()),
                links: sorted(links.iter().map(|t| t.to_string()).collect()),
                entries: entries.map(|i| self.named(*i)).collect(),
            })
        };
        Ok(f.entries.iter().rev().filter_map(one).collect())
    }
}
