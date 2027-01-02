//! What the form for money spent, earned and moved writes, and what it offers (docs/daily.md). The form sends what was
//! typed; the transaction is made here, so that the browser version writes the same.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};

use adzuki_core::data::{Directive, Kind, MetaValue, Posting};
use adzuki_core::{Date, Decimal};
use adzuki_dues::claims::{self as claim, Claims};
use adzuki_dues::people::{PERSON, people};
use adzuki_edit::intent::{NewPosting, NewTxn, quoted};
use adzuki_plan::subs;
use adzuki_settings::{Settings, texts};
use serde_json::{Value, json};

use crate::book::Book;
use crate::edit::text;
use crate::icons::{SYMBOLS, chinese, of_symbol, picture};
use crate::journal::parts;
use crate::money::veiled;
use crate::shared::{COLORS, usual_id};
use crate::words::Words;

/// Where a bank's fee goes, once the ledger opens it.
const FEES: &str = "Fee:Bank";
/// Where a discount goes unless it is said.
const REWARDS: &str = "Rewards";
/// How long ago what is offered may have been.
const RECENT: i64 = 120;

// ── numbers ──

/// `n` to `places`, half away from zero, as banks round.
fn round(n: Decimal, places: i32) -> Decimal {
    let drop = -places - n.exponent();
    if drop <= 0 {
        return pad(n, places);
    }
    let Some(unit) = 10u128.checked_pow(drop.unsigned_abs()) else {
        return Decimal::new(false, 0, -places);
    };
    let c = n.coefficient();
    let up = u128::from(c % unit >= unit - c % unit);
    Decimal::new(n.is_sign_negative(), c / unit + up, -places)
}

/// At least `places` of them.
fn pad(n: Decimal, places: i32) -> Decimal {
    if n.exponent() <= -places {
        return n;
    }
    n.quantize(Decimal::new(false, 1, -places)).unwrap_or(n)
}

/// `s` without the commas or spaces that group thousands, as in `1,234,567`; `None` when a comma
/// sits anywhere else, as in `1,2`, which would otherwise be taken for twelve.
pub fn ungrouped(s: &str) -> Option<String> {
    let all: Vec<char> = s.chars().collect();
    let digit = |i: Option<usize>| {
        i.and_then(|i| all.get(i))
            .is_some_and(|c| c.is_ascii_digit() || ('０'..='９').contains(c))
    };
    let mut out = String::new();
    for (i, &c) in all.iter().enumerate() {
        let comma = matches!(c, ',' | '，');
        if !comma && !c.is_whitespace() {
            out.push(c);
            continue;
        }
        let between = digit(i.checked_sub(1)) && digit(Some(i + 1));
        // a group is three digits and no more
        let group = (1..=3).all(|k| digit(Some(i + k))) && !digit(Some(i + 4));
        if between && !group || comma && !between {
            return None;
        }
    }
    Some(out)
}

/// A sum as typed: `12.5`, `1,234+8×3`, `(30-5)÷4`. Whether it was one number comes with it.
struct Sum<'a> {
    left: std::iter::Peekable<std::str::Chars<'a>>,
    depth: u32,
}

impl Sum<'_> {
    fn read(s: &str) -> Option<(Decimal, bool)> {
        let plain: String = ungrouped(s)?
            .chars()
            .map(|c| match c {
                '０'..='９' | '．' | '＋' | '－' | '＊' | '／' | '（' | '）' => {
                    char::from_u32(c as u32 - 0xfee0).unwrap_or(c)
                }
                '。' => '.',
                '×' | 'x' | 'X' => '*',
                '÷' => '/',
                '−' | '–' => '-',
                c => c,
            })
            .collect();
        let mut it = Sum {
            left: plain.chars().peekable(),
            depth: 0,
        };
        let n = it.terms()?;
        let one = !plain.contains(['+', '-', '*', '/', '(']);
        it.left.next().is_none().then_some((n, one))
    }

    fn terms(&mut self) -> Option<Decimal> {
        let mut n = self.factors()?;
        while let Some(&op @ ('+' | '-')) = self.left.peek() {
            self.left.next();
            let m = self.factors()?;
            n = if op == '+' { n + m } else { n - m };
        }
        Some(n)
    }

    fn factors(&mut self) -> Option<Decimal> {
        let mut n = self.one()?;
        while let Some(&op @ ('*' | '/')) = self.left.peek() {
            self.left.next();
            let m = self.one()?;
            n = if op == '*' {
                n * m
            } else {
                n.checked_div(m).ok()?
            };
        }
        Some(n)
    }

    fn one(&mut self) -> Option<Decimal> {
        self.depth += 1;
        if self.depth > 50 {
            return None;
        }
        let n = match self.left.peek()? {
            '-' => {
                self.left.next();
                -self.one()?
            }
            '(' => {
                self.left.next();
                let n = self.terms()?;
                (self.left.next()? == ')').then_some(n)?
            }
            _ => {
                let mut digits = String::new();
                while let Some(c) = self.left.next_if(|c| c.is_ascii_digit() || *c == '.') {
                    digits.push(c);
                }
                if digits.starts_with('.') {
                    digits.insert(0, '0');
                }
                Decimal::from_literal(digits.trim_end_matches('.'))?
            }
        };
        self.depth -= 1;
        Some(n)
    }
}

/// What a sum comes to, in a currency's digits.
pub fn sum(book: &Book, typed: &str, currency: &str) -> Option<String> {
    let (n, _) = Sum::read(typed)?;
    Some(round(n, book.precisions.places(currency)).to_fixed())
}

// ── the ledger ──

fn under(account: &str, root: &str) -> bool {
    account
        .strip_prefix(root)
        .is_some_and(|r| r.is_empty() || r.starts_with(':'))
}

fn leaf(account: &str) -> &str {
    account.rsplit(':').next().unwrap_or(account)
}

/// What the ledger says of its accounts' currencies.
struct Money<'a> {
    /// The ones an account was opened for.
    opened: HashMap<&'a str, &'a [String]>,
    /// How often each was on it.
    used: HashMap<&'a str, HashMap<&'a str, usize>>,
}

