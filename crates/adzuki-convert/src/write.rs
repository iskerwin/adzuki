//! Writing a worked-out journal as Beancount, and loading what was written to see that it says the same.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;

use adzuki_core::Decimal;
use adzuki_core::data::{Date, ErrorKind, Kind};
use adzuki_engine::{FsSource, Overlay, Stage, load};
use adzuki_syntax::options::is_valid_account;

use crate::{
    Amount, At, Cost, Dialect, Item, Journal, Posting, Real, Refusal, Res, Transaction, refuse,
};

const ROOTS: [&str; 5] = ["Assets", "Liabilities", "Equity", "Income", "Expenses"];

/// What accounts and commodities are to be called, where the user says so.
#[derive(Clone, Debug, Default)]
pub struct Names {
    /// An account of the journal, with those under it, and its Beancount name.
    pub accounts: Vec<(String, String)>,
    /// A commodity of the journal, empty for amounts without one, and its Beancount name.
    pub commodities: Vec<(String, String)>,
}

/// A journal as Beancount.
#[derive(Clone, Debug)]
pub struct Converted {
    pub text: String,
    pub transactions: usize,
    /// What isn't as it was: where first, what, and how many times.
    pub told: Vec<(Option<String>, String, usize)>,
}

pub(crate) fn write(j: &Journal, names: &Names) -> Res<Converted> {
    for (old, new) in &names.accounts {
        let deep = new.contains(':');
        if !(ROOTS.contains(&new.as_str()) || deep && is_valid_account(new, &ROOTS) && plain(new)) {
            return no(format!("{old}={new}: {new:?} isn't a Beancount account"));
        }
    }
    for (old, new) in &names.commodities {
        if !is_currency(new) {
            return no(format!("{old}={new}: {new:?} isn't a Beancount currency"));
        }
    }
    let mut w = Writer::new(j, names)?;
    // each round mends what loading the last one showed
    for _ in 0..8 {
        let out = w.text()?;
        if !w.mend(&out)? {
            return Ok(w.done(out));
        }
    }
    no("what was written doesn't load as it should".into())
}

fn no<T>(why: String) -> Res<T> {
    Err(Refusal { at: None, why })
}

fn plain(name: &str) -> bool {
    name.chars().all(|c| {
        c.is_ascii_alphanumeric() || ":-".contains(c) || !c.is_ascii() && !c.is_whitespace()
    }) && !name.split(':').any(str::is_empty)
}

fn is_currency(s: &str) -> bool {
    let b = s.as_bytes();
    (1..=24).contains(&b.len())
        && b[0].is_ascii_uppercase()
        && b.iter()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || b"'._-".contains(c))
        && b.last().is_some_and(u8::is_ascii_alphanumeric)
}

/// A currency by its sign, where the sign is only its.
fn by_sign(s: &str) -> Option<&'static str> {
    Some(match s {
        "$" => "USD",
        "€" => "EUR",
        "£" => "GBP",
        "₹" => "INR",
        "₩" => "KRW",
        "₽" => "RUB",
        "₿" => "BTC",
        "₺" => "TRY",
        "₫" => "VND",
        "₪" => "ILS",
        "₴" => "UAH",
        "฿" => "THB",
        _ => return None,
    })
}

fn root(name: &str) -> Option<&'static str> {
    Some(match name.to_lowercase().as_str() {
        "asset" | "assets" | "资产" => "Assets",
        "liability" | "liabilities" | "debt" | "debts" | "负债" => "Liabilities",
        "equity" | "权益" | "所有者权益" => "Equity",
        "revenue" | "revenues" | "income" | "收入" => "Income",
        "expense" | "expenses" | "支出" | "费用" => "Expenses",
        _ => return None,
    })
}

/// How a posting is written when it isn't as the journal has it.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd)]
enum Method {
    Strict,
    Fifo,
    None,
}

struct Written {
    text: String,
    /// The line of each transaction, by its place among the items.
    lines: Vec<(usize, usize)>,
}

struct Writer<'a> {
    j: &'a Journal,
    names: &'a Names,
    /// The Beancount name of each account that has postings or is declared.
    accounts: BTreeMap<String, String>,
    commodities: BTreeMap<String, String>,
    /// Commodities held at cost.
    lots: BTreeSet<String>,
    methods: BTreeMap<String, Method>,
    /// Transactions that need what their tool rounded away.
    rounded: BTreeMap<usize, Vec<Amount>>,
    rounding: String,
    /// Balances after each date, by account and commodity.
    balances: BTreeMap<(String, String), Vec<(Date, Decimal)>>,
    told: Vec<(Option<String>, String, usize)>,
    /// What there was to tell of the names alone.
    named: Vec<(Option<String>, String, usize)>,
}

