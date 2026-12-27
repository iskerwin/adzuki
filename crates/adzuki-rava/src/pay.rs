//! Pay by its payslip (docs/daily.md): what an employer's payslip has on it is a setting shared with Ledger X, a month
//! is one transaction with each item on its account, and the years are added up.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use adzuki_core::data::{Directive, Kind, MetaValue, Posting};
use adzuki_core::{Date, Decimal};
use adzuki_dues::settle::{month_of, paid};
use adzuki_edit::intent::{NewPosting, NewTxn, quoted};
use adzuki_report::inventory::{Balance, Conversion, add_posting};
use adzuki_report::prices::Prices;
use serde_json::{Map, Value, json};

use crate::accounts::title;
use crate::book::Book;
use crate::dues::opens;
use crate::edit::{Desk, Done, No, no_line, text};
use crate::page::{Amount, Rows};
use crate::quick::sum;

const KEY: &str = "payslips";
const DAYS: &str = "payslip_days";
const ITEMS: &str = "payslip_items";
/// Without an account of the ledger's for it, what an employer owes goes where Ledger X puts it.
const EMPLOYER: &str = "Assets:Receivable:Employer";

fn salary(book: &Book) -> String {
    format!("{}:Salary", book.ledger.options.root_names()[3])
}

fn deduction(book: &Book) -> String {
    format!("{}:Deduction", salary(book))
}

fn tax(book: &Book) -> String {
    format!(
        "{}:Government:IncomeTax",
        book.ledger.options.root_names()[4]
    )
}

fn under(account: &str, root: &str) -> bool {
    (account.strip_prefix(root)).is_some_and(|r| r.is_empty() || r.starts_with(':'))
}

fn number(p: &Posting) -> Option<Decimal> {
    p.units.as_ref()?.number.as_option().copied()
}

fn is_link(s: &str) -> bool {
    let fits = |c: char| c.is_ascii_alphanumeric() || "-_/.".contains(c);
    !s.is_empty() && s.chars().all(fits)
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

fn field<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().map_or("", str::trim)
}

/// The payslips set, one for each employer.
pub fn templates(book: &Book) -> Vec<Template> {
    let shared = book.shared();
    let all = shared.get(KEY).as_array();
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
fn two(n: Decimal) -> String {
    if n.exponent() >= -2 {
        (n + Decimal::new(false, 0, -2)).to_string()
    } else {
        n.to_string()
    }
}

/// The latest pay of an employer, with something earned on one of its payslip's accounts. What was written off also
/// has the month's link and an income account, but isn't pay.
fn last<'a>(book: &'a Book, t: &Template) -> Option<&'a Arc<Directive>> {
    let earned = |p: &Posting| {
        let on = |i: &Item| !i.deduct && i.account == p.account;
        t.items.iter().any(on) && number(p).is_some_and(|n| n.is_sign_negative())
    };
    // an item may be on the account an overpayment is written off to
    let other = format!("{}:Other", salary(book));
    let off = |ps: &[Posting]| {
        ps.len() == 2
            && [EMPLOYER, &*other]
                .iter()
                .all(|a| ps.iter().any(|p| p.account == *a))
    };
    paid_by(book, &t.employer, |ps| ps.iter().any(earned) && !off(ps))
}

fn paid_by<'a>(
    book: &'a Book,
    employer: &str,
    fits: impl Fn(&[Posting]) -> bool,
) -> Option<&'a Arc<Directive>> {
    book.ledger.directives.iter().rev().find(|d| {
        matches!(&d.kind, Kind::Transaction { payee: Some(p), links, postings, .. }
            if p == employer
                && links.iter().any(|l| l.starts_with("salary-"))
                && fits(postings))
    })
}