impl<'a> Money<'a> {
    fn read(book: &'a Book) -> Self {
        let mut opened = HashMap::new();
        let mut used: HashMap<&str, HashMap<&str, usize>> = HashMap::new();
        for d in &book.ledger.directives {
            match &d.kind {
                Kind::Open {
                    account,
                    currencies: Some(c),
                    ..
                } => {
                    opened.insert(account.as_str(), c.as_slice());
                }
                Kind::Transaction { postings, .. } => {
                    for p in postings.iter().filter(|p| p.cost.is_none()) {
                        if let Some((_, c)) = p.units.as_ref().and_then(parts) {
                            *used.entry(&p.account).or_default().entry(c).or_default() += 1;
                        }
                    }
                }
                _ => {}
            }
        }
        Self { opened, used }
    }

    /// The currency an account is kept in: the only one it was opened for, else the one it was used with most.
    fn of(&self, account: &str) -> Option<&'a str> {
        if let Some([one]) = self.opened.get(account) {
            return Some(one);
        }
        let used = self.used.get(account)?.iter();
        used.max_by_key(|(c, n)| (**n, Reverse(**c)))
            .map(|(c, _)| *c)
    }

    /// Whether it may hold `currency` too.
    fn holds(&self, account: &str, currency: &str) -> bool {
        let opened = self.opened.get(account);
        opened.is_some_and(|all| all.iter().any(|c| c == currency))
            || self
                .used
                .get(account)
                .is_some_and(|all| all.contains_key(currency))
    }
}

/// The subscriptions' links.
fn links(book: &Book) -> Vec<String> {
    let rules = crate::plan::plans(book).rules;
    let subs = rules.into_iter().filter_map(|r| r.sub);
    subs.map(|s| s.link).collect()
}

fn fees(book: &Book) -> Option<String> {
    let account = format!("{}:{FEES}", book.ledger.options.root_names()[4]);
    open(book, &account).then_some(account)
}

fn open(book: &Book, account: &str) -> bool {
    book.accounts.contains(account) && !book.closed.contains_key(account)
}

// ── what is written ──

/// The transaction, and the account it needs opened first with the text that does.
pub type Made = (NewTxn, Option<(String, String)>);

struct Form<'a> {
    v: &'a Value,
    w: &'a Words,
    book: &'a Book,
    money: Money<'a>,
}

fn post(account: &str, n: Decimal, currency: &str) -> NewPosting {
    NewPosting {
        account: account.to_owned(),
        units: Some((n, currency.to_owned())),
        ..NewPosting::default()
    }
}

/// Takes `n` more from the posting that pays in `currency`, or from the account by itself.
fn take(postings: &mut Vec<NewPosting>, account: &str, n: Decimal, currency: &str) {
    let pays = postings.iter_mut().find_map(|p| {
        let (had, c) = p.units.as_mut()?;
        (p.account == account && c == currency && had.is_sign_negative()).then_some(had)
    });
    match pays {
        Some(had) => *had = *had - n,
        None => postings.push(post(account, -n, currency)),
    }
}