fn transactions(j: &Journal) -> impl Iterator<Item = (usize, &Transaction)> {
    (j.items.iter().enumerate()).filter_map(|(i, x)| match x {
        Item::Transaction(t) => Some((i, t)),
        _ => None,
    })
}

/// Whether Beancount gets the posting: one that is real and says how much of what.
fn kept(p: &Posting) -> Option<&Amount> {
    p.amount
        .as_ref()
        .filter(|a| p.real == Real::Yes && !(a.c.is_empty() && a.q.is_zero()))
}

impl<'a> Writer<'a> {
    fn new(j: &'a Journal, names: &'a Names) -> Res<Self> {
        let mut w = Self {
            j,
            names,
            accounts: BTreeMap::new(),
            commodities: BTreeMap::new(),
            lots: BTreeSet::new(),
            methods: BTreeMap::new(),
            rounded: BTreeMap::new(),
            rounding: String::new(),
            balances: BTreeMap::new(),
            told: Vec::new(),
            named: Vec::new(),
        };
        w.name_accounts()?;
        w.name_commodities()?;
        for (_, x) in transactions(j) {
            for p in &x.postings {
                if p.lot.is_some()
                    && let Some(a) = kept(p)
                {
                    w.lots.insert(a.c.clone());
                }
            }
        }
        w.add_up();
        w.named.clone_from(&w.told);
        Ok(w)
    }

    fn name_accounts(&mut self) -> Res<()> {
        let kinds: HashMap<&str, char> = (self.j.accounts.iter())
            .filter_map(|a| Some((a.name.as_str(), a.kind?)))
            .collect();
        let mut taken = Taken::default();
        let used = transactions(self.j)
            .flat_map(|(_, x)| &x.postings)
            .filter(|p| kept(p).is_some())
            .map(|p| (Some(&p.at), p.account.as_str()));
        let declared = self.j.accounts.iter().map(|a| (None, a.name.as_str()));
        for (at, old) in used.chain(declared) {
            if self.accounts.contains_key(old) {
                continue;
            }
            let mut up = Some(old);
            let mut kind = None;
            while let Some(n) = up {
                kind = kind.or_else(|| kinds.get(n).copied());
                up = n.rsplit_once(':').map(|x| x.0);
            }
            let Some(new) = taken.name(old, kind, &self.names.accounts) else {
                let Some(at) = at else {
                    self.tell(
                        None,
                        "an account declared but not used isn't kept, its type being unknown",
                    );
                    continue;
                };
                let top = old.split(':').next().unwrap_or(old);
                return refuse(
                    at,
                    format!(
                        "what kind of account {top:?} is isn't known: say so with --account {top}=Expenses:{} or another",
                        clean(top)
                    ),
                );
            };
            let new = if new.contains(':') {
                new
            } else if at.is_none() {
                // a top account, which Beancount has anyway
                continue;
            } else {
                taken.free(format!("{new}:Other"), old)
            };
            if new.to_lowercase().replace('-', " ") != old.to_lowercase().replace('-', " ")
                && new.ends_with(|c: char| c.is_ascii_digit())
                && !old.ends_with(|c: char| c.is_ascii_digit())
            {
                self.tell(
                    None,
                    format!("{old} is called {new}, since another account has its name"),
                );
            }
            self.accounts.insert(old.to_owned(), new);
        }
        self.rounding = taken.free("Equity:Rounding".into(), "");
        Ok(())
    }

    fn name_commodities(&mut self) -> Res<()> {
        let mut used: Vec<(Option<At>, String)> = Vec::new();
        let mut see = |at: Option<&At>, c: &str| {
            if !used.iter().any(|u| u.1 == c) {
                used.push((at.cloned(), c.to_owned()));
            }
        };
        for i in &self.j.items {
            match i {
                Item::Transaction(x) => {
                    for p in &x.postings {
                        let Some(a) = kept(p) else { continue };
                        see(Some(&p.at), &a.c);
                        let lot = p.lot.as_ref().and_then(|l| l.price.as_ref());
                        for c in lot.into_iter().chain(&p.price) {
                            see(Some(&p.at), c.commodity());
                        }
                        if let Some(a) = p.assertion.as_ref().filter(|a| !a.amount.c.is_empty()) {
                            see(Some(&p.at), &a.amount.c);
                        }
                    }
                }
                Item::Price {
                    commodity, amount, ..
                } => {
                    see(None, commodity);
                    see(None, &amount.c);
                }
                _ => {}
            }
        }
        if self.j.dialect == Dialect::Ledger {
            let times: Vec<&str> = (used.iter().map(|u| u.1.as_str()))
                .filter(|c| ["s", "m", "h"].contains(c))
                .collect();
            if let [a, b, ..] = times[..] {
                return no(format!(
                    "{a} and {b} are times to ledger, which adds them up: use one of them"
                ));
            }
        }
        let mut taken: HashMap<String, String> = HashMap::new();
        for (at, old) in used {
            let refused = |why: String| {
                Err(Refusal {
                    at: at.clone(),
                    why,
                })
            };
            let said = self.names.commodities.iter().find(|n| n.0 == old);
            let new = if let Some((_, new)) = said {
                new.clone()
            } else {
                match old.as_str() {
                    "" => {
                        return refused(
                            "an amount has no commodity: say which it is with --commodity =CNY or another".into(),
                        );
                    }
                    "¥" | "￥" => {
                        return refused(format!(
                            "{old} can be CNY or JPY: say which with --commodity {old}=CNY"
                        ));
                    }
                    _ => {}
                }
                match by_sign(&old).map(str::to_owned).or_else(|| currency(&old)) {
                    Some(c) => c,
                    None => {
                        return refused(format!(
                            "the commodity {old:?} can't be a currency's name: give one with --commodity '{old}=NAME'"
                        ));
                    }
                }
            };
            if let Some(other) = taken.insert(new.clone(), old.clone())
                && said.is_none()
                && !self.names.commodities.iter().any(|n| n.0 == other)
            {
                return refused(format!(
                    "{other:?} and {old:?} would both be {new}: if they are the same say so with --commodity \
                     '{old}={new}', or else give one another name"
                ));
            }
            self.commodities.insert(old, new);
        }
        Ok(())
    }