/// The middle of the link of an employer's pay: the one given, else the one it had. A new one is for a person to
/// choose: Ledger X would make another of the name than is made here.
fn slug(book: &Book, t: &Template) -> Option<String> {
    if !t.slug.is_empty() {
        return Some(t.slug.clone());
    }
    let Kind::Transaction { links, .. } = &paid_by(book, &t.employer, |ps| {
        ps.iter().any(|p| under(&p.account, &salary(book)))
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

fn begin(book: &Book, t: &Template) -> Begin {
    let had = last(book, t);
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
        let employer = book.owing().employer.unwrap_or(EMPLOYER.to_owned());
        out.account = paid(
            std::slice::from_ref(d),
            None,
            &employer,
            book.ledger.options.root_names(),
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

pub struct ItemRow {
    pub item: Item,
    pub value: String,
}

/// An employer's payslip on the page.
pub struct Slip {
    pub t: Template,
    pub items: Vec<ItemRow>,
    /// The link's middle as it is, if there is one.
    pub known: String,
    pub last: String,
    pub month: String,
    pub days: String,
    pub into: String,
}

pub struct Year {
    pub year: i32,
    pub months: usize,
    pub gross: Vec<Amount>,
    /// Each account's, then what was taken off, tax and what is left.
    pub lines: Vec<(String, Vec<Amount>)>,
}

#[derive(Default)]
pub struct Pay {
    pub slips: Vec<Slip>,
    /// What a new payslip begins with.
    pub new: Vec<Item>,
    pub years: Vec<Year>,
}

/// Whether there is something to show of pay: a payslip was set, or the ledger is Ledger X's too and has some.
pub fn any(book: &Book) -> bool {
    let shared = book.shared();
    shared.there()
        && (shared.get(KEY).as_array().is_some_and(|a| !a.is_empty()) || book.has(&salary(book)))
}

/// The accounts a payslip's items can be on, from what the ledger has.
fn new_items(book: &Book) -> Vec<Item> {
    let (salary, deduction, tax) = (salary(book), deduction(book), tax(book));
    let mut out = Vec::new();
    for d in &book.ledger.directives {
        let Kind::Open { account, .. } = &d.kind else {
            continue;
        };
        if account != &salary && (under(account, &salary) || account == &tax) {
            out.push(Item {
                name: title(book, account).replace(';', " "),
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

pub fn read(book: &Book, rows: &Rows, today: Date, words: [&str; 3]) -> Pay {
    if !any(book) {
        return Pay::default();
    }
    let slips = templates(book).into_iter().map(|t| {
        let b = begin(book, &t);
        let (y, m) = if today.month == 1 {
            (today.year - 1, 12)
        } else {
            (today.year, today.month - 1)
        };
        let values = b.values.into_iter();
        let mut t = t;
        let had = last(book, &t).map_or(String::new(), |d| d.date.to_string());
        let known = slug(book, &t).unwrap_or_default();
        let items = std::mem::take(&mut t.items).into_iter().zip(values);
        Slip {
            known,
            last: had,
            month: format!("{y:04}-{m:02}"),
            days: b.days,
            into: b.account,
            items: items.map(|(item, value)| ItemRow { item, value }).collect(),
            t,
        }
    });
    Pay {
        slips: slips.collect(),
        new: new_items(book),
        years: years(book, rows, words),
    }
}

/// Each year's pay, the latest first, in the first operating currency where there is a price.
pub fn years(book: &Book, rows: &Rows, [deducted, taxed, left]: [&str; 3]) -> Vec<Year> {
    type Sums = BTreeMap<String, Decimal>;
    #[derive(Default)]
    struct Sum {
        months: BTreeSet<u8>,
        earned: BTreeMap<String, Sums>,
        off: Sums,
        tax: Sums,
    }
    let (salary, deduction, tax) = (salary(book), deduction(book), tax(book));
    let main = book.operating_currencies.first();
    let conversion = Conversion::parse(main.map_or("units", String::as_str));
    let prices = Prices::new(book.ledger.directives.iter().map(|d| &**d));
    let mut all: BTreeMap<i32, Sum> = BTreeMap::new();
    let add = |to: &mut Sums, p: &Posting, d: &Directive, sign: bool| {
        let mut b = Balance::default();
        add_posting(&mut b, p);
        for (c, n) in conversion.apply(&b, &prices, Some(d.date)).iter() {
            let to = to.entry(c.to_owned()).or_insert(Decimal::ZERO);
            *to = *to + if sign { -*n } else { *n };
        }
    };
    for d in &book.ledger.directives {
        let Kind::Transaction { postings, .. } = &d.kind else {
            continue;
        };
        for p in postings {
            let earned = under(&p.account, &salary);
            if !earned && p.account != tax {
                continue;
            }
            let y = all.entry(d.date.year.into()).or_default();
            if p.account == tax {
                add(&mut y.tax, p, d, false);
                continue;
            }
            y.months.insert(d.date.month);
            if p.account == deduction {
                add(&mut y.off, p, d, false);
            } else {
                let to = y.earned.entry(p.account.clone()).or_default();
                add(to, p, d, true);
            }
        }
    }
    let amounts = |s: &Sums| -> Vec<Amount> {
        let some = s.iter().filter(|(_, n)| !n.is_zero());
        some.map(|(c, n)| rows.named(*n, c)).collect()
    };
    let year = |(year, y): (i32, Sum)| {
        let mut gross = Sums::new();
        for (c, n) in y.earned.values().flatten() {
            let to = gross.entry(c.clone()).or_insert(Decimal::ZERO);
            *to = *to + *n;
        }
        let mut net = gross.clone();
        for (c, n) in y.off.iter().chain(&y.tax) {
            let to = net.entry(c.clone()).or_insert(Decimal::ZERO);
            *to = *to - *n;
        }
        let minus = |s: &Sums| s.iter().map(|(c, n)| (c.clone(), -*n)).collect::<Sums>();
        let mut lines: Vec<_> = (y.earned.iter())
            .map(|(a, s)| (title(book, a), amounts(s)))
            .collect();
        lines.push((deducted.to_owned(), amounts(&minus(&y.off))));
        lines.push((taxed.to_owned(), amounts(&minus(&y.tax))));
        lines.push((left.to_owned(), amounts(&net)));
        lines.retain(|(_, a)| !a.is_empty());
        Year {
            year,
            months: y.months.len(),
            gross: amounts(&gross),
            lines,
        }
    };
    all.into_iter().rev().map(year).collect()
}

/// A payslip set, changed or taken away in the shared settings. Ledger X reads all of them or none: each has every key
/// it needs, and what isn't known here stays.
pub fn set(book: &Book, all: &mut Map<String, Value>, v: &Value) -> Option<()> {
    let was = field(v, "group");
    let mut kept = (all.get(KEY).and_then(Value::as_array))
        .cloned()
        .unwrap_or_default();
    let at = kept.iter().position(|t| field(t, "employer") == was);
    let at = at.filter(|_| !was.is_empty());
    if field(v, "do") == "payslip-remove" {
        kept.remove(at?);
        adzuki_settings::set(all, KEY, kept.into());
        return Some(());
    }
    let new = &v["slip"];
    let employer = field(new, "employer");
    let plain = |s: &str| {
        (1..=100).contains(&s.chars().count()) && !s.contains(|c: char| c.is_control() || c == ';')
    };
    let twice = |i: usize, t: &Value| Some(i) != at && field(t, "employer") == employer;
    let twice = kept.iter().enumerate().any(|(i, t)| twice(i, t));
    let account = field(new, "account");
    let given = field(new, "slug");
    let fits = plain(employer)
        && !twice
        && (account.is_empty() || book.accounts.contains(account))
        && (given.is_empty() || is_link(given));
    fits.then_some(())?;
    let mut to = at.map_or_else(|| json!({}), |i| kept[i].clone());
    let old = to["items"].as_array().cloned().unwrap_or_default();
    let roots = book.ledger.options.root_names();
    let mut names = BTreeSet::new();
    let mut items = Vec::new();
    for i in new["items"].as_array()? {
        let (name, account) = (field(i, "name"), field(i, "account"));
        let can = plain(name) && names.insert(name.to_owned());
        (can && (book.accounts.contains(account) || opens(account, &roots))).then_some(())?;
        let same = old.iter().find(|o| field(o, "name") == name);
        let mut item = same.cloned().unwrap_or_else(|| json!({}));
        item["name"] = name.into();
        item["account"] = account.into();
        item["deduct"] = (i["deduct"] == true).into();
        let currency = book.operating_currencies.first().map_or("", String::as_str);
        let typed = field(i, "amount");
        let n = sum(book, typed, currency).and_then(|n| Decimal::from_literal(&n));
        let item_map = item.as_object_mut()?;
        match n {
            _ if typed.is_empty() => drop(item_map.remove("amount")),
            Some(n) if !n.is_sign_negative() && !n.is_zero() => {
                item_map.insert("amount".into(), serde_json::from_str(&n.to_string()).ok()?);
            }
            _ => return None,
        }
        items.push(item);
    }
    (!items.is_empty() && items.iter().any(|i| i["deduct"] == false)).then_some(())?;
    to["employer"] = employer.into();
    to["account"] = account.into();
    to["items"] = items.into();
    if given.is_empty() {
        to.as_object_mut()?.remove("slug");
    } else {
        to["slug"] = given.into();
    }
    match at {
        Some(i) => kept[i] = to,
        None => kept.push(to),
    }
    adzuki_settings::set(all, KEY, kept.into());
    Some(())
}

impl Desk<'_> {
    /// A month's pay, from its payslip as filled in.
    pub fn payslip(&self, v: &Value) -> Done {
        let (book, w) = (self.book(), self.w());
        let wrong = |s: &str| No::Wrong(s.to_owned());
        if !no_line(v) {
            return Err(wrong(w.not_an_entry));
        }
        if !book.ledger.unread.is_empty() {
            return Err(No::NotThere);
        }
        let t = (templates(&book).into_iter())
            .find(|t| t.employer == text(v, "employer"))
            .ok_or(No::NotThere)?;
        let slug = slug(&book, &t).ok_or_else(|| wrong(w.no_pay_link))?;
        let month = text(v, "month").trim();
        let of = (month.split_once('-'))
            .filter(|(y, m)| y.len() == 4 && m.len() == 2)
            .and_then(|(y, m)| Date::new(y.parse().ok()?, m.parse().ok()?, 1));
        of.ok_or_else(|| wrong(w.bad_date))?;
        let link = format!("salary-{slug}-{}", month.replace('-', ""));
        let date = self.date(v)?;
        let currency = (book.operating_currencies.first()).ok_or_else(|| wrong(w.bad_amount))?;
        let amount = |typed: &str| {
            let n = sum(&book, typed, currency).and_then(|n| Decimal::from_literal(&n));
            n.filter(|n| !n.is_sign_negative())
                .ok_or_else(|| wrong(w.bad_amount))
        };
        // one posting for each account, in the order of the items
        let mut sums: Vec<(&Item, Decimal)> = Vec::new();
        let mut used: Vec<(&Item, Decimal)> = Vec::new();
        let (mut gross, mut net) = (Decimal::ZERO, Decimal::ZERO);
        for item in &t.items {
            let typed = text(&v["values"], &item.name).trim();
            if typed.is_empty() {
                continue;
            }
            let n = amount(typed)?;
            if n.is_zero() {
                continue;
            }
            used.push((item, n));
            let signed = if item.deduct { n } else { -n };
            net = net - signed;
            if !item.deduct {
                gross = gross + n;
            }
            match sums.iter_mut().find(|(i, _)| i.account == item.account) {
                Some((_, s)) => *s = *s + signed,
                None => sums.push((item, signed)),
            }
        }
        if gross.is_zero() || net.is_sign_negative() && !net.is_zero() {
            return Err(wrong(w.no_pay));
        }
        let typed = text(v, "received").trim();
        let received = if typed.is_empty() {
            net
        } else {
            amount(typed)?
        };
        let into = text(v, "account").trim();
        let employer = book.owing().employer.unwrap_or(EMPLOYER.to_owned());
        let roots = book.ledger.options.root_names();
        if !received.is_zero()
            && (!book.accounts.contains(into) || !under(into, roots[0]) || under(into, &employer))
        {
            return Err(No::Wrong(format!("{} {into}", w.no_account)));
        }
        let shared = used.len() > sums.len();
        let mut txn = NewTxn {
            payee: Some(t.employer.clone()),
            links: vec![link.clone()],
            ..NewTxn::new(date, format!("{month} {}", w.wages))
        };
        let days = text(v, "days").trim();
        if !days.is_empty() {
            let n: u8 = days.parse().map_err(|_| wrong(w.bad_amount))?;
            if n > 0 {
                txn.meta.push((DAYS.to_owned(), n.to_string()));
            }
        }
        if shared {
            let one = |(i, n): &(&Item, Decimal)| format!("{} {}", i.name, two(*n));
            let all: Vec<_> = used.iter().map(one).collect();
            txn.meta.push((ITEMS.to_owned(), quoted(&all.join("; "))));
        }
        let post = |account: &str, n: Decimal| NewPosting {
            account: account.to_owned(),
            units: Some((n, currency.clone())),
            ..Default::default()
        };
        let mut open = Vec::new();
        let mut need = |account: &str, name: &str| -> Result<(), No> {
            if book.accounts.contains(account) {
                return Ok(());
            }
            if !opens(account, &roots) {
                return Err(No::Wrong(format!("{} {account}", w.no_account)));
            }
            let mut line = format!("{date} open {account}\n");
            if !name.is_empty() && account.rsplit(':').next() != Some(name) {
                line.push_str(&format!("  name: {}\n", quoted(name)));
            }
            open.push((account.to_owned(), line));
            Ok(())
        };
        for (item, n) in sums.iter().filter(|(_, n)| !n.is_zero()) {
            need(&item.account, &item.name)?;
            txn.postings.push(post(&item.account, *n));
        }
        let pending = net - received;
        if !pending.is_zero() {
            need(&employer, "")?;
            txn.postings.push(post(&employer, pending));
        }
        if !received.is_zero() {
            txn.postings.push(post(into, received));
        }
        let there =
            book.ledger.directives.iter().any(
                |d| matches!(&d.kind, Kind::Transaction { links, .. } if links.contains(&link)),
            );
        if there && v["twice"] != true {
            return Err(No::Twice(format!("^{link} {}", w.pay_there)));
        }
        self.put_txn(&book, v, open, &txn)
    }
}