impl<'a> Form<'a> {
    fn field(&self, k: &str) -> &'a str {
        text(self.v, k).trim()
    }

    fn says<T>(&self, e: &str) -> Result<T, String> {
        Err(e.to_owned())
    }

    /// As many as the ledger writes for the currency: three for a dinar, none for a yen.
    fn places(&self, currency: &str) -> i32 {
        self.book.precisions.places(currency)
    }

    /// An account the ledger has.
    fn account(&self, k: &str) -> Result<&'a str, String> {
        self.known(self.field(k))
    }

    fn known(&self, a: &'a str) -> Result<&'a str, String> {
        if self.book.accounts.contains(a) {
            return Ok(a);
        }
        Err(format!("{} {a}", self.w.no_account))
    }

    /// An amount above zero: a sum is rounded as money is, a number is as typed. A currency may follow it.
    fn amount(&self, typed: &'a str, currency: &'a str) -> Result<(Decimal, &'a str), String> {
        let bad = || self.w.bad_amount.to_owned();
        let (n, c) = match typed.rsplit_once(char::is_whitespace) {
            Some((n, c)) if c.starts_with(|c: char| c.is_ascii_uppercase()) => (n, c),
            _ => (typed, currency),
        };
        let (n, one) = Sum::read(n).ok_or_else(bad)?;
        let places = self.places(c);
        let n = if one {
            pad(n, places)
        } else {
            round(n, places)
        };
        if n.is_zero() || n.is_sign_negative() {
            return Err(bad());
        }
        Ok((n, c))
    }

    fn optional(&self, k: &str, currency: &'a str) -> Result<Option<(Decimal, &'a str)>, String> {
        match self.field(k) {
            "" => Ok(None),
            typed => self.amount(typed, currency).map(Some),
        }
    }

    fn txn(&self, date: Date) -> NewTxn {
        let mut t = NewTxn::new(date, self.field("narration"));
        t.payee = Some(self.field("payee").to_owned()).filter(|p| !p.is_empty());
        t.flag = if self.field("flag") == "!" { '!' } else { '*' };
        for m in self.field("marks").split_whitespace() {
            let (all, m) = match m.strip_prefix('^') {
                Some(link) => (&mut t.links, link),
                None => (&mut t.tags, m.trim_start_matches('#')),
            };
            if !all.iter().any(|x| x == m) {
                all.push(m.to_owned());
            }
        }
        t
    }

    // ── moved ──

    fn moved(&self, date: Date) -> Result<Made, String> {
        let (from, to) = (self.account("from")?, self.account("to")?);
        let own = self.money.of(from).unwrap_or("");
        let named = self.field("currency");
        let sent = if named.is_empty() { own } else { named };
        let (amount, sent) = self.amount(self.field("sum"), sent)?;
        let into = self.money.of(to).unwrap_or(sent);
        let got = self.optional("received", into)?;
        // in the same currency what comes in is what was sent: a difference is a fee, said as one
        if got.is_some_and(|(n, c)| c == sent && n != amount) {
            return self.says(self.w.received_differs);
        }
        let exchanged = got.filter(|(_, c)| *c != sent);
        if exchanged.is_none() && from == to {
            return self.says(self.w.same_account);
        }
        if exchanged.is_none() && into != sent && !self.money.holds(to, sent) {
            return Err(format!("{} {into}", self.w.needs_received));
        }
        let got_in = exchanged.map_or(sent, |(_, c)| c);

        let mode = self.field("fee_mode");
        let payer = match mode {
            "separate" => self.account("fee_account")?,
            "deducted" => to,
            _ => from,
        };
        let fee_in = match mode {
            "separate" => self.money.of(payer).unwrap_or(sent),
            "deducted" => got_in,
            _ => sent,
        };
        let fee = self.optional("fee", fee_in)?;
        let zero = Decimal::new(false, 0, 0);
        let part = |m: &str| match fee {
            Some((n, c)) if mode == m => {
                if c == fee_in {
                    Ok(n)
                } else {
                    Err(format!("{} {fee_in}", self.w.fee_in))
                }
            }
            _ => Ok(zero),
        };
        let principal = amount - part("included")?;
        let gross = match exchanged {
            Some((n, _)) => n + part("deducted")?,
            None => principal,
        };
        let left = |n: Decimal| !n.is_zero() && !n.is_sign_negative();
        if !left(principal) || !left(gross - part("deducted")?) {
            return self.says(self.w.fee_too_much);
        }

        let mut t = self.txn(date);
        let names = [short(from), short(to)];
        let cards = format!("{}:CreditCard", self.book.ledger.options.root_names()[1]);
        let mut words = |payee: String, narration: String| {
            t.payee.get_or_insert(payee);
            if t.narration.is_empty() {
                t.narration = narration;
            }
        };
        let mut arrives = post(to, gross, got_in);
        let tag = if exchanged.is_some() {
            let narration = if from == to {
                format!("{sent} <-> {got_in}")
            } else {
                names.join(" -> ")
            };
            words(institution(to).to_owned(), narration);
            arrives.rest = format!("@@ {principal} {sent}");
            let rate = gross
                .checked_div(principal)
                .map_err(|_| self.w.bad_amount)?;
            let rate = round(rate, 5);
            let rate = quoted(&format!("1 {sent} = {rate} {got_in}"));
            t.meta.push(("exchange_rate".to_owned(), rate));
            Some("fx")
        } else if to.starts_with(&cards) {
            words(format!("{} Credit Card", leaf(to)), "Repayment".to_owned());
            None
        } else {
            words("Transfer".to_owned(), names.join(" -> "));
            Some("transfer")
        };
        if let Some(tag) = tag {
            t.tags.retain(|x| x != "fx" && x != "transfer");
            t.tags.insert(0, tag.to_owned());
        }
        t.postings = vec![post(from, -principal, sent), arrives];
        if let Some((n, c)) = fee {
            self.charge(&mut t, payer, n, c, mode)?;
        }
        Ok((t, None))
    }

    /// The fee, and who paid it.
    fn charge(
        &self,
        t: &mut NewTxn,
        payer: &str,
        n: Decimal,
        currency: &str,
        mode: &str,
    ) -> Result<(), String> {
        let account = fees(self.book).ok_or(self.w.no_fees)?;
        t.postings.push(post(&account, n, currency));
        take(&mut t.postings, payer, n, currency);
        if matches!(mode, "included" | "deducted" | "separate") {
            t.meta.push(("fee_mode".to_owned(), quoted(mode)));
        }
        if mode == "separate" {
            t.meta.push(("fee_account".to_owned(), quoted(payer)));
        }
        Ok(())
    }

    // ── spent and earned ──

    fn spent(&self, date: Date, earned: bool) -> Result<Made, String> {
        let w = self.w;
        let from = self.account("from")?;
        let own = self.money.of(from);
        let named = self.field("currency");
        let first = self.book.operating_currencies.first();
        let billed = [Some(named), own, first.map(String::as_str)];
        let billed = billed.into_iter().flatten().find(|c| !c.is_empty());
        let (amount, billed) = self.amount(self.field("sum"), billed.unwrap_or(""))?;
        let charged = own.unwrap_or(billed);

        // income takes none of what only spending has: refused rather than left out unseen
        if earned {
            let listed = |k: &str| {
                self.v[k].as_array().into_iter().flatten().any(|x| {
                    ["account", "name", "amount"]
                        .iter()
                        .any(|k| !text(x, k).trim().is_empty())
                })
            };
            let typed = ["claim", "discount", "fee"]
                .iter()
                .any(|k| !self.field(k).is_empty());
            if typed || listed("funds") || listed("shares") {
                return self.says(w.not_for_income);
            }
        }
        let mut t = self.txn(date);
        let claimed = self.field("claim");
        let claimed = Some(claimed).filter(|c| !c.is_empty() && !earned);
        let category = if claimed.is_some() {
            Some(self.field("category")).filter(|c| !c.is_empty())
        } else {
            Some(self.account("category")?)
        };
        let of = match claimed {
            Some(_) => self.book.claims().into_iter().next(),
            None => category.map(str::to_owned),
        };
        let mut what = post(&of.ok_or(w.claims_unset)?, amount, billed);
        if let Some(link) = claimed {
            if link != "own" {
                let link = link.trim_start_matches('^');
                if !claim::is_float(link) || !claim::can_be(link) {
                    return self.says(w.not_an_entry);
                }
                t.links.retain(|l| l != link);
                t.links.push(link.to_owned());
            }
            if !t.tags.iter().any(|x| x == "reimbursed") {
                t.tags.push("reimbursed".to_owned());
            }
            if let Some(c) = category {
                let c = self.known(c)?;
                what.meta.push((claim::CATEGORY.to_owned(), quoted(c)));
            }
            let voucher = self.field("voucher");
            if !voucher.is_empty() {
                let voucher = quoted(voucher);
                what.meta.push((claim::VOUCHER.to_owned(), voucher));
            }
        }

        let list = |k: &str| -> Vec<&'a Value> {
            let all = self.v[k].as_array().into_iter().flatten();
            let said = |x: &&Value| {
                ["account", "name", "amount"]
                    .iter()
                    .any(|k| !text(x, k).trim().is_empty())
            };
            all.filter(said).filter(|_| !earned).collect()
        };
        let (others, shares) = (list("funds"), list("shares"));
        let discount = self.optional("discount", billed)?.filter(|_| !earned);
        if !shares.is_empty() && claimed.is_some() {
            return self.says(w.shared_or_claimed);
        }
        if discount.is_some() && (claimed.is_some() || !shares.is_empty()) {
            return self.says(w.discount_alone);
        }
        let in_parts = !others.is_empty() || discount.is_some();
        let fee_mode = self.field("fee_mode");
        let payer = match fee_mode {
            "separate" => self.account("fee_account")?,
            _ => from,
        };
        let fee_in = self.money.of(payer).unwrap_or(billed);
        let fee = self.optional("fee", fee_in)?.filter(|_| !earned);
        if fee.is_some() && (in_parts || claimed.is_some() || !shares.is_empty()) {
            return self.says(w.fee_alone);
        }

        let paid = self.optional("received", charged)?;
        let rate = self.field("rate");
        // in the bill's own currency the amount paid is the bill: another amount or a rate would be left out
        if charged == billed && (!rate.is_empty() || paid.is_some_and(|(n, _)| n != amount)) {
            return self.says(w.paid_differs);
        }
        let crossed = charged != billed && (paid.is_some() || !rate.is_empty());
        if charged != billed && !crossed && !self.money.holds(from, billed) {
            return Err(format!("{} {charged}", w.needs_paid));
        }
        if crossed && (in_parts || !shares.is_empty()) {
            return Err(format!("{} {billed}", w.one_currency));
        }

        let mut opens = None;
        let mut postings = Vec::new();
        if crossed {
            let places = self.places(charged);
            let total = if rate.is_empty() {
                let (total, c) = paid.unwrap_or((amount, charged));
                if c != charged {
                    return Err(format!("{} {charged}", w.needs_paid));
                }
                let unit = total.checked_div(amount).map_err(|_| w.bad_amount)?;
                let unit = round(unit, 5);
                // the price of one says it when it comes to what was paid
                what.rest = if round(unit * amount, places) == total {
                    format!("@ {unit} {charged}")
                } else {
                    format!("@@ {total} {charged}")
                };
                total
            } else {
                let (r, _) = Sum::read(rate).ok_or(w.bad_amount)?;
                let total = round(r * amount, places);
                if total.is_zero() || total.is_sign_negative() {
                    return self.says(w.bad_amount);
                }
                what.rest = format!("@ {r} {charged}");
                total
            };
            postings.push(what);
            postings.push(post(from, -total, charged));
        } else {
            let mut mine = amount;
            let mut theirs = Vec::new();
            if !shares.is_empty() {
                let people = self.book.owing().receivable;
                let account = people.ok_or(w.people_missing)?;
                for (name, n) in self.shared(&shares, amount, billed)? {
                    mine = mine - n;
                    let mut p = post(&account, n, billed);
                    p.meta.push((PERSON.to_owned(), quoted(name)));
                    theirs.push(p);
                }
                if mine.is_sign_negative() && !mine.is_zero() {
                    return self.says(w.shares_too_much);
                }
                if !self.book.accounts.contains(&account) {
                    let line = format!("{date} open {account}\n");
                    opens = Some((account, line));
                }
            }
            if !mine.is_zero() {
                what.units = Some((mine, billed.to_owned()));
                postings.push(what);
            }
            postings.extend(theirs);
            let mut rest = amount;
            let mut paying = Vec::new();
            for o in others {
                let account = self.known(text(o, "account").trim())?;
                let (n, c) = self.amount(text(o, "amount").trim(), billed)?;
                if account == from {
                    return self.says(w.same_account);
                }
                if c != billed || !self.takes(account, billed) {
                    return Err(format!("{} {billed}", w.one_currency));
                }
                rest = rest - n;
                paying.push(post(account, -n, billed));
            }
            if let Some((n, _)) = discount {
                let account = self.account("discount_account")?;
                if !under(account, self.book.ledger.options.root_names()[3]) {
                    return self.says(w.discount_to);
                }
                if n >= amount {
                    return self.says(w.parts_too_much);
                }
                rest = rest - n;
                paying.push(post(account, -n, billed));
            }
            if rest.is_sign_negative() && !rest.is_zero() {
                return self.says(w.parts_too_much);
            }
            if !rest.is_zero() {
                if in_parts && !self.takes(from, billed) {
                    return Err(format!("{} {billed}", w.one_currency));
                }
                postings.push(post(from, -rest, billed));
            }
            postings.extend(paying);
        }
        if earned {
            for p in &mut postings {
                p.units = p.units.take().map(|(n, c)| (-n, c));
            }
        }
        if shares.is_empty() {
            let who = self.field("person");
            let place = self.book.owing().receivable;
            for p in postings.iter_mut().filter(|_| !who.is_empty()) {
                if place.as_ref().is_some_and(|a| under(&p.account, a)) {
                    p.meta.push((PERSON.to_owned(), quoted(who)));
                }
            }
        }
        // a charge of the one subscription it can be
        let marked = t.links.iter().any(|l| l.starts_with("sub-"));
        if !earned
            && !marked
            && let Some((n, c)) = postings.first().and_then(|p| p.units.as_ref())
        {
            let plans = crate::plan::plans(self.book);
            let payee = t.payee.as_deref().unwrap_or(&t.narration);
            let one = subs::matching(&plans.rules, payee, &postings[0].account, *n, c);
            t.links
                .extend(one.and_then(|r| Some(r.sub.as_ref()?.link.clone())));
        }
        // on top of a subscription's charge, not a new period of it
        if self.v["topup"] == true
            && !earned
            && t.links.iter().any(|l| links(self.book).contains(l))
        {
            t.meta.push(("topup".to_owned(), "TRUE".to_owned()));
        }
        t.postings = postings;
        if let Some((n, c)) = fee {
            if !self.takes(payer, c) {
                return Err(format!("{} {fee_in}", w.fee_in));
            }
            self.charge(&mut t, payer, n, c, fee_mode)?;
        }
        Ok((t, opens))
    }

    /// Petty cash: money handed over before it is spent, owed on the claims account until claims use it up.
    fn advanced(&self, date: Date) -> Result<Made, String> {
        let w = self.w;
        let into = self.account("from")?;
        let entries = &self.book.ledger.directives;
        let claims = self.book.claims().into_iter().next();
        let claims = claims.ok_or(w.no_claims)?;
        let named = Some(self.field("currency")).filter(|c| !c.is_empty());
        let currency = named.or_else(|| self.money.of(into)).unwrap_or("");
        let (n, c) = self.amount(self.field("sum"), currency)?;
        if !self.takes(into, c) {
            let own = self.money.of(into).unwrap_or(c);
            return Err(format!("{} {own}", w.one_currency));
        }
        let mut t = self.txn(date);
        let Some(from) = &t.payee else {
            return self.says(w.float_from);
        };
        let taken = |l: &str| {
            entries.iter().any(|d| match &d.kind {
                Kind::Transaction { links, .. } | Kind::Document { links, .. } => links.contains(l),
                _ => false,
            })
        };
        let words = from.to_lowercase();
        let words = words.split(|c: char| !c.is_ascii_alphanumeric());
        let words: Vec<_> = words.filter(|x| !x.is_empty()).collect();
        let day = date.to_string().replace('-', "");
        let link = [&["float"][..], &words, &[&day]].concat().join("-");
        let more = (2..).map(|i| format!("{link}-{i}"));
        let link = std::iter::once(link.clone())
            .chain(more)
            .find(|l| !taken(l));
        t.links.extend(link);
        if t.narration.is_empty() {
            w.float_received.clone_into(&mut t.narration);
        }
        t.postings = vec![post(&claims, -n, c), post(into, n, c)];
        let known = self.book.accounts.contains(&claims);
        let opens = (!known).then(|| (claims.clone(), format!("{date} open {claims}\n")));
        Ok((t, opens))
    }

    fn takes(&self, account: &str, currency: &str) -> bool {
        self.money.of(account).is_none_or(|c| c == currency) || self.money.holds(account, currency)
    }

    /// What each owes of the bill. The ones without an amount pay the same as the one who paid, who takes the odd cents.
    fn shared(
        &self,
        shares: &[&'a Value],
        amount: Decimal,
        currency: &'a str,
    ) -> Result<Vec<(&'a str, Decimal)>, String> {
        let mut out = Vec::new();
        let mut rest = amount;
        let mut even = 1u128;
        for s in shares {
            let name = text(s, "name").trim();
            if name.is_empty() {
                return self.says(self.w.person_missing);
            }
            if out.iter().any(|(had, _)| *had == name) {
                return self.says(self.w.person_twice);
            }
            let n = match text(s, "amount").trim() {
                "" => {
                    even += 1;
                    None
                }
                typed => {
                    let (n, c) = self.amount(typed, currency)?;
                    if c != currency {
                        return Err(format!("{} {currency}", self.w.one_currency));
                    }
                    rest = rest - n;
                    Some(n)
                }
            };
            out.push((name, n));
        }
        let each = rest.checked_div(Decimal::new(false, even, 0));
        let places = self.places(currency);
        let cent = Decimal::new(false, 1, -places);
        let mut each = round(each.map_err(|_| self.w.bad_amount)?, places);
        if each * Decimal::new(false, even, 0) > rest {
            each = each - cent;
        }
        if even > 1 && (each.is_zero() || each.is_sign_negative()) {
            return self.says(self.w.shares_too_much);
        }
        // the odd cents go round one each, the one who paid first, so no one pays more than a cent over
        let mut odd = rest - each * Decimal::new(false, even, 0);
        if !odd.is_zero() {
            odd = odd - cent;
        }
        Ok(out
            .into_iter()
            .map(|(p, n)| {
                let n = n.unwrap_or_else(|| {
                    if odd.is_zero() || odd.is_sign_negative() {
                        each
                    } else {
                        odd = odd - cent;
                        each + cent
                    }
                });
                (p, n)
            })
            .collect())
    }
}