    fn tell(&mut self, at: Option<&At>, what: impl Into<String>) {
        let what = what.into();
        match self.told.iter_mut().find(|t| t.1 == what) {
            Some(t) => t.2 += 1,
            None => self.told.push((at.map(ToString::to_string), what, 1)),
        }
    }

    /// Beancount's balances after each date with a posting.
    fn add_up(&mut self) {
        let mut days: BTreeMap<(String, String), BTreeMap<Date, Decimal>> = BTreeMap::new();
        for (_, x) in transactions(self.j) {
            for p in &x.postings {
                let Some(a) = kept(p) else { continue };
                let key = (
                    self.accounts[&p.account].clone(),
                    self.commodities[&a.c].clone(),
                );
                let q = days
                    .entry(key)
                    .or_default()
                    .entry(x.date)
                    .or_insert(Decimal::ZERO);
                *q = *q + a.q;
            }
        }
        for (key, days) in days {
            let mut sum = Decimal::ZERO;
            let all = days.into_iter().map(|(d, q)| {
                sum = sum + q;
                (d, sum)
            });
            self.balances.insert(key, all.collect());
        }
    }

    /// What Beancount would find in an account at the end of `day`, those under it included; by currency.
    fn balance(&self, account: &str, day: Date) -> BTreeMap<String, Decimal> {
        let mut out = BTreeMap::new();
        let under = format!("{account}:");
        let from = (account.to_owned(), String::new());
        for ((a, c), days) in self.balances.range(from..) {
            if a != account && !a.starts_with(&under) {
                // names that sort between an account and those under it
                if a.starts_with(account) {
                    continue;
                }
                break;
            }
            let n = days.partition_point(|d| d.0 <= day);
            let q = if n == 0 { Decimal::ZERO } else { days[n - 1].1 };
            let sum = out.entry(c.clone()).or_insert(Decimal::ZERO);
            *sum = *sum + q;
        }
        out
    }

    fn amount(&self, a: &Amount) -> String {
        let q = if a.q.is_zero() { a.q.abs() } else { a.q };
        format!("{} {}", q.to_fixed(), self.commodities[&a.c])
    }

    fn cost(&self, p: &Posting, a: &Amount) -> String {
        let (price, date, label) = match &p.lot {
            Some(l) => (l.price.as_ref(), l.date, l.label.as_deref()),
            // what is bought of a commodity whose lots are sold by their cost
            None if self.lots.contains(&a.c) && !a.q.is_sign_negative() && !a.q.is_zero() => {
                (p.price.as_ref(), None, None)
            }
            None => (None, None, None),
        };
        let Some(price) = price else {
            return String::new();
        };
        let (open, close, a) = match price {
            Cost::Unit(a) => ("{", "}", a),
            Cost::Total(a) => ("{{", "}}", a),
        };
        let mut s = format!(" {open}{}", self.amount(a));
        if let Some(d) = date {
            s += &format!(", {d}");
        }
        if let Some(l) = label {
            s += &format!(", {}", quoted(l));
        }
        if a_letter(&s) {
            // Beancount doesn't take a currency of one letter right before the brace
            s.push(' ');
        }
        s + close
    }

    /// What a written posting counts for in Beancount.
    fn weight(&self, p: &Posting, a: &Amount) -> Amount {
        let lot = p.lot.as_ref().and_then(|l| l.price.as_ref());
        lot.or(p.price.as_ref())
            .map_or_else(|| a.clone(), |c| c.of(a.q))
    }

