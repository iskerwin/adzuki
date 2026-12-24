//! Working out every amount of a journal, and checking its balance assertions, as its own tool does.

use std::collections::{BTreeMap, HashMap};

use adzuki_core::Decimal;

use crate::{Amount, Cost, Dialect, Item, Journal, Posting, Real, Res, Rule, Transaction, refuse};

pub(crate) fn book(j: &mut Journal) -> Res<()> {
    match j.dialect {
        Dialect::Hledger => hledger(j),
        Dialect::Ledger => ledger(j),
    }
}

/// Balances by commodity.
type Sums = BTreeMap<String, Decimal>;

fn add(sums: &mut Sums, c: &str, q: Decimal) {
    let s = sums.entry(c.to_owned()).or_insert(Decimal::ZERO);
    *s = *s + q;
}

#[derive(Default)]
struct Accounts(HashMap<String, Sums>);

impl Accounts {
    fn add(&mut self, p: &Posting) {
        if let Some(a) = &p.amount {
            add(self.0.entry(p.account.clone()).or_default(), &a.c, a.q);
        }
    }

    fn of(&self, account: &str, deep: bool) -> Sums {
        let mut all = self.0.get(account).cloned().unwrap_or_default();
        if deep {
            let under = format!("{account}:");
            for (_, sums) in self.0.iter().filter(|x| x.0.starts_with(&under)) {
                for (c, q) in sums {
                    add(&mut all, c, *q);
                }
            }
        }
        all
    }
}

fn places(x: &Transaction, c: &str) -> Option<u32> {
    x.places.iter().find(|p| p.0 == c).map(|p| p.1)
}

/// `q` to so many decimal places.
fn round(q: Decimal, places: u32) -> Decimal {
    if q.exponent() >= -(places.cast_signed()) {
        return q;
    }
    q.quantize(Decimal::new(false, 1, -(places.cast_signed())))
        .unwrap_or(q)
}

/// Whether the tool takes what is left over for nothing.
fn nothing(q: Decimal, x: &Transaction, c: &str, dialect: Dialect) -> bool {
    match (dialect, places(x, c)) {
        (_, Some(n)) => round(q, n).is_zero(),
        // seen only in costs: hledger wants it exact
        (Dialect::Hledger, None) => q.is_zero(),
        (Dialect::Ledger, None) => round(q, 0).is_zero(),
    }
}

fn hledger(j: &mut Journal) -> Res<()> {
    let mut all: Vec<&mut Transaction> = (j.items.iter_mut())
        .filter_map(|i| match i {
            Item::Transaction(x) => Some(x),
            _ => None,
        })
        .collect();
    // what happens on a date, in order: a posting, or a whole transaction that sets balances
    let mut events = Vec::new();
    for (i, x) in all.iter_mut().enumerate() {
        for p in &mut x.postings {
            if p.rounded
                && let Some(a) = &mut p.amount
                && let Some(n) = x.places.iter().find(|q| q.0 == a.c)
            {
                a.q = round(a.q, n.1);
            }
        }
        let sets = |p: &Posting| p.amount.is_none() && p.assertion.is_some();
        if x.postings.iter().any(sets) {
            if let Some(p) = x.postings.iter().find(|p| p.date.is_some()) {
                return refuse(&p.at, "a balance is set in a transaction with other dates");
            }
            events.push((x.date, i, None));
        } else {
            balance(x, Dialect::Hledger)?;
            for (k, p) in x.postings.iter().enumerate() {
                events.push((p.date.unwrap_or(x.date), i, Some(k)));
            }
        }
    }
    events.sort_by_key(|e| e.0);
    let mut accounts = Accounts::default();
    for (_, i, k) in events {
        let x = &mut *all[i];
        if let Some(k) = k {
            accounts.add(&x.postings[k]);
            check(&x.postings[k], &accounts)?;
            continue;
        }
        for p in &mut x.postings {
            if let (None, Some(a)) = (&p.amount, &p.assertion) {
                let have = accounts.of(&p.account, a.deep);
                let other = have.iter().any(|(c, q)| *c != a.amount.c && !q.is_zero());
                if a.sole && other {
                    return refuse(&p.at, "`==` would have to clear other commodities too");
                }
                let now = have.get(&a.amount.c).copied().unwrap_or(Decimal::ZERO);
                p.amount = Some(Amount {
                    q: a.amount.q - now,
                    c: a.amount.c.clone(),
                });
                p.price.clone_from(&a.price);
            }
            accounts.add(p);
        }
        let empty: Vec<bool> = x.postings.iter().map(|p| p.amount.is_none()).collect();
        balance(x, Dialect::Hledger)?;
        let filled = x.postings.iter().enumerate();
        for (_, p) in filled.filter(|(k, p)| p.made || empty.get(*k) == Some(&true)) {
            accounts.add(p);
        }
        for p in &x.postings {
            // one that isn't the last of its account here was checked by being set
            let later = x
                .postings
                .iter()
                .skip_while(|q| !std::ptr::eq(*q, p))
                .skip(1);
            if !later.clone().any(|q| q.account == p.account) {
                check(p, &accounts)?;
            }
        }
    }
    Ok(())
}