/// An account's own name; what says nothing by itself gives way to whose it is.
fn short(account: &str) -> &str {
    let last = leaf(account);
    let vague = matches!(last, "Cash" | "Personal" | "Business" | "Stock" | "ETF");
    let all: Vec<&str> = account.split(':').collect();
    if vague && all.len() > 3 { all[2] } else { last }
}

/// The bank an account is at: its third part.
fn institution(account: &str) -> &str {
    account.split(':').nth(2).unwrap_or_else(|| leaf(account))
}

/// The transaction the form asks for, or why there is none; `None` when the form is another one.
pub fn read(book: &Book, v: &Value, date: Date, w: &Words) -> Option<Result<Made, String>> {
    let kind = text(v, "kind");
    if !matches!(kind, "expense" | "income" | "transfer" | "float") {
        return None;
    }
    let form = Form {
        v,
        w,
        book,
        money: Money::read(book),
    };
    Some(match kind {
        "transfer" => form.moved(date),
        "float" => form.advanced(date),
        k => form.spent(date, k == "income"),
    })
}

// ── what is offered ──

/// A transaction of two postings in one currency, without price or cost: the category's side first, or for money
/// moved the side it left.
struct Plain<'a> {
    kind: &'static str,
    of: &'a str,
    own: &'a str,
    n: Decimal,
    currency: &'a str,
}