    fn text(&mut self) -> Res<Written> {
        self.told.clone_from(&self.named);
        for (at, what) in &self.j.told {
            self.tell(Some(at), what.clone());
        }
        let mut out = String::new();
        self.head(&mut out);
        let mut lines = Vec::new();
        let mut line = out.matches('\n').count() + 1;
        let mut asserted = BTreeSet::new();
        let mut after_comment = false;
        for (i, item) in self.j.items.iter().enumerate() {
            let mut s = String::new();
            let comment = matches!(item, Item::Comment(_));
            if !(comment && after_comment) {
                s.push('\n');
            }
            match item {
                Item::Comment(t) => remark(&mut s, "", t),
                Item::Rule(_) => continue,
                Item::Left(what, text) => {
                    self.tell(None, format!("this is only a comment: {what}"));
                    remark(&mut s, "", &format!("{}'s {what}:", self.j.dialect.name()));
                    for l in text {
                        remark(&mut s, "", l);
                    }
                }
                Item::Price {
                    date,
                    commodity,
                    amount,
                } => {
                    let c = &self.commodities[commodity];
                    if *c == self.commodities[&amount.c] {
                        self.tell(None, "a price of a commodity in itself isn't kept");
                        continue;
                    }
                    if after_comment {
                        s.clear();
                    }
                    let _ = writeln!(s, "{date} price {c} {}", self.amount(amount));
                }
                Item::Transaction(x) => {
                    if after_comment {
                        s.clear();
                    }
                    lines.push((i, line + s.matches('\n').count()));
                    self.transaction(&mut s, i, x, &mut asserted);
                }
            }
            after_comment = comment;
            line += s.matches('\n').count();
            out += &s;
        }
        Ok(Written { text: out, lines })
    }

    fn head(&mut self, out: &mut String) {
        let dates = self.j.items.iter().filter_map(|i| match i {
            Item::Transaction(x) => Some(x.date),
            Item::Price { date, .. } => Some(*date),
            _ => None,
        });
        let first = dates.min().unwrap_or(Date {
            year: 1970,
            month: 1,
            day: 1,
        });
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        let (mut totals, mut opened) = (false, BTreeMap::new());
        for (i, x) in transactions(self.j) {
            for p in &x.postings {
                let Some(a) = kept(p) else { continue };
                let lot = p.lot.as_ref().and_then(|l| l.price.as_ref());
                let costs = lot.into_iter().chain(&p.price);
                totals |= costs.clone().any(|c| matches!(c, Cost::Total(_)));
                *counts.entry(&self.commodities[&a.c]).or_default() += 1;
                let d = opened
                    .entry(self.accounts[&p.account].clone())
                    .or_insert(x.date);
                *d = x.date.min(*d);
            }
            if self.rounded.contains_key(&i) {
                let d = opened.entry(self.rounding.clone()).or_insert(x.date);
                *d = x.date.min(*d);
            }
        }
        if let Some((c, _)) = counts.iter().max_by_key(|c| (c.1, std::cmp::Reverse(c.0))) {
            let _ = writeln!(out, "option \"operating_currency\" \"{c}\"");
        }
        if totals {
            // a total divided and multiplied again is off by a hair
            let _ = writeln!(out, "option \"inferred_tolerance_default\" \"*:0.000001\"");
        }
        out.push('\n');
        let mut done = BTreeSet::new();
        for (old, new) in &self.commodities {
            if !done.insert(new) {
                continue;
            }
            let _ = writeln!(out, "{first} commodity {new}");
            if old != new {
                let _ = writeln!(out, "  was: {}", quoted(old));
            }
            let declared = self.j.commodities.iter().find(|c| c.0 == *old);
            for n in declared.iter().flat_map(|c| &c.1).filter(|n| !n.is_empty()) {
                remark(out, "  ", n);
            }
        }
        out.push('\n');
        // as declared, then the others
        let declared = self.j.accounts.iter().map(|a| &a.name);
        let mut done = BTreeSet::new();
        let mut opens = Vec::new();
        for old in declared.chain(self.accounts.keys()) {
            let Some(new) = self.accounts.get(old) else {
                continue;
            };
            if !done.insert(new.clone()) {
                continue;
            }
            let mut s = format!("{} open {new}", opened.get(new).copied().unwrap_or(first));
            match self.methods.get(new) {
                Some(Method::Fifo) => s += " \"FIFO\"",
                Some(Method::None) => s += " \"NONE\"",
                _ => {}
            }
            s.push('\n');
            if old != new {
                let _ = writeln!(s, "  was: {}", quoted(old));
            }
            let notes = self.j.accounts.iter().find(|a| a.name == *old);
            opens.push((s, notes.map(|a| a.notes.clone()).unwrap_or_default()));
        }
        for (s, notes) in opens {
            *out += &s;
            let n = self.notes(&notes, Of::Other, &[]);
            let own = |k: &str| ["type", "alias", "was"].contains(&k);
            for (k, v) in n.meta.iter().filter(|m| !own(&m.0)) {
                let _ = writeln!(out, "  {k}: {v}");
            }
            for c in n.comments.iter().filter(|c| !c.is_empty()) {
                remark(out, "  ", c);
            }
        }
        if let Some(d) = opened.get(&self.rounding) {
            let _ = writeln!(out, "{d} open {}", self.rounding);
        }
    }

