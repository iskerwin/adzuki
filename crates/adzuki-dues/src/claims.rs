//! Claims: what was paid for someone who pays it back, usually an employer. An advance is money put on the claims
//! account; it waits until its transaction has a claim's link, `^reimburse-…`, or petty cash's, `^float-…`. Money
//! taken off the account under the link is what came back, or the petty cash handed over.

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;
use std::sync::Arc;

use adzuki_core::data::{Directive, Kind, Posting};
use adzuki_core::{Date, Decimal};
use adzuki_edit::intent::{NewPosting, NewTxn};
use adzuki_report::cashflow::named_accounts;

use crate::{Sums, add, said, under, units};

/// The keys of a posting that say what an advance was for and what proves it.
pub const CATEGORY: &str = "category";
pub const VOUCHER: &str = "voucher";

/// After as many days an advance nobody claimed is only counted.
const OLD: i64 = 180;

pub fn is_claim(link: &str) -> bool {
    link.starts_with("reimburse")
}

pub fn is_float(link: &str) -> bool {
    link.starts_with("float-")
}

/// Whether `link` can be written as one, and is a claim's or petty cash's.
pub fn can_be(link: &str) -> bool {
    let fits = |c: char| c.is_ascii_alphanumeric() || "-_/.".contains(c);
    link.chars().all(fits) && (is_claim(link) || is_float(link))
}

/// Money on the claims account that no claim has yet.
#[derive(Clone, Debug)]
pub struct Advance {
    /// Which of the entries.
    pub entry: usize,
    pub number: Decimal,
    pub currency: String,
    pub category: Option<String>,
    pub voucher: Option<String>,
}

/// A claim or petty cash, in one currency.
#[derive(Clone, Debug)]
pub struct Batch {
    pub link: String,
    pub currency: String,
    /// Paid for them, less what was refunded.
    pub advanced: Decimal,
    /// Paid back, or handed over.
    pub received: Decimal,
    /// How many advances.
    pub count: usize,
    pub first: Date,
    pub last: Date,
    /// Who paid it back.
    pub payer: Option<String>,
}

impl Batch {
    pub fn float(&self) -> bool {
        is_float(&self.link)
    }

    /// Still owed; less than nothing is petty cash in hand.
    pub fn open(&self) -> Decimal {
        self.advanced - self.received
    }

    pub fn settled(&self) -> bool {
        self.open().is_zero()
    }
}

#[derive(Clone, Debug, Default)]
pub struct Claims {
    /// Oldest first.
    pub waiting: Vec<Advance>,
    /// What waits longer than half a year, in one sum.
    pub older: Sums,
    /// The open ones first, then the latest.
    pub batches: Vec<Batch>,
}

/// The claims accounts: the first is the one that is written to.
pub fn accounts(entries: &[Arc<Directive>]) -> Vec<String> {
    named_accounts(entries.iter().map(|d| &**d), "claims")
}

/// Where a difference between what was owed and what was paid goes.
pub fn difference(entries: &[Arc<Directive>]) -> Option<String> {
    let mut all = named_accounts(entries.iter().map(|d| &**d), "claims-difference");
    (!all.is_empty()).then(|| all.remove(0))
}

fn on(p: &Posting, accounts: &[String]) -> bool {
    accounts.iter().any(|a| under(&p.account, a))
}

impl Claims {
    pub fn read(entries: &[Arc<Directive>], accounts: &[String], today: Date) -> Self {
        let mut out = Self::default();
        let mut batches: Vec<Batch> = Vec::new();
        let mut at: HashMap<(String, String), usize> = HashMap::new();
        for (entry, d) in entries.iter().enumerate() {
            let Kind::Transaction {
                flag,
                payee,
                tags,
                links,
                postings,
                ..
            } = &d.kind
            else {
                continue;
            };
            let own = || {
                (postings.iter().filter(|p| on(p, accounts)))
                    .filter_map(|p| units(p).map(|(n, c)| (p, n, c)))
                    .filter(|(_, n, _)| !n.is_zero())
            };
            // a refund makes what was advanced less: it isn't money from who pays it back
            let refund = tags.contains("refund");
            let theirs = |l: &&String| is_claim(l) || is_float(l);
            for link in links.iter().filter(theirs) {
                for (_, n, c) in own() {
                    let key = (link.clone(), c.to_owned());
                    let i = *at.entry(key).or_insert_with(|| {
                        batches.push(Batch {
                            link: link.clone(),
                            currency: c.to_owned(),
                            advanced: Decimal::ZERO,
                            received: Decimal::ZERO,
                            count: 0,
                            first: d.date,
                            last: d.date,
                            payer: None,
                        });
                        batches.len() - 1
                    });
                    let b = &mut batches[i];
                    b.last = d.date;
                    if refund || !n.is_sign_negative() {
                        b.advanced = b.advanced + n;
                        b.count += usize::from(!refund);
                    } else {
                        b.received = b.received - n;
                        if b.payer.is_none() {
                            b.payer.clone_from(payee);
                        }
                    }
                }
            }
            // what a `pad` puts there is no one's
            if links.iter().any(|l| theirs(&l)) || *flag == 'P' {
                continue;
            }
            for (p, n, c) in own() {
                if today.ordinal() - d.date.ordinal() > OLD {
                    add(&mut out.older, c, n);
                    continue;
                }
                out.waiting.push(Advance {
                    entry,
                    number: n,
                    currency: c.to_owned(),
                    category: said(p.meta_get(CATEGORY)).map(str::to_owned),
                    voucher: said(p.meta_get(VOUCHER)).map(str::to_owned),
                });
            }
        }
        out.older.retain(|(_, n)| !n.is_zero());
        batches.sort_by(|a, b| {
            let key = |x: &Batch| (x.settled(), std::cmp::Reverse(x.last));
            (key(a), &a.link, &a.currency).cmp(&(key(b), &b.link, &b.currency))
        });
        out.batches = batches;
        out
    }
}