fn plain<'a>(book: &'a Book, postings: &'a [Posting]) -> Option<Plain<'a>> {
    let [assets, liabilities, _, income, expenses] = book.ledger.options.root_names();
    let own = |a: &str| under(a, assets) || under(a, liabilities);
    let [a, b] = postings else { return None };
    if [a, b].iter().any(|p| p.cost.is_some() || p.price.is_some()) {
        return None;
    }
    let read = |p: &'a Posting| p.units.as_ref().and_then(parts);
    let ((n, c), (m, d)) = (read(a)?, read(b)?);
    if c != d {
        return None;
    }
    let (a, b, n) = match (own(&a.account), own(&b.account)) {
        (false, true) => (a, b, n),
        (true, false) => (b, a, m),
        (true, true) if n.is_sign_negative() => (b, a, m),
        (true, true) => (a, b, n),
        _ => return None,
    };
    let kind = match () {
        () if own(&a.account) && a.account != b.account => "transfer",
        () if under(&a.account, income) => "income",
        () if under(&a.account, expenses) && !n.is_sign_negative() => "expense",
        () => return None,
    };
    Some(Plain {
        kind,
        of: &a.account,
        own: &b.account,
        n: n.abs(),
        currency: c,
    })
}

struct Often<'a> {
    plain: Plain<'a>,
    payee: &'a str,
    narration: &'a str,
    amounts: Vec<Decimal>,
    dates: Vec<Date>,
}