    fn transaction(
        &mut self,
        s: &mut String,
        i: usize,
        x: &Transaction,
        asserted: &mut BTreeSet<(String, String, Date)>,
    ) {
        let mut taken = Vec::new();
        if !x.code.is_empty() {
            taken.push("code");
        }
        if x.date2.is_some() {
            taken.push("date2");
        }
        let notes = self.notes(&x.notes, Of::Transaction, &taken);
        let _ = write!(s, "{} {} ", x.date, x.flag.unwrap_or('*'));
        if let Some(p) = &x.payee {
            let _ = write!(s, "{} ", quoted(p));
        }
        *s += &quoted(&x.text);
        for t in &notes.tags {
            let _ = write!(s, " #{t}");
        }
        s.push('\n');
        if !x.code.is_empty() {
            let _ = writeln!(s, "  code: {}", quoted(&x.code));
        }
        if let Some(d) = x.date2 {
            let _ = writeln!(s, "  date2: {d}");
        }
        for (k, v) in &notes.meta {
            let _ = writeln!(s, "  {k}: {v}");
        }
        for c in &notes.comments {
            remark(s, "  ", c);
        }
        for p in &x.postings {
            let Some(a) = kept(p) else {
                self.aside(s, p);
                continue;
            };
            let flag = p.flag.filter(|f| Some(*f) != x.flag);
            let flag = flag.map(|f| format!("{f} ")).unwrap_or_default();
            let account = &self.accounts[&p.account];
            let _ = write!(
                s,
                "  {flag}{account}  {}{}",
                self.amount(a),
                self.cost(p, a)
            );
            match &p.price {
                Some(Cost::Unit(c)) => *s += &format!(" @ {}", self.amount(c)),
                Some(Cost::Total(c)) => *s += &format!(" @@ {}", self.amount(c)),
                None => {}
            }
            s.push('\n');
            if p.lot.is_none()
                && self.lots.contains(&a.c)
                && a.q.is_sign_negative()
                && !a.q.is_zero()
            {
                self.tell(
                    Some(&p.at),
                    format!(
                        "{} is sold here without saying which lot, so its lots stay as they are",
                        a.c
                    ),
                );
            }
            if let Some(d) = p.date {
                self.tell(
                    Some(&p.at),
                    "a posting's own date is only metadata, so its transaction's date counts",
                );
                let _ = writeln!(s, "    date: {d}");
            }
            let taken: &[&str] = if p.date.is_some() { &["date"] } else { &[] };
            let notes = self.notes(&p.notes, Of::Other, taken);
            for (k, v) in &notes.meta {
                let _ = writeln!(s, "    {k}: {v}");
            }
            for c in &notes.comments {
                remark(s, "    ", c);
            }
        }
        for a in self.rounded.get(&i).into_iter().flatten() {
            let q = if a.q.is_zero() { a.q.abs() } else { a.q };
            let _ = writeln!(s, "  {}  {} {}", self.rounding, q.to_fixed(), a.c);
        }
        for p in x.postings.iter().filter(|p| p.real == Real::Yes) {
            self.assertion(s, x, p, asserted);
        }
    }

    /// A posting Beancount has no place for.
    fn aside(&mut self, s: &mut String, p: &Posting) {
        let (a, b) = match p.real {
            Real::Yes => ("", ""),
            Real::Balanced => ("[", "]"),
            Real::Free => ("(", ")"),
        };
        if p.real != Real::Yes {
            self.tell(Some(&p.at), "a virtual posting is only a comment");
        }
        let amount = p
            .amount
            .as_ref()
            .map(|a| format!("  {} {}", a.q.to_fixed(), a.c));
        remark(
            s,
            "  ",
            &format!("{a}{}{b}{}", p.account, amount.unwrap_or_default()),
        );
        for n in &p.notes {
            remark(s, "    ", n);
        }
    }