/// A line of a claim's sheet.
#[derive(Clone, Debug)]
pub struct Line {
    pub entry: usize,
    /// The posting on the claims account that says what it was for.
    pub posting: Range<usize>,
    /// Paid for them, a refund less than nothing; what came back is more than nothing too.
    pub number: Decimal,
    pub currency: String,
    pub back: bool,
    /// The account it was paid from, or came into.
    pub other: Option<String>,
    pub category: Option<String>,
    /// What this payee's own spending is usually put on: not said by the ledger.
    pub usual: Option<String>,
    pub voucher: Option<String>,
}

/// What is under a claim's link: each entry once a currency, the advances and the money that came back. `income` and
/// `expenses` are the ledger's names of those roots.
pub fn sheet(
    entries: &[Arc<Directive>],
    accounts: &[String],
    [income, expenses]: [&str; 2],
    link: &str,
) -> Vec<Line> {
    let mut usual: BTreeMap<&str, &str> = BTreeMap::new();
    let mut out: Vec<Line> = Vec::new();
    for (entry, d) in entries.iter().enumerate() {
        let Kind::Transaction {
            payee,
            tags,
            links,
            postings,
            ..
        } = &d.kind
        else {
            continue;
        };
        let spent = postings.iter().find(|p| under(&p.account, expenses));
        if let (Some(payee), Some(p)) = (payee, spent) {
            usual.insert(payee, &p.account);
        }
        if !links.contains(link) {
            continue;
        }
        let refund = tags.contains("refund");
        let from = out.len();
        for p in postings.iter().filter(|p| on(p, accounts)) {
            let Some((n, c)) = units(p) else {
                continue;
            };
            if n.is_zero() {
                continue;
            }
            let back = n.is_sign_negative() && !refund;
            let number = if back { -n } else { n };
            let category = said(p.meta_get(CATEGORY)).map(str::to_owned);
            let voucher = said(p.meta_get(VOUCHER)).map(str::to_owned);
            if let Some(l) = (out[from..].iter_mut()).find(|l| l.back == back && l.currency == c) {
                l.number = l.number + number;
                l.category = l.category.take().or(category);
                l.voucher = l.voucher.take().or(voucher);
                continue;
            }
            // money goes the other way there
            let other = postings.iter().find(|q| {
                let m = units(q).map(|(m, _)| m);
                !on(q, accounts)
                    && !under(&q.account, income)
                    && m.is_some_and(|m| m.is_sign_negative() != n.is_sign_negative())
            });
            out.push(Line {
                entry,
                posting: p.span.range(),
                number,
                currency: c.to_owned(),
                back,
                other: other.map(|q| q.account.clone()),
                category,
                usual: None,
                voucher,
            });
        }
    }
    for l in out.iter_mut().filter(|l| !l.back && l.category.is_none()) {
        if let Kind::Transaction { payee: Some(p), .. } = &entries[l.entry].kind {
            l.usual = usual.get(p.as_str()).map(|a| (*a).to_owned());
        }
    }
    out
}

/// Money that came back for a claim.
#[derive(Clone, Debug)]
pub struct Payment {
    pub date: Date,
    pub payee: String,
    pub narration: String,
    pub link: String,
    pub owed: Decimal,
    pub got: Decimal,
    pub currency: String,
    /// Where it came in.
    pub into: String,
    pub claims: String,
    /// Where the difference goes; without one, what is missing stays owed.
    pub difference: Option<String>,
}

impl Payment {
    /// The transaction, or none when more came back than was owed and there is nowhere to put it.
    pub fn txn(&self) -> Option<NewTxn> {
        let extra = self.got - self.owed;
        let post = |account: &str, n: Decimal| NewPosting {
            account: account.to_owned(),
            units: Some((n, self.currency.clone())),
            ..Default::default()
        };
        let less = extra.is_sign_negative() && !extra.is_zero();
        let mut postings = Vec::new();
        match &self.difference {
            _ if extra.is_zero() => postings.push(post(&self.claims, -self.owed)),
            Some(d) => {
                postings.push(post(&self.claims, -self.owed));
                postings.push(post(d, -extra));
            }
            None if less => postings.push(post(&self.claims, -self.got)),
            None => return None,
        }
        postings.push(post(&self.into, self.got));
        let payee = self.payee.trim();
        Some(NewTxn {
            payee: (!payee.is_empty()).then(|| payee.to_owned()),
            tags: vec!["reimbursement".to_owned()],
            links: vec![self.link.clone()],
            postings,
            ..NewTxn::new(self.date, self.narration.clone())
        })
    }
}