fn month(d: Date) -> i32 {
    i32::from(d.year) * 12 + i32::from(d.month)
}

/// What was written three times or more lately. Its amount comes with it when it is mostly the same; one of every
/// month that this one still lacks comes first, after those the shared settings pin; the hidden ones are left out.
fn often(book: &Book, today: Date, set: &Settings) -> Vec<Value> {
    let mut all: Vec<Often> = Vec::new();
    let mut at: HashMap<(&str, &str, &str, &str, &str), usize> = HashMap::new();
    for d in &book.ledger.directives {
        let Kind::Transaction {
            payee,
            narration,
            postings,
            ..
        } = &d.kind
        else {
            continue;
        };
        if today.ordinal() - d.date.ordinal() > RECENT || d.date > today {
            continue;
        }
        let Some(p) = plain(book, postings) else {
            continue;
        };
        if closed(book, p.of) || closed(book, p.own) {
            continue;
        }
        let payee = payee.as_deref().unwrap_or("");
        let key = match p.kind {
            "transfer" => (p.kind, p.of, p.own, p.currency, ""),
            _ => (payee, narration.as_str(), p.of, p.currency, p.kind),
        };
        let i = *at.entry(key).or_insert_with(|| {
            all.push(Often {
                plain: Plain { ..p },
                payee,
                narration,
                amounts: Vec::new(),
                dates: Vec::new(),
            });
            all.len() - 1
        });
        let o = &mut all[i];
        (o.payee, o.narration, o.plain.own) = (payee, narration, p.own);
        o.amounts.push(p.n);
        o.dates.push(d.date);
    }
    let (pins, hidden) = (set.list("templates_pinned"), set.list("templates_hidden"));
    let id = |o: &Often| {
        let p = &o.plain;
        (p.kind != "transfer").then(|| usual_id(o.payee, o.narration, p.of, p.currency))
    };
    let pin = |o: &Often| id(o).and_then(|i| pins.iter().position(|p| *p == i));
    all.retain(|o| {
        let left_out = id(o).is_some_and(|i| hidden.contains(&i.as_str()));
        !left_out && (o.dates.len() >= 3 || pin(o).is_some())
    });
    let now = month(today);
    let mut rows: Vec<(usize, bool, usize, Value)> = all
        .iter()
        .map(|o| {
            let count = |n: &Decimal| o.amounts.iter().filter(|m| *m == n).count();
            let usual = o.amounts.iter().max_by_key(|n| count(n));
            let usual = usual.filter(|n| count(n) >= 2 && count(n) * 5 >= o.amounts.len() * 3);
            let months: Vec<i32> = o.dates.iter().map(|d| month(*d)).collect();
            let each = |m: i32| months.iter().filter(|x| **x == m).count();
            let mut days: Vec<_> = o.dates.iter().map(|d| i32::from(d.day)).collect();
            days.sort_unstable();
            let monthly = (1..=3).all(|k| each(now - k) > 0) && months.iter().all(|m| each(*m) < 3);
            let due = o.plain.kind != "transfer"
                && monthly
                && each(now) == 0
                && i32::from(today.day) >= days[days.len() / 2] - 2;
            let p = &o.plain;
            let label = match p.kind {
                "transfer" => format!("{} → {}", short(p.own), short(p.of)),
                _ => [o.payee, o.narration, leaf(p.of)]
                    .into_iter()
                    .find(|x| !x.is_empty())
                    .unwrap_or("")
                    .to_owned(),
            };
            let row = json!({
                "kind": p.kind, "label": label, "payee": o.payee, "narration": o.narration, "of": p.of, "own": p.own,
                "currency": p.currency, "amount": usual.filter(|_| !veiled()).map(|n| n.to_fixed()), "due": due,
                "id": id(o), "pinned": pin(o).is_some(),
            });
            (pin(o).unwrap_or(usize::MAX), due, o.dates.len(), row)
        })
        .collect();
    rows.sort_by_key(|(pin, due, n, _)| (*pin, Reverse(*due), Reverse(*n)));
    let mut left: HashMap<String, usize> = HashMap::new();
    let mut few = |r: &Value| {
        let n = left.entry(text(r, "kind").to_owned()).or_default();
        *n += 1;
        *n <= 12
    };
    let rows = rows.into_iter().map(|(.., r)| r);
    rows.filter(|r| few(r)).collect()
}

fn closed(book: &Book, account: &str) -> bool {
    !open(book, account)
}

// A lone catch-all subaccount should not give every category an ellipsis.
fn group_picture(group: &str, account: &str, fallback: &'static str) -> &'static str {
    let icon = picture(account, fallback);
    if icon == "ellipsis" {
        picture(group, icon)
    } else {
        icon
    }
}

/// The accounts under a root by their first part below it, the ones used most first; in each, too.
fn groups(
    book: &Book,
    root: &str,
    used: &HashMap<&str, usize>,
    names: &Names,
    icon: &'static str,
    set: &Settings,
) -> Vec<Value> {
    // the one in each that was used last, on a claim too
    let mut last: HashMap<&str, &str> = HashMap::new();
    for d in &book.ledger.directives {
        let Kind::Transaction { postings, .. } = &d.kind else {
            continue;
        };
        for p in postings {
            let was = match p.meta.as_ref().and_then(|m| m.get(claim::CATEGORY)) {
                Some(MetaValue::Str(s) | MetaValue::Account(s)) => s.as_str(),
                _ => p.account.as_str(),
            };
            if let Some(rest) = was.strip_prefix(root).and_then(|r| r.strip_prefix(':')) {
                last.insert(rest.split(':').next().unwrap_or(rest), was);
            }
        }
    }
    let mut all: Vec<(&str, Vec<&str>)> = Vec::new();
    for a in book.accounts.iter().filter(|a| open(book, a)) {
        let Some(rest) = a.strip_prefix(root).and_then(|r| r.strip_prefix(':')) else {
            continue;
        };
        let name = rest.split(':').next().unwrap_or(rest);
        match all.iter_mut().find(|(n, _)| *n == name) {
            Some((_, list)) => list.push(a),
            None => all.push((name, vec![a])),
        }
    }
    let n = |a: &str| used.get(a).copied().unwrap_or(0);
    for (_, list) in &mut all {
        list.sort_by_key(|a| (Reverse(n(a)), *a));
    }
    all.sort_by_key(|(name, list)| (Reverse(list.iter().map(|a| n(a)).sum::<usize>()), *name));
    // as they were put by hand, then the others
    let order = set.order(root);
    let id = |name: &str| format!("{root}:{name}");
    all.sort_by_key(|(name, _)| {
        order
            .iter()
            .position(|o| *o == id(name))
            .unwrap_or(usize::MAX)
    });
    let hidden = texts(set.style("hidden"));
    let row = |(name, list): (&str, Vec<&str>)| {
        let id = id(name);
        let last = last.get(name).filter(|a| list.contains(*a));
        let last = last.copied().unwrap_or(list[0]);
        let own = if list.len() == 1 { list[0] } else { &id };
        let (usual, given) = (names.group(own, name), set.style_of("titles", &id));
        let symbol = set.style_of("icons", &id);
        let plain = group_picture(&id, own, icon);
        json!({"id": id, "name": given.unwrap_or(&usual), "usual": usual, "title": given,
            "icon": symbol.and_then(of_symbol).unwrap_or(plain), "plain": plain, "symbol": symbol,
            "color": color(set, &id), "hidden": hidden.contains(&id.as_str()), "accounts": list, "last": last})
    };
    all.into_iter().map(row).collect()
}

/// What accounts are called: the `name:` they were opened with, else their last part, in Chinese when it is a common
/// word and the page is.
struct Names<'a> {
    given: HashMap<&'a str, &'a str>,
    chinese: bool,
}