    /// A balance assertion, for the day after, if it is still true there.
    fn assertion(
        &mut self,
        s: &mut String,
        x: &Transaction,
        p: &Posting,
        asserted: &mut BTreeSet<(String, String, Date)>,
    ) {
        let (Some(a), Some(account)) = (&p.assertion, self.accounts.get(&p.account).cloned())
        else {
            return;
        };
        let have = self.balance(&account, x.date);
        let all: Vec<(String, Decimal)> = if a.amount.c.is_empty() {
            have.keys().map(|c| (c.clone(), Decimal::ZERO)).collect()
        } else {
            vec![(self.commodities[&a.amount.c].clone(), a.amount.q)]
        };
        for (c, q) in all {
            let now = have.get(&c).copied().unwrap_or(Decimal::ZERO);
            let next = x.date.next_day();
            if let (true, Some(day)) = (now == q, next) {
                if asserted.insert((account.clone(), c.clone(), day)) {
                    let q = if q.is_zero() { q.abs() } else { q };
                    let _ = writeln!(s, "{day} balance {account}  {} {c}", q.to_fixed());
                }
            } else {
                self.tell(
                    Some(&p.at),
                    "a balance is only a comment, since it isn't so at the end of its day or without what isn't kept",
                );
                remark(s, "  ", &format!("{account} = {} {c}", q.to_fixed()));
            }
        }
    }

    fn notes(&self, all: &[String], of: Of, taken: &[&str]) -> Notes {
        let mut n = Notes::default();
        for note in all {
            let mut whole = true;
            for (k, v) in match self.j.dialect {
                Dialect::Hledger => hledger_tags(note, &mut whole),
                Dialect::Ledger => ledger_tags(note, &mut whole),
            } {
                if v.is_empty() && of == Of::Transaction && is_tag(&k) {
                    if !n.tags.contains(&k) {
                        n.tags.push(k);
                    }
                    continue;
                }
                if k == "date" && taken.contains(&"date") && self.j.dialect == Dialect::Hledger {
                    // it is the posting's date
                    continue;
                }
                let key = meta_key(&k).filter(|k| !taken.contains(&k.as_str()));
                let Some(key) = key else {
                    whole = false;
                    continue;
                };
                // only a transaction has tags
                if v.is_empty() {
                    if !n.meta.iter().any(|m| m.0 == key) {
                        n.meta.push((key, "TRUE".into()));
                    }
                    continue;
                }
                // the same key again adds its value
                match n.meta.iter_mut().find(|m| m.0 == key) {
                    Some(m) if m.1 == "TRUE" => m.1 = quoted(&v),
                    Some(m) => {
                        let was = m.1.trim_end_matches('"').to_owned();
                        let more = quoted(&v);
                        m.1 = format!("{was}, {}", &more[1..]);
                    }
                    None => n.meta.push((key, quoted(&v))),
                }
            }
            if !whole {
                n.comments.push(note.clone());
            }
        }
        n
    }

    /// Loads what was written, and learns from it. True if it has to be written again.
    fn mend(&mut self, out: &Written) -> Res<bool> {
        let path = "/adzuki-convert/main.beancount";
        let mut source = Overlay::new(FsSource);
        source.set(path, out.text.clone());
        let l = load(path, &source, Stage::Full);
        let by_line: HashMap<usize, usize> = out.lines.iter().map(|(i, l)| (*l, *i)).collect();
        let (mut again, mut wrong) = (false, None);
        for e in &l.errors {
            let found = by_line.get(&(e.line as usize)).copied();
            let Some((i, Item::Transaction(x))) = found.map(|i| (i, &self.j.items[i])) else {
                let why = format!(
                    "what was written has an error: line {}: {}",
                    e.line, e.message
                );
                wrong = wrong.or(Some(Refusal { at: None, why }));
                continue;
            };
            let to = match e.kind {
                ErrorKind::AmbiguousMatchError => Some(Method::Fifo),
                ErrorKind::ReductionError
                | ErrorKind::BookingError
                | ErrorKind::CategorizationError => Some(Method::None),
                _ => None,
            };
            let mended = match to {
                Some(to) => self.loosen(x, to),
                None if self.rounded.contains_key(&i) => false,
                None => {
                    let left = self.left(x)?;
                    let any = !left.is_empty();
                    if any {
                        self.rounded.insert(i, left);
                    }
                    any
                }
            };
            again |= mended;
            if !mended {
                let why = format!("Beancount doesn't take it: {}", e.message);
                let at = Some(x.at.clone());
                wrong = wrong.or(Some(Refusal { at, why }));
            }
        }
        // one error can bring others with it, so what is left counts only once nothing more can be mended
        if again {
            return Ok(true);
        }
        if let Some(wrong) = wrong {
            return Err(wrong);
        }
        // every transaction moves what it moved
        let mut seen = 0;
        for d in &l.directives {
            let Kind::Transaction { postings, .. } = &d.kind else {
                continue;
            };
            let found = by_line.get(&(d.meta.line as usize)).copied();
            let Some((i, Item::Transaction(x))) = found.map(|i| (i, &self.j.items[i])) else {
                return no(format!("line {} isn't what was written", d.meta.line));
            };
            seen += 1;
            let mut off: BTreeMap<(String, String), Decimal> = BTreeMap::new();
            let mut move_ = |a: &str, c: &str, q: Decimal| {
                let s = off
                    .entry((a.to_owned(), c.to_owned()))
                    .or_insert(Decimal::ZERO);
                *s = *s + q;
            };
            for p in &x.postings {
                if let Some(a) = kept(p) {
                    move_(&self.accounts[&p.account], &self.commodities[&a.c], a.q);
                }
            }
            for a in self.rounded.get(&i).into_iter().flatten() {
                move_(&self.rounding, &a.c, a.q);
            }
            for p in postings {
                let units = p.units.as_ref();
                if let Some((c, q)) =
                    units.and_then(|u| Some((u.currency.as_option()?, u.number.as_option()?)))
                {
                    move_(&p.account, c, -*q);
                }
            }
            if d.date != x.date || off.values().any(|q| !q.is_zero()) {
                return refuse(&x.at, "what was written for it says something else");
            }
        }
        if seen != out.lines.len() {
            return no("some transactions weren't written".into());
        }
        Ok(false)
    }

