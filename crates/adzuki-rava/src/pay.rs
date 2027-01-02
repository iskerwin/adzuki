//! Pay by its payslip (docs/daily.md): what an employer's payslip has on it is a setting shared with Ledger X, a month
//! is one transaction with each item on its account, and the years are added up.

use std::collections::BTreeSet;

use adzuki_core::data::Kind;
use adzuki_core::{Date, Decimal};
use adzuki_edit::intent::{NewPosting, NewTxn, quoted};
use adzuki_report::tree::is_under as under;
use adzuki_view::pay::{
    self as view, DAYS, EMPLOYER, ITEMS, Item, KEY, Template, field, slug, templates, two,
};
use serde_json::{Map, Value, json};

use crate::book::Book;
use crate::dues::opens;
use crate::edit::{Desk, Done, No, no_line, text};
use crate::page::{Amount, Rows};
use crate::quick::sum;

fn is_link(s: &str) -> bool {
    let fits = |c: char| c.is_ascii_alphanumeric() || "-_/.".contains(c);
    !s.is_empty() && s.chars().all(fits)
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

/// Whether there is something to show of pay.
pub fn any(book: &Book) -> bool {
    book.whole(&book.shared()).pays()
}

pub fn read(book: &Book, rows: &Rows, today: Date, [deducted, taxed, left]: [&str; 3]) -> Pay {
    let set = book.shared();
    let whole = book.whole(&set);
    if !whole.pays() {
        return Pay::default();
    }
    let slip = |mut s: view::Slip| {
        let items = std::mem::take(&mut s.t.items).into_iter().zip(s.values);
        Slip {
            items: items.map(|(item, value)| ItemRow { item, value }).collect(),
            t: s.t,
            known: s.known,
            last: s.last,
            month: s.month,
            days: s.days,
            into: s.into,
        }
    };
    let year = |y: view::Year| {
        let mut lines = y.earned;
        lines.push((deducted.to_owned(), y.off));
        lines.push((taxed.to_owned(), y.tax));
        lines.push((left.to_owned(), y.net));
        lines.retain(|(_, a)| !a.is_empty());
        Year {
            year: y.year,
            months: y.months,
            gross: rows.write_named(y.gross),
            lines: (lines.into_iter())
                .map(|(name, a)| (name, rows.write_named(a)))
                .collect(),
        }
    };
    Pay {
        slips: view::slips(&whole, today).into_iter().map(slip).collect(),
        new: view::new_items(&whole),
        years: (view::years(&rows.figures(), &whole).into_iter())
            .map(year)
            .collect(),
    }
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
        let set = book.shared();
        let whole = book.whole(&set);
        let t = (templates(&whole).into_iter())
            .find(|t| t.employer == text(v, "employer"))
            .ok_or(No::NotThere)?;
        let slug = slug(&whole, &t).ok_or_else(|| wrong(w.no_pay_link))?;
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