impl<'a> Names<'a> {
    fn read(book: &'a Book, w: &Words) -> Self {
        let mut given = HashMap::new();
        for d in &book.ledger.directives {
            if let Kind::Open { account, .. } = &d.kind
                && let Some(MetaValue::Str(s)) = d.meta.get("name")
                && !s.trim().is_empty()
            {
                given.insert(account.as_str(), s.trim());
            }
        }
        Self {
            given,
            chinese: w.lang.starts_with("zh"),
        }
    }

    fn part(&self, part: &str) -> String {
        let chinese = chinese(part).filter(|_| self.chinese);
        chinese.unwrap_or(part).to_owned()
    }

    fn group(&self, account: &str, part: &str) -> String {
        let given = self.given.get(account);
        given.map_or_else(|| self.part(part), |s| (*s).to_owned())
    }

    fn category(&self, account: &str) -> String {
        self.group(account, leaf(account))
    }

    fn own(&self, account: &str) -> String {
        let (last, at) = (leaf(account), institution(account));
        // "Savings" says little without the bank
        if !self.given.contains_key(account) && chinese(last).is_some() && at != last {
            return format!("{at} {}", self.part(last));
        }
        self.group(account, short(account))
    }
}

/// The ledger's happenings (`custom "event" TAG TITLE UNTIL`): what is written while one lasts is marked with it.
fn events(directives: &[std::sync::Arc<Directive>]) -> Vec<Value> {
    let mut out: Vec<(&str, Value)> = Vec::new();
    for d in directives {
        let Kind::Custom {
            kind,
            values: Some(all),
        } = &d.kind
        else {
            continue;
        };
        let [(MetaValue::Str(tag), _), rest @ ..] = all.as_slice() else {
            continue;
        };
        if kind != "event" || tag.is_empty() {
            continue;
        }
        let (mut title, mut until) = (tag, None);
        for (v, _) in rest {
            match v {
                MetaValue::Str(s) => title = s,
                MetaValue::Date(d) => until = Some(d.to_string()),
                _ => {}
            }
        }
        out.retain(|(t, _)| t != tag);
        let from = d.date.to_string();
        out.push((
            tag,
            json!({"tag": tag, "title": title, "from": from, "until": until}),
        ));
    }
    out.into_iter().map(|(_, v)| v).collect()
}

fn color<'a>(set: &'a Settings, group: &str) -> Option<&'a str> {
    set.style_of("colors", group).filter(|c| COLORS.contains(c))
}