    /// Books the lots of a transaction's accounts less strictly. False if they already are.
    fn loosen(&mut self, x: &Transaction, to: Method) -> bool {
        let mut any = false;
        for p in &x.postings {
            let Some(a) = kept(p) else { continue };
            if self.cost(p, a).is_empty() {
                continue;
            }
            let account = self.accounts[&p.account].clone();
            let m = self.methods.entry(account).or_insert(Method::Strict);
            if *m < to {
                *m = to;
                any = true;
            } else if *m == Method::Fifo {
                *m = Method::None;
                any = true;
            }
        }
        any
    }

    /// What Beancount finds left over in a transaction that its own tool takes for balanced, turned around.
    fn left(&self, x: &Transaction) -> Res<Vec<Amount>> {
        let mut sums: BTreeMap<String, (Decimal, u32)> = BTreeMap::new();
        let mut priced = 1;
        for p in &x.postings {
            let Some(a) = kept(p) else { continue };
            priced += i64::from(p.price.is_some());
            let w = self.weight(p, a);
            let places = x.places.iter().find(|q| q.0 == w.c).map_or(0, |q| q.1);
            let s = sums
                .entry(self.commodities[&w.c].clone())
                .or_insert((Decimal::ZERO, places));
            *s = (s.0 + w.q, s.1.max(places));
        }
        let mut out = Vec::new();
        for (c, (q, places)) in sums {
            // more than rounding would hide something else
            let half = Decimal::new(false, 5, -(places.cast_signed()) - 1);
            if q.abs() > half * Decimal::new(false, priced.unsigned_abs().into(), 0) {
                return refuse(
                    &x.at,
                    format!("Beancount counts it differently: {q} {c} is left"),
                );
            }
            if q.abs() > Decimal::new(false, 1, -9) {
                out.push(Amount { q: -q, c });
            }
        }
        Ok(out)
    }

    fn done(mut self, out: Written) -> Converted {
        if !self.rounded.is_empty() {
            let (n, to) = (self.rounded.len(), self.rounding.clone());
            self.told.push((
                None,
                format!("a transaction has what was rounded away in {to}"),
                n,
            ));
        }
        for (a, m) in std::mem::take(&mut self.methods) {
            let how = if m == Method::Fifo {
                "its first lots first, since the journal doesn't say which"
            } else {
                "without matching lots (\"NONE\"), since they don't match what was bought"
            };
            self.told.push((None, format!("{a} is reduced {how}"), 1));
        }
        let marked = |f: Option<char>| transactions(self.j).filter(|x| x.1.flag == f).count();
        let unmarked = marked(None);
        if unmarked > 0 && marked(Some('*')) > 0 {
            self.told.push((
                None,
                "an unmarked transaction has *, as cleared ones do".into(),
                unmarked,
            ));
        }
        Converted {
            text: out.text,
            transactions: out.lines.len(),
            told: self.told,
        }
    }
}

/// What a note belongs to.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Of {
    Transaction,
    Other,
}

#[derive(Default)]
struct Notes {
    tags: Vec<String>,
    meta: Vec<(String, String)>,
    comments: Vec<String>,
}

/// New names and whose they are.
#[derive(Default)]
struct Taken {
    /// The new name; the old one, and whether the user gave it.
    by_new: HashMap<String, (String, bool)>,
    by_old: HashMap<(Option<char>, String), (String, bool)>,
}

impl Taken {
    /// The name for `old`; none if its kind isn't known. A top account's is only its root.
    fn name(&mut self, old: &str, kind: Option<char>, said: &[(String, String)]) -> Option<String> {
        self.named(old, kind, said).map(|n| n.0)
    }