fn check(p: &Posting, accounts: &Accounts) -> Res<()> {
    let Some(a) = &p.assertion else { return Ok(()) };
    let have = accounts.of(&p.account, a.deep);
    let now = have.get(&a.amount.c).copied().unwrap_or(Decimal::ZERO);
    if now != a.amount.q {
        return refuse(
            &p.at,
            format!(
                "hledger's own check fails: {} has {now} {}, not {}",
                p.account, a.amount.c, a.amount.q
            ),
        );
    }
    if a.sole && have.iter().any(|(c, q)| *c != a.amount.c && !q.is_zero()) {
        return refuse(
            &p.at,
            format!(
                "hledger's own check fails: {} has other commodities",
                p.account
            ),
        );
    }
    Ok(())
}

fn ledger(j: &mut Journal) -> Res<()> {
    // virtual postings count only for what a virtual posting asserts
    let (mut real, mut both) = (Accounts::default(), Accounts::default());
    let mut rules: Vec<Rule> = Vec::new();
    for item in &mut j.items {
        let x = match item {
            Item::Transaction(x) => x,
            Item::Rule(r) => {
                rules.push(r.clone());
                continue;
            }
            _ => continue,
        };
        for k in 0..x.postings.len() {
            let p = &x.postings[k];
            let Some(a) = &p.assertion else { continue };
            let is_real = p.real == Real::Yes;
            let mut off = if is_real { &real } else { &both }.of(&p.account, false);
            for q in &x.postings[..k] {
                if q.account == p.account
                    && (q.real == Real::Yes) == is_real
                    && let Some(m) = &q.amount
                {
                    add(&mut off, &m.c, m.q);
                }
            }
            for q in off.values_mut() {
                *q = -*q;
            }
            add(&mut off, &a.amount.c, a.amount.q);
            if a.amount.c.is_empty() {
                if !a.amount.q.is_zero() {
                    return refuse(&p.at, "a balance without a commodity can only be 0");
                }
            } else {
                off.retain(|c, _| *c == a.amount.c);
            }
            if let Some(m) = &p.amount {
                add(&mut off, &m.c, -m.q);
                if let Some((c, q)) = off
                    .iter()
                    .find(|(c, q)| !nothing(**q, x, c, Dialect::Ledger))
                {
                    return refuse(
                        &p.at,
                        format!("ledger's own check fails: {} is off by {q} {c}", p.account),
                    );
                }
                continue;
            }
            off.retain(|_, q| !q.is_zero());
            let to = match off.len() {
                0 => Amount {
                    q: Decimal::ZERO,
                    c: a.amount.c.clone(),
                },
                1 => {
                    let (c, q) = off.pop_first().expect("there is one");
                    Amount { q, c }
                }
                _ => return refuse(&p.at, "0 would have to clear several commodities"),
            };
            x.postings[k].amount = Some(to);
        }
        balance(x, Dialect::Ledger)?;
        apply(x, &rules)?;
        for p in &x.postings {
            both.add(p);
            if p.real == Real::Yes {
                real.add(p);
            }
        }
    }
    Ok(())
}