/// All the form offers.
pub fn offers(book: &Book, today: Date, w: &Words) -> Value {
    let [assets, liabilities, _, income, expenses] = book.ledger.options.root_names();
    let entries = &book.ledger.directives;
    let money = Money::read(book);
    let mut used: HashMap<&str, usize> = HashMap::new();
    for d in entries {
        if let Kind::Transaction { postings, .. } = &d.kind
            && today.ordinal() - d.date.ordinal() <= 365
        {
            for p in postings {
                *used.entry(&p.account).or_default() += 1;
            }
        }
    }
    let claims = book.claims();
    let who = book.owing();
    let owed: Vec<&str> = [&who.receivable, &who.loans, &who.employer]
        .into_iter()
        .flatten()
        .chain(&claims)
        .map(String::as_str)
        .collect();
    let mut own: Vec<&str> = (book.accounts.iter().map(String::as_str))
        .filter(|a| under(a, assets) || under(a, liabilities))
        .filter(|a| open(book, a))
        .collect();
    let currencies: HashMap<&str, &str> = own
        .iter()
        .filter_map(|a| Some((*a, money.of(a)?)))
        .collect();
    let names = Names::read(book, w);
    let set = book.shared();
    let times = |a: &str| used.get(a).copied().unwrap_or(0);
    let last = |a: &str| owed.iter().any(|o| under(a, o));
    own.sort_by_key(|a| (last(a), Reverse(times(a)), *a));
    // what is in each, before what is written now
    let mut held: HashMap<&str, BTreeMap<&str, Decimal>> = HashMap::new();
    let mut tags: Vec<&str> = Vec::new();
    for d in entries {
        let Kind::Transaction {
            postings, tags: t, ..
        } = &d.kind
        else {
            continue;
        };
        for t in t {
            tags.retain(|o| o != t);
            tags.push(t);
        }
        for p in postings {
            if let Some((n, c)) = p.units.as_ref().and_then(parts) {
                let had = held.entry(&p.account).or_default().entry(c);
                let had = had.or_insert(Decimal::new(false, 0, 0));
                *had = *had + n;
            }
        }
    }
    let ours = ["transfer", "fx", "reimbursed", "refund", "reimbursement"];
    tags.retain(|t| !ours.contains(t));
    let tags: Vec<&str> = tags.into_iter().rev().take(24).collect();
    // an account's look is that of its first two parts
    let group = |a: &str| a.splitn(3, ':').take(2).collect::<Vec<_>>().join(":");
    let icon = |a: &str| {
        let given = set.style_of("icons", &group(a)).and_then(of_symbol);
        // its kind, and not the last word of its name: `Assets:Bank:Wise:Personal` is at a bank
        given.unwrap_or(picture(
            &group(a),
            if under(a, liabilities) {
                "credit-card"
            } else {
                "landmark"
            },
        ))
    };
    let own: Vec<_> = (own.iter())
        .map(|a| {
            let left = held.get(a).into_iter().flatten();
            let left = left.map(|(c, n)| ((*c).to_owned(), crate::money::show(book, *n, c).into()));
            let left: serde_json::Map<String, Value> = left.collect();
            json!([a, names.own(a), {"icon": icon(a), "color": color(&set, &group(a)), "left": left, "owed": last(a), "debt": under(a, liabilities)}])
        })
        .collect();
    let leaves: HashMap<&str, String> = (book.accounts.iter().map(String::as_str))
        .filter(|a| (under(a, expenses) || under(a, income)) && open(book, a))
        .map(|a| {
            let given = set.style_of("titles", a);
            (a, given.map_or_else(|| names.category(a), str::to_owned))
        })
        .collect();
    let floats = (!claims.is_empty() && !veiled()).then(|| {
        let all = Claims::read(entries, &claims, today).batches;
        let left = all
            .iter()
            .filter(|b| b.float() && b.open().is_sign_negative());
        left.map(|b| {
            let left = crate::money::show(book, -b.open(), &b.currency);
            json!([b.link, format!("{} · {left} {}", b.first, b.currency)])
        })
        .collect::<Vec<_>>()
    });
    let known = who.receivable.is_some().then(|| {
        let mut all = people(entries, &who);
        all.retain(|p| !p.name.is_empty());
        all.sort_by_key(|p| p.settled());
        let mut seen = HashSet::new();
        let all = all.into_iter().map(|p| p.name);
        all.filter(|n| seen.insert(n.clone()))
            .take(12)
            .collect::<Vec<_>>()
    });
    let mut in_use: Vec<&str> = book
        .operating_currencies
        .iter()
        .map(String::as_str)
        .collect();
    let mut rest: Vec<&str> = currencies.values().copied().collect();
    rest.sort_unstable();
    for c in rest {
        if !in_use.contains(&c) {
            in_use.push(c);
        }
    }
    let rewards = format!("{income}:{REWARDS}");
    json!({
        "currencies": in_use,
        "in": currencies,
        "expense": groups(book, expenses, &used, &names, "layout-grid", &set),
        "income": groups(book, income, &used, &names, "banknote", &set),
        "names": leaves,
        "tags": tags,
        "subs": links(book),
        "personal": who.receivable,
        "claims": !claims.is_empty(),
        "ledger": book.ledger.files.first().map(|f| &*f.path),
        "own": own,
        "often": often(book, today, &set),
        "unseen": set.list("templates_hidden").len(),
        "sorted": {"expense": !set.order(expenses).is_empty(), "income": !set.order(income).is_empty()},
        "roots": {"expense": expenses, "income": income},
        "funding": set.text_of("default_funding").filter(|a| open(book, a)),
        "currency": set.text_of("default_currency"),
        "symbols": SYMBOLS,
        "colors": COLORS,
        "events": events(entries),
        "floats": floats,
        "people": known,
        "fees": fees(book).is_some(),
        "rewards": if open(book, &rewards) { rewards } else { String::new() },
    })
}

/// What went with a payee or a text the last time: the category and the account, and what was said of the payee before.
pub fn last(book: &Book, kind: &str, payee: &str, narration: &str) -> Value {
    let mut found = json!({});
    let mut said: Vec<&str> = Vec::new();
    for d in book.ledger.directives.iter().rev() {
        let Kind::Transaction {
            payee: p,
            narration: n,
            postings,
            ..
        } = &d.kind
        else {
            continue;
        };
        let with = !payee.is_empty() && p.as_deref() == Some(payee);
        if with && !n.is_empty() && said.len() < 8 && !said.contains(&n.as_str()) {
            said.push(n);
        }
        let fits = if narration.is_empty() {
            with
        } else {
            n == narration && (payee.is_empty() || with)
        };
        if !fits || found.get("of").is_some() {
            continue;
        }
        if let Some(p) = plain(book, postings).filter(|p| p.kind == kind)
            && open(book, p.of)
            && open(book, p.own)
        {
            found = json!({"of": p.of, "own": p.own});
        }
    }
    found["said"] = said.into();
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catch_all_subaccounts_keep_the_group_picture() {
        let group = "Expenses:Transport";
        assert_eq!(group_picture(group, "Expenses:Transport:Other", "x"), "bus");
        assert_eq!(group_picture(group, "Expenses:Transport:Fuel", "x"), "fuel");
        assert_eq!(
            group_picture("Expenses:Other", "Expenses:Other", "x"),
            "ellipsis"
        );
    }

    #[test]
    fn a_sum_is_worked_out_exactly() {
        let read = |s: &str| Sum::read(s).map(|(n, _)| round(n, 2).to_fixed());
        for (s, n) in [
            ("12.5", "12.50"),
            ("1,234+8×3", "1258.00"),
            ("10÷3", "3.33"),
            ("20/3", "6.67"),
            ("(30-5)/4", "6.25"),
            ("0.1+0.2", "0.30"),
            ("1.005", "1.01"),
            ("１２。５", "12.50"),
            (".5", "0.50"),
            ("5.", "5.00"),
            ("-3+5", "2.00"),
            ("1,234,567.5", "1234567.50"),
            ("1 234", "1234.00"),
        ] {
            assert_eq!(read(s).as_deref(), Some(n), "{s}");
        }
        for s in [
            "", "+", "1+", "1//2", "1/0", "abc", "1.2.3", "(1", "1)", "2 USD",
            // a comma or a space that doesn't group thousands isn't dropped
            "1,2", "12,3456", ",5", "1 2",
        ] {
            assert_eq!(read(s), None, "{s}");
        }
        assert_eq!(read(&"(".repeat(100_000)), None);
        assert_eq!(read(&"-".repeat(100_000)), None);
    }
}
