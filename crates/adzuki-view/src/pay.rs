//! Pay by its payslip (docs/daily.md): what an employer's payslip has on it, what a new month begins with, and the
//! years added up.

use std::collections::BTreeSet;
use std::sync::Arc;

use adzuki_core::data::{Directive, Kind, MetaValue, Posting};
use adzuki_core::{Date, Decimal};
use adzuki_dues::settle::{month_of, paid};
use adzuki_report::tree::is_under as under;
use serde_json::Value;

use crate::figures::{Amount, Figures};
use crate::whole::{PaidYear, Sums, Whole, pay_accounts, title};

/// The setting the payslips are, and the keys a month's pay has.
pub const KEY: &str = "payslips";
pub const DAYS: &str = "payslip_days";
pub const ITEMS: &str = "payslip_items";
/// Without an account of the ledger's for it, what an employer owes goes where Ledger X puts it.
pub const EMPLOYER: &str = "Assets:Receivable:Employer";

fn salary(whole: &Whole) -> String {
    let [salary, ..] = pay_accounts(whole.ledger);
    salary
}

fn number(p: &Posting) -> Option<Decimal> {
    p.units.as_ref()?.number.as_option().copied()
}

pub struct Item {
    pub name: String,
    pub account: String,
    pub deduct: bool,
    /// The usual amount, as it is typed.
    pub amount: String,
}

pub struct Template {
    pub employer: String,
    pub items: Vec<Item>,
    pub account: String,
    /// The middle of its link, when one was given.
    pub slug: String,
}

pub fn field<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().map_or("", str::trim)
}

/// The payslips set, one for each employer.
pub fn templates(whole: &Whole) -> Vec<Template> {
    let all = whole.settings.get(KEY).as_array();
    let read = |t: &Value| Template {
        employer: field(t, "employer").to_owned(),
        account: field(t, "account").to_owned(),
        slug: field(t, "slug").to_owned(),
        items: (t["items"].as_array().into_iter().flatten())
            .map(|i| Item {
                name: field(i, "name").to_owned(),
                account: field(i, "account").to_owned(),
                deduct: i["deduct"] == true,
                amount: (i["amount"].as_number())
                    .filter(|n| n.as_f64().is_some_and(|n| n > 0.0))
                    .and_then(|n| Decimal::from_literal(&n.to_string()))
                    .map_or(String::new(), two),
            })
            .collect(),
    };
    let named = |t: &Template| !t.employer.is_empty();
    all.into_iter().flatten().map(read).filter(named).collect()
}

/// With two decimals at least, and no more when it has none to lose.
pub fn two(n: Decimal) -> String {
    if n.exponent() >= -2 {
        (n + Decimal::new(false, 0, -2)).to_string()
    } else {
        n.to_string()
    }
}

/// The latest pay of an employer, with something earned on one of its payslip's accounts. What was written off also
/// has the month's link and an income account, but isn't pay.
fn last<'a>(whole: &Whole<'a>, t: &Template) -> Option<&'a Arc<Directive>> {
    let earned = |p: &Posting| {
        let on = |i: &Item| !i.deduct && i.account == p.account;
        t.items.iter().any(on) && number(p).is_some_and(|n| n.is_sign_negative())
    };
    // an item may be on the account an overpayment is written off to
    let other = format!("{}:Other", salary(whole));
    let off = |ps: &[Posting]| {
        ps.len() == 2
            && [EMPLOYER, &*other]
                .iter()
                .all(|a| ps.iter().any(|p| p.account == *a))
    };
    paid_by(whole, &t.employer, |ps| ps.iter().any(earned) && !off(ps))
}

fn paid_by<'a>(
    whole: &Whole<'a>,
    employer: &str,
    fits: impl Fn(&[Posting]) -> bool,
) -> Option<&'a Arc<Directive>> {
    whole.ledger.directives.iter().rev().find(|d| {
        matches!(&d.kind, Kind::Transaction { payee: Some(p), links, postings, .. }
            if p == employer
                && links.iter().any(|l| l.starts_with("salary-"))
                && fits(postings))
    })
}

/// The middle of the link of an employer's pay: the one given, else the one it had. A new one is for a person to
/// choose: Ledger X would make another of the name than is made here.
pub fn slug(whole: &Whole, t: &Template) -> Option<String> {
    if !t.slug.is_empty() {
        return Some(t.slug.clone());
    }
    let Kind::Transaction { links, .. } = &paid_by(whole, &t.employer, |ps| {
        ps.iter().any(|p| under(&p.account, &salary(whole)))
    })?
    .kind
    else {
        return None;
    };
    let mut had: Vec<_> = links.iter().filter(|l| month_of(l).is_some()).collect();
    had.sort_unstable();
    let of = |l: &String| Some(l.strip_prefix("salary-")?.rsplit_once('-')?.0.to_owned());
    had.into_iter().find_map(of)
}