fn apply(x: &mut Transaction, rules: &[Rule]) -> Res<()> {
    let first: Vec<Posting> = x.postings.iter().filter(|p| !p.made).cloned().collect();
    for r in rules {
        let before = x.postings.len();
        for p in &first {
            if !r.patterns.iter().any(|m| m.is_match(&p.account)) {
                continue;
            }
            let Some(had) = &p.amount else { continue };
            for new in &r.postings {
                let mut n = new.clone();
                n.at = x.at.clone();
                n.made = true;
                if x.flag == Some('*') {
                    n.flag = None;
                }
                if let Some(a) = n.amount.as_mut().filter(|a| a.c.is_empty()) {
                    a.q = a.q * had.q;
                    a.c.clone_from(&had.c);
                }
                x.postings.push(n);
            }
        }
        if x.postings.len() > before {
            let sums = sums(x, Dialect::Ledger, |p| p.real != Real::Free);
            if let Some((c, q)) = sums
                .iter()
                .find(|(c, q)| !nothing(**q, x, c, Dialect::Ledger))
            {
                return refuse(
                    &x.at,
                    format!("it is off by {q} {c} once the rule at {} applies", r.at),
                );
            }
        }
    }
    Ok(())
}

/// What a posting counts for in its transaction.
fn weight(p: &Posting, x: &Transaction, dialect: Dialect) -> Option<Amount> {
    let a = p.amount.as_ref()?;
    let lot = p.lot.as_ref().and_then(|l| l.price.as_ref());
    Some(match (lot, &p.price) {
        (None, None) => a.clone(),
        (None, Some(price)) => price.of(a.q),
        (Some(lot), _) if dialect == Dialect::Hledger => lot.of(a.q),
        // without a price ledger counts the units
        (Some(_), None) => a.clone(),
        (Some(lot), Some(price)) => {
            let (basis, cost) = (lot.of(a.q), price.of(a.q));
            if basis.c != cost.c {
                return Some(cost);
            }
            let gain = round(basis.q - cost.q, places(x, &cost.c).unwrap_or(0));
            Amount {
                q: cost.q + gain,
                c: cost.c,
            }
        }
    })
}

fn sums(x: &Transaction, dialect: Dialect, which: impl Fn(&Posting) -> bool) -> Sums {
    let mut out = Sums::new();
    for a in (x.postings.iter().filter(|p| which(p))).filter_map(|p| weight(p, x, dialect)) {
        add(&mut out, &a.c, a.q);
    }
    out
}

/// Fills in what a transaction leaves out, and refuses one that its tool would.
fn balance(x: &mut Transaction, dialect: Dialect) -> Res<()> {
    match dialect {
        Dialect::Hledger => {
            group(x, dialect, |p| p.real == Real::Yes)?;
            group(x, dialect, |p| p.real == Real::Balanced)?;
        }
        Dialect::Ledger => group(x, dialect, |p| p.real != Real::Free)?,
    }
    for p in &mut x.postings {
        if p.amount.is_none() {
            if dialect == Dialect::Ledger {
                return refuse(&p.at, "the posting has no amount");
            }
            p.amount = Some(Amount {
                q: Decimal::ZERO,
                c: String::new(),
            });
        }
    }
    Ok(())
}