    fn named(
        &mut self,
        old: &str,
        kind: Option<char>,
        said: &[(String, String)],
    ) -> Option<(String, bool)> {
        let key = (kind, old.to_owned());
        if let Some(n) = self.by_old.get(&key) {
            return Some(n.clone());
        }
        let new = if let Some((_, new)) = said.iter().find(|s| s.0 == old) {
            (new.clone(), true)
        } else if let Some((up, part)) = old.rsplit_once(':') {
            let (up, given) = self.named(up, kind, said)?;
            let mut part = clean(part);
            if !up.contains(':') && !is_valid_account(&format!("{up}:{part}"), &ROOTS) {
                part.insert(0, 'A');
            }
            (format!("{up}:{part}"), given)
        } else if let Some(r) = root(old) {
            (r.to_owned(), false)
        } else {
            let r = match kind? {
                'A' => "Assets",
                'L' => "Liabilities",
                'E' => "Equity",
                'R' | 'G' => "Income",
                _ => "Expenses",
            };
            let mut part = clean(old);
            if !is_valid_account(&format!("{r}:{part}"), &ROOTS) {
                part.insert(0, 'A');
            }
            (format!("{r}:{part}"), false)
        };
        let new = if new.0.contains(':') && !new.1 {
            (self.free(new.0, old), false)
        } else {
            self.by_new
                .entry(new.0.clone())
                .or_insert((old.to_owned(), true));
            new
        };
        self.by_old.insert(key, new.clone());
        Some(new)
    }

    /// `new`, or with a number if another account has it.
    fn free(&mut self, new: String, old: &str) -> String {
        let mut n = 1;
        loop {
            let name = if n == 1 {
                new.clone()
            } else {
                format!("{new}-{n}")
            };
            match self.by_new.get(&name) {
                // the user wants the two to be one
                Some((_, true)) => return name,
                Some((other, _)) if other != old => n += 1,
                _ => {
                    self.by_new.insert(name.clone(), (old.to_owned(), false));
                    return name;
                }
            }
        }
    }
}

/// Part of an account as Beancount can have it.
fn clean(part: &str) -> String {
    let mut out = String::new();
    for c in part.trim().chars() {
        if c.is_ascii_alphanumeric() || !c.is_ascii() && !c.is_whitespace() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let out = out.trim_end_matches('-');
    let mut chars = out.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().chain(chars).collect(),
        None => "X".into(),
    }
}

fn currency(old: &str) -> Option<String> {
    let mut s = String::new();
    for c in old.trim().chars() {
        match c {
            _ if c.is_ascii_alphanumeric() || "'._-".contains(c) => s.push(c.to_ascii_uppercase()),
            _ if c.is_ascii() => s.push('-'),
            _ => return None,
        }
    }
    if !s.starts_with(|c: char| c.is_ascii_alphabetic()) {
        s.insert(0, 'C');
    }
    let s = s
        .trim_end_matches(|c: char| !c.is_ascii_alphanumeric())
        .to_owned();
    is_currency(&s).then_some(s)
}

/// Whether the last word is a single letter.
fn a_letter(s: &str) -> bool {
    s.rsplit(' ').next().is_some_and(|w| w.len() == 1)
}

fn quoted(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

fn remark(s: &mut String, indent: &str, text: &str) {
    let text = text.trim_end();
    let _ = writeln!(s, "{}", format!("{indent}; {text}").trim_end());
}

fn is_tag(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_/.".contains(c))
}

fn meta_key(s: &str) -> Option<String> {
    let mut chars = s.chars();
    let first = chars.next()?.to_ascii_lowercase();
    let key: String = std::iter::once(first).chain(chars).collect();
    let good = first.is_ascii_lowercase()
        && key.len() > 1
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_".contains(c));
    // Beancount keeps these for itself
    (good && key != "filename" && key != "lineno").then_some(key)
}

/// The tags in a note, and whether they are all of it.
fn hledger_tags(note: &str, whole: &mut bool) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for part in note.split(',') {
        let tag = part.split_once(':').and_then(|(before, value)| {
            let name = before
                .split_whitespace()
                .last()
                .filter(|n| before.ends_with(*n))?;
            Some((name, value.trim(), before.trim() == name))
        });
        match tag {
            // an address is no tag, though hledger takes it for one
            Some((_, v, _)) if v.starts_with("//") => *whole = false,
            Some((n, v, only)) => {
                *whole &= only;
                if !n.starts_with('_') {
                    out.push((n.to_owned(), v.to_owned()));
                }
            }
            None => *whole = false,
        }
    }
    out
}

fn ledger_tags(note: &str, whole: &mut bool) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = note;
    let mut first = true;
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            return out;
        }
        let n = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let (w, after) = rest.split_at(n);
        if w.len() > 1 && w.starts_with(':') && w.ends_with(':') {
            let all = w.split(':').filter(|t| !t.is_empty());
            out.extend(all.map(|t| (t.to_owned(), String::new())));
        } else if first && w.len() > 1 && w.ends_with(':') {
            out.push((w.trim_end_matches(':').to_owned(), after.trim().to_owned()));
            return out;
        } else {
            *whole = false;
        }
        first = false;
        rest = after;
    }
}