fn meta_text(d: &Directive, key: &str) -> Option<String> {
    match d.meta.get(key)? {
        MetaValue::Str(s) => Some(s.clone()),
        MetaValue::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// What a new month's form begins with: the amounts, the days, and the account.
struct Begin {
    values: Vec<String>,
    days: String,
    account: String,
}

fn begin(whole: &Whole, t: &Template) -> Begin {
    let had = last(whole, t);
    let mut out = Begin {
        values: t.items.iter().map(|i| i.amount.clone()).collect(),
        days: had.and_then(|d| meta_text(d, DAYS)).unwrap_or_default(),
        account: t.account.clone(),
    };
    let Some(d) = had else {
        return out;
    };
    let Kind::Transaction { postings, .. } = &d.kind else {
        return out;
    };
    if out.account.is_empty() {
        let employer = whole.owing().employer.unwrap_or(EMPLOYER.to_owned());
        out.account = paid(
            std::slice::from_ref(d),
            None,
            &employer,
            whole.ledger.options.root_names(),
        )
        .1;
    }
    // the usual amounts go before the last month's, which may have been a short one
    if out.values.iter().any(|v| !v.is_empty()) {
        return out;
    }
    if let Some(items) = meta_text(d, ITEMS) {
        for part in items.split(';') {
            let Some((name, n)) = part.trim().rsplit_once(' ') else {
                continue;
            };
            if let Some(i) = t.items.iter().position(|i| i.name == name) {
                n.clone_into(&mut out.values[i]);
            }
        }
        return out;
    }
    let mut seen = BTreeSet::new();
    for (i, item) in t.items.iter().enumerate() {
        // all of an account that several items share is put on the first
        if !seen.insert(&item.account) {
            continue;
        }
        let own = postings.iter().filter(|p| p.account == item.account);
        let n = own
            .filter_map(number)
            .fold(Decimal::ZERO, |a, b| a + b)
            .abs();
        if !n.is_zero() {
            out.values[i] = two(n);
        }
    }
    out
}

/// An employer's payslip on the page.
pub struct Slip {
    pub t: Template,
    /// What each of its items begins with.
    pub values: Vec<String>,
    /// The link's middle as it is, if there is one.
    pub known: String,
    pub last: String,
    pub month: String,
    pub days: String,
    pub into: String,
}

/// The accounts a payslip's items can be on, from what the ledger has.
pub fn new_items(whole: &Whole) -> Vec<Item> {
    let [salary, deduction, tax] = pay_accounts(whole.ledger);
    let mut out = Vec::new();
    for d in &whole.ledger.directives {
        let Kind::Open { account, .. } = &d.kind else {
            continue;
        };
        if account != &salary && (under(account, &salary) || account == &tax) {
            out.push(Item {
                name: title(whole.ledger, account).replace(';', " "),
                deduct: account == &deduction || account == &tax,
                account: account.clone(),
                amount: String::new(),
            });
        }
    }
    out.sort_by_key(|i| i.deduct);
    if out.iter().all(|i| i.deduct) {
        let base = Item {
            name: String::new(),
            account: format!("{salary}:Base"),
            deduct: false,
            amount: String::new(),
        };
        out.insert(0, base);
    }
    out
}

/// The payslips as a new month begins with them.
pub fn slips(whole: &Whole, today: Date) -> Vec<Slip> {
    let (y, m) = if today.month == 1 {
        (today.year - 1, 12)
    } else {
        (today.year, today.month - 1)
    };
    let one = |t: Template| {
        let b = begin(whole, &t);
        Slip {
            known: slug(whole, &t).unwrap_or_default(),
            last: last(whole, &t).map_or(String::new(), |d| d.date.to_string()),
            month: format!("{y:04}-{m:02}"),
            days: b.days,
            into: b.account,
            values: b.values,
            t,
        }
    };
    templates(whole).into_iter().map(one).collect()
}

pub struct Year {
    pub year: i32,
    pub months: usize,
    pub gross: Vec<Amount>,
    /// What was earned on each account, by what that is called.
    pub earned: Vec<(String, Vec<Amount>)>,
    /// Below zero: what was taken off, and the tax.
    pub off: Vec<Amount>,
    pub tax: Vec<Amount>,
    pub net: Vec<Amount>,
}

/// Each year's pay, the latest first, in the first operating currency where there is a price.
pub fn years(of: &Figures, whole: &Whole) -> Vec<Year> {
    let amounts = |s: &Sums| -> Vec<Amount> {
        let some = s.iter().filter(|(_, n)| !n.is_zero());
        some.map(|(c, n)| of.amount(*n, c)).collect()
    };
    let year = |(year, y): (i32, PaidYear)| {
        let gross = y.gross();
        let mut net = gross.clone();
        for (c, n) in y.off.iter().chain(&y.tax) {
            let to = net.entry(c.clone()).or_insert(Decimal::ZERO);
            *to = *to - *n;
        }
        let minus = |s: &Sums| s.iter().map(|(c, n)| (c.clone(), -*n)).collect::<Sums>();
        let earned = (y.earned.iter()).map(|(a, s)| (title(whole.ledger, a), amounts(s)));
        Year {
            year,
            months: y.months.len(),
            gross: amounts(&gross),
            earned: earned.filter(|(_, a)| !a.is_empty()).collect(),
            off: amounts(&minus(&y.off)),
            tax: amounts(&minus(&y.tax)),
            net: amounts(&net),
        }
    };
    whole.paid().into_iter().rev().map(year).collect()
}