fn group(x: &mut Transaction, dialect: Dialect, which: fn(&Posting) -> bool) -> Res<()> {
    let mut empty = (0..x.postings.len()).filter(|&k| {
        let p = &x.postings[k];
        which(p) && p.amount.is_none()
    });
    let (one, two) = (empty.next(), empty.next());
    if let Some(k) = two {
        return refuse(&x.postings[k].at, "a second posting has no amount");
    }
    let mut left = sums(x, dialect, which);
    if let Some(k) = one {
        if dialect == Dialect::Ledger
            && let Some(p) =
                (x.postings.iter()).find(|p| which(p) && p.lot.is_some() && p.price.is_none())
        {
            return refuse(
                &p.at,
                "with a lot and no price ledger gives the empty posting these units: write the price, `@`",
            );
        }
        let first = left.keys().next().cloned().unwrap_or_default();
        left.retain(|_, q| !q.is_zero());
        let mut fill: Vec<Amount> = left.into_iter().map(|(c, q)| Amount { q: -q, c }).collect();
        if fill.is_empty() {
            fill.push(Amount {
                q: Decimal::ZERO,
                c: first,
            });
        }
        let mut more = Vec::new();
        for (n, a) in fill.into_iter().enumerate() {
            let mut p = x.postings[k].clone();
            p.amount = Some(a);
            if n == 0 {
                x.postings[k] = p;
            } else {
                p.made = true;
                p.assertion = None;
                p.notes.clear();
                more.push(p);
            }
        }
        x.postings.extend(more);
        return Ok(());
    }
    exchange(x, dialect, which, &left);
    left = sums(x, dialect, which);
    if let Some((c, q)) = left.iter().find(|(c, q)| !nothing(**q, x, c, dialect)) {
        return refuse(
            &x.at,
            format!("the transaction doesn't balance: {q} {c} is left"),
        );
    }
    Ok(())
}

/// Two commodities and no price: each unit of the first costs its share of the second.
fn exchange(x: &mut Transaction, dialect: Dialect, which: fn(&Posting) -> bool, left: &Sums) {
    let two: Vec<(&String, Decimal)> = (left.iter().map(|(c, q)| (c, *q)))
        .filter(|(_, q)| !q.is_zero())
        .collect();
    let [(a, qa), (b, qb)] = two[..] else { return };
    if qa.is_sign_negative() == qb.is_sign_negative() {
        return;
    }
    let mine = |p: &Posting| which(p) && p.amount.is_some();
    if x.postings.iter().any(|p| mine(p) && p.price.is_some()) {
        return;
    }
    let of = |p: &Posting| {
        let c = weight(p, x, dialect).map(|w| w.c)?;
        (c == *a || c == *b).then_some(c)
    };
    let mut all = x.postings.iter().filter(|p| mine(p));
    let noted = x.postings.iter().rfind(|p| mine(p) && p.lot.is_some());
    let Some(top) = noted.and_then(of).or_else(|| all.find_map(of)) else {
        return;
    };
    let (sum, other, q) = if top == *a { (qa, b, qb) } else { (qb, a, qa) };
    let to: Vec<usize> = (0..x.postings.len())
        .filter(|&k| mine(&x.postings[k]) && of(&x.postings[k]).as_ref() == Some(&top))
        .collect();
    let mut rest = q.abs();
    let mut prices = Vec::new();
    for (n, &k) in to.iter().enumerate() {
        let mine = x.postings[k].amount.as_ref().map_or(Decimal::ZERO, |a| a.q);
        // of the same sign as the sum: it takes from what is left
        let same = mine.is_sign_negative() == sum.is_sign_negative();
        let share = if n + 1 == to.len() && same && !rest.is_sign_negative() {
            rest
        } else {
            let share = (q * mine).checked_div(sum).unwrap_or(Decimal::ZERO);
            round(share.abs(), 12)
        };
        rest = if same { rest - share } else { rest + share };
        prices.push((k, share));
    }
    let other = other.clone();
    for (k, q) in prices {
        x.postings[k].price = Some(Cost::Total(Amount {
            q,
            c: other.clone(),
        }));
    }
}
