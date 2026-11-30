//! Booking: `beancount.parser.booking` and `booking_full`, with the
//! booking methods of `booking_method` and the tolerance inference and
//! interpolation of `beancount.core.interpolate`.
//!
//! Each transaction's postings are grouped by the currency they weigh in,
//! reductions are matched against the running inventories, and one missing
//! number per group is filled in. The details follow Python closely,
//! including the places where it relies on truthiness:
//! - an `Amount` is false when its number is zero, so `@ 0 USD` counts as
//!   no price in some checks;
//! - `x or ZERO` turns a zero of any scale into `0`;
//! - the builtins `min` and `max` keep the first argument on a tie, and so
//!   its exponent.
//!
//! Where Python would crash (a division by zero, an assertion), adzuki
//! carries on without panicking; those inputs are undefined.

use rustc_hash::FxHashMap as HashMap;

use adzuki_core::data::{
    Amount, Booking, Cost, CostSpec, Directive, Error, ErrorKind, Kind, Maybe, Meta, MetaValue,
    Posting, PostingCost, Tolerances,
};
use adzuki_core::inventory::Inventory;

use crate::held::{Cur, LotCost, Lots, hold};
use adzuki_core::Decimal;
use adzuki_syntax::options::{OptValue, Options};

/// How Python prints `MISSING` when it ends up as a dict key.
pub const MISSING_KEY: &str = "<class 'beancount.core.number.MISSING'>";
const AUTOMATIC_META: &str = "__automatic__";
const AUTOMATIC_TOLERANCES: &str = "__tolerances__";

fn d(n: i64) -> Decimal {
    Decimal::new(n < 0, n.unsigned_abs().into(), 0)
}

fn half() -> Decimal {
    Decimal::new(false, 5, -1)
}

/// Builtin `min(a, b)`: `a` unless `b` is smaller.
fn py_min(a: Decimal, b: Decimal) -> Decimal {
    if b < a { b } else { a }
}

/// Builtin `max(a, b)`: `a` unless `b` is larger.
fn py_max(a: Decimal, b: Decimal) -> Decimal {
    if b > a { b } else { a }
}

/// `x or ZERO`.
fn or_zero(x: Option<&Maybe<Decimal>>) -> Option<Decimal> {
    match x {
        None => Some(Decimal::ZERO),
        Some(Maybe::Some(n)) if *n == Decimal::ZERO => Some(Decimal::ZERO),
        Some(Maybe::Some(n)) => Some(*n),
        // `MISSING` is truthy and stays; arithmetic on it would raise.
        Some(Maybe::Missing) => None,
    }
}

/// `bool(amount)`: false when the number is zero.
fn truthy(a: &Amount) -> bool {
    !matches!(a.number, Maybe::Some(n) if n == Decimal::ZERO)
}

fn div(a: Decimal, b: Decimal) -> Option<Decimal> {
    a.checked_div(b).ok()
}

#[derive(Clone, Debug)]
struct Refer {
    index: usize,
    units: Cur,
    cost: Cur,
    price: Cur,
}

fn bucket(r: &Refer) -> Option<String> {
    if let Cur::Is(c) = &r.cost {
        return Some(c.clone());
    }
    if let Cur::Is(c) = &r.price {
        return Some(c.clone());
    }
    if r.cost == Cur::No && r.price == Cur::No {
        return r.units.as_str().map(str::to_owned);
    }
    None
}

/// The running inventory of every account.
type Balances = HashMap<String, Lots>;

/// `booking.book`: book every transaction, then report postings that are
/// still incomplete.
pub fn book(entries: Vec<Directive>, options: &Options) -> (Vec<Directive>, Vec<Error>) {
    let mut b = Booker::new(options, methods(&entries), BookState::default(), Vec::new());
    let mut out = Vec::with_capacity(entries.len());
    for entry in entries {
        if let Some(e) = b.book_entry(entry) {
            out.push(e);
        }
    }
    let mut errors = b.errors;
    errors.extend(incomplete(&out));
    (out, errors)
}

/// Each account's booking method, from its `open`.
pub(crate) fn methods<D: std::borrow::Borrow<Directive>>(
    entries: &[D],
) -> HashMap<String, Booking> {
    let mut methods = HashMap::default();
    for e in entries.iter().map(std::borrow::Borrow::borrow) {
        if let Kind::Open {
            account,
            booking: Some(b),
            ..
        } = &e.kind
        {
            methods.insert(account.clone(), *b);
        }
    }
    methods
}

/// "Transaction has incomplete elements", for each booked entry that has some (reported after booking's errors).
pub(crate) fn incomplete<D: std::borrow::Borrow<Directive>>(out: &[D]) -> Vec<Error> {
    let mut errors = Vec::new();
    for e in out.iter().map(std::borrow::Borrow::borrow) {
        if let Kind::Transaction { postings, .. } = &e.kind {
            let incomplete = postings.iter().any(|p| {
                let units_missing = p.units.as_ref().is_none_or(|u| {
                    matches!(u.number, Maybe::Missing) || matches!(u.currency, Maybe::Missing)
                });
                let cost_missing = match &p.cost {
                    None | Some(PostingCost::Cost(_)) => false,
                    // Python reads `cost.number` here and would crash on a CostSpec.
                    Some(PostingCost::Spec(_)) => true,
                };
                units_missing || cost_missing
            });
            if incomplete {
                errors.push(error_at(
                    ErrorKind::BookingError,
                    &e.meta,
                    "Transaction has incomplete elements".into(),
                ));
            }
        }
    }
    errors
}

/// What booking carries from one entry to the next: where to resume it from.
#[derive(Clone, Default)]
pub(crate) struct BookState {
    balances: Balances,
    unheld: HashMap<String, Vec<(Cur, Cur)>>,
}

fn error_at(kind: ErrorKind, meta: &Meta, message: String) -> Error {
    Error {
        kind,
        file: meta.file.to_string(),
        line: meta.line,
        message,
    }
}

pub(crate) struct Booker<'o> {
    methods: HashMap<String, Booking>,
    default: Booking,
    balances: Balances,
    /// Per account, the (units, cost) currencies of booked postings with no
    /// number or no currency, which an inventory cannot hold. Python holds
    /// them; they only show in `currencies()` and `cost_currencies()`, since
    /// any other use of them crashes.
    unheld: HashMap<String, Vec<(Cur, Cur)>>,
    pub(crate) errors: Vec<Error>,
    tol: TolOptions<'o>,
    precise: bool,
}

impl<'o> Booker<'o> {
    pub(crate) fn new(
        options: &'o Options,
        methods: HashMap<String, Booking>,
        state: BookState,
        errors: Vec<Error>,
    ) -> Self {
        Self {
            methods,
            default: options.booking_method(),
            balances: state.balances,
            unheld: state.unheld,
            errors,
            tol: TolOptions::of(options),
            precise: options.truthy("use_precise_interpolation"),
        }
    }

    pub(crate) fn state(&self) -> BookState {
        BookState {
            balances: self.balances.clone(),
            unheld: self.unheld.clone(),
        }
    }

    fn method(&self, account: &str) -> Booking {
        self.methods.get(account).copied().unwrap_or(self.default)
    }

    pub(crate) fn book_entry(&mut self, mut entry: Directive) -> Option<Directive> {
        let Kind::Transaction { postings, .. } = &mut entry.kind else {
            return Some(entry);
        };
        // Booked postings replace these; the entry is dropped on an error.
        let postings = std::mem::take(postings);
        let (groups, cat_errors) = self.categorize(&postings);
        if !cat_errors.is_empty() {
            self.errors.extend(cat_errors);
            return None;
        }
        let groups = replace_currencies(&postings, groups);
        let tolerances_max = infer_with(&postings, &self.tol, true);
        let tolerances_interp = if self.precise {
            infer_with(&postings, &self.tol, false)
        } else {
            tolerances_max.clone()
        };

        let mut booked_all = Vec::new();
        for (currency, group) in groups {
            let booked = match self.book_reductions(&entry, group) {
                Ok(b) => b,
                Err(errors) => {
                    self.errors.extend(errors);
                    continue;
                }
            };
            let (postings, errors) = interpolate_group(booked, &currency, &tolerances_interp);
            self.errors.extend(errors);
            booked_all.extend(postings);
        }
        entry.meta.insert(
            AUTOMATIC_TOLERANCES.into(),
            MetaValue::Tolerances(tolerances_max),
        );
        for p in &booked_all {
            if !hold(self.balances.entry(p.account.clone()).or_default(), p) {
                let units = p
                    .units
                    .as_ref()
                    .map_or(Cur::Missing, |u| Cur::of(&u.currency));
                let cost = p
                    .cost
                    .as_ref()
                    .map_or(Cur::No, |c| LotCost::of(c).currency());
                self.unheld
                    .entry(p.account.clone())
                    .or_default()
                    .push((units, cost));
            }
        }
        if let Kind::Transaction { postings, .. } = &mut entry.kind {
            *postings = booked_all;
        }
        Some(entry)
    }

    /// The one currency of `inventory.currencies()` (or `cost_currencies()`),
    /// if there is exactly one.
    fn single_currency(&self, account: &str, of_cost: bool) -> Option<Cur> {
        let mut set: Vec<Cur> = Vec::new();
        let mut put = |c: Cur| {
            if c != Cur::No && !set.contains(&c) {
                set.push(c);
            }
        };
        for p in self
            .balances
            .get(account)
            .into_iter()
            .flat_map(Inventory::iter)
        {
            match (&p.cost, of_cost) {
                (_, false) => put(Cur::Is(p.currency.clone())),
                (Some(c), true) => put(c.currency()),
                (None, true) => {}
            }
        }
        for (units, cost) in self.unheld.get(account).into_iter().flatten() {
            put(if of_cost { cost.clone() } else { units.clone() });
        }
        if set.len() == 1 { set.pop() } else { None }
    }

    /// `categorize_by_currency`.
    fn categorize(&self, postings: &[Posting]) -> (Vec<(String, Vec<Refer>)>, Vec<Error>) {
        let mut errors = Vec::new();
        let mut groups: Vec<(String, Vec<Refer>)> = Vec::new();
        let mut first_index: HashMap<String, usize> = HashMap::default();
        let mut auto = Vec::new();
        let mut unknown = Vec::new();
        let add = |groups: &mut Vec<(String, Vec<Refer>)>,
                   first: &mut HashMap<String, usize>,
                   c: String,
                   r: Refer| {
            first.entry(c.clone()).or_insert(r.index);
            match groups.iter_mut().find(|(k, _)| *k == c) {
                Some((_, v)) => v.push(r),
                None => groups.push((c, vec![r])),
            }
        };

        for (index, p) in postings.iter().enumerate() {
            let units = p.units.as_ref().map_or(Cur::No, |u| Cur::of(&u.currency));
            let mut cost = match &p.cost {
                Some(PostingCost::Spec(c)) => Cur::of(&c.currency),
                Some(PostingCost::Cost(c)) => Cur::Is(c.currency.clone()),
                None => Cur::No,
            };
            let mut price = p.price.as_ref().map_or(Cur::No, |a| Cur::of(&a.currency));
            if cost == Cur::Missing && matches!(price, Cur::Is(_)) {
                cost = price.clone();
            }
            if price == Cur::Missing && matches!(cost, Cur::Is(_)) {
                price = cost.clone();
            }
            let r = Refer {
                index,
                units,
                cost,
                price,
            };
            if p.units.is_none() && r.price == Cur::No {
                auto.push(r);
            } else if let Some(c) = bucket(&r) {
                add(&mut groups, &mut first_index, c, r);
            } else {
                unknown.push(r);
            }
        }

        if unknown.len() == 1 && groups.len() == 1 {
            let mut r = unknown.pop().expect("one");
            let other = groups[0].0.clone();
            if r.price == Cur::No && r.cost == Cur::No {
                r.units = Cur::Is(other);
            } else {
                if r.price == Cur::Missing {
                    r.price = Cur::Is(other.clone());
                }
                if r.cost == Cur::Missing {
                    r.cost = Cur::Is(other);
                }
            }
            if let Some(c) = bucket(&r) {
                add(&mut groups, &mut first_index, c, r);
            }
        }

        for mut r in unknown {
            let p = &postings[r.index];
            if r.units == Cur::Missing
                && let Some(c) = self.single_currency(&p.account, false)
            {
                r.units = c;
            }
            if (r.cost == Cur::Missing || r.price == Cur::Missing)
                && let Some(c) = self.single_currency(&p.account, true)
            {
                if r.price == Cur::Missing {
                    r.price = c.clone();
                }
                if r.cost == Cur::Missing {
                    r.cost = c;
                }
            }
            match bucket(&r) {
                Some(c) => add(&mut groups, &mut first_index, c, r),
                None => errors.push(error_at(
                    ErrorKind::CategorizationError,
                    p.source(),
                    format!("Failed to categorize posting {}", r.index + 1),
                )),
            }
        }

        for (_, refers) in &mut groups {
            for r in refers.iter_mut() {
                if r.units == Cur::Missing
                    && let Some(c) = self.single_currency(&postings[r.index].account, false)
                {
                    r.units = c;
                }
            }
        }

        if auto.len() > 1 {
            let last = auto.last().expect("several");
            errors.push(error_at(
                ErrorKind::CategorizationError,
                postings[last.index].source(),
                "You may not have more than one auto-posting per currency".into(),
            ));
            auto.truncate(1);
        }
        for a in &auto {
            for (c, refers) in &mut groups {
                first_index.entry(c.clone()).or_insert(a.index);
                refers.push(Refer {
                    index: a.index,
                    units: Cur::Is(c.clone()),
                    cost: Cur::No,
                    price: Cur::No,
                });
            }
        }

        for (_, refers) in &groups {
            for r in refers {
                let meta = postings[r.index].source();
                for (cur, name) in [(&r.units, "units"), (&r.cost, "cost"), (&r.price, "price")] {
                    if *cur == Cur::Missing {
                        errors.push(error_at(
                            ErrorKind::CategorizationError,
                            meta,
                            format!("Could not resolve {name} currency"),
                        ));
                    }
                }
            }
        }
        groups.sort_by_key(|(c, _)| first_index[c]);
        (groups, errors)
    }

    /// `book_reductions`: match reducing postings against the inventory as it
    /// was before this transaction (plus this group's own reductions).
    fn book_reductions(
        &self,
        entry: &Directive,
        group: Vec<Posting>,
    ) -> Result<Vec<Posting>, Vec<Error>> {
        let mut local: HashMap<String, Lots> = HashMap::default();
        let mut booked = Vec::new();
        for posting in group {
            let units = posting
                .units
                .clone()
                .expect("units are set by replace_currencies");
            let spec = match (&posting.cost, &units.number) {
                (Some(PostingCost::Spec(s)), Maybe::Some(_)) => s.clone(),
                _ => {
                    booked.push(posting);
                    continue;
                }
            };
            let Maybe::Some(number) = units.number else {
                unreachable!()
            };
            let currency = match &units.currency {
                Maybe::Some(c) => c.clone(),
                Maybe::Missing => String::new(),
            };
            let method = self.method(&posting.account);
            // The transaction's own view of the account: the shared balance
            // until a reduction here changes it, then a copy (Python copies
            // every account up front; only a reduction can tell the difference).
            let empty = Lots::default();
            let balance = local
                .get(&posting.account)
                .or_else(|| self.balances.get(&posting.account))
                .unwrap_or(&empty);
            if method != Booking::None && balance.is_reduced_by(number, &currency) {
                let cost_number = compute_cost_number(&spec, number);
                let matches: Vec<Lot> = balance
                    .iter()
                    .filter(|p| currency.is_empty() || p.currency == currency)
                    .filter_map(|p| {
                        p.cost.as_ref().map(|c| Lot {
                            number: p.number,
                            currency: p.currency.clone(),
                            cost: c.clone(),
                        })
                    })
                    // A lot still at a spec has no number to compare: Python
                    // raises `AttributeError` there (deviation 8).
                    .filter(|l| cost_number.is_none_or(|n| l.cost.number() == Some(n)))
                    .filter(|l| match &spec.currency {
                        Maybe::Some(c) => l.cost.currency() == Cur::Is(c.clone()),
                        Maybe::Missing => true,
                    })
                    .filter(|l| spec.date.is_none_or(|dt| l.cost.date() == Some(dt)))
                    .filter(|l| {
                        spec.label
                            .as_deref()
                            .is_none_or(|lb| lb.is_empty() || l.cost.label() == Some(lb))
                    })
                    .collect();
                if matches.is_empty() {
                    return Err(vec![error_at(
                        ErrorKind::ReductionError,
                        &entry.meta,
                        format!(
                            "No position matches \"{}\" against balance",
                            posting.account
                        ),
                    )]);
                }
                let reductions = match_lots(entry, &posting, number, &matches, method)?;
                let balance = local.entry(posting.account.clone()).or_insert_with(|| {
                    self.balances
                        .get(&posting.account)
                        .cloned()
                        .unwrap_or_default()
                });
                for r in &reductions {
                    hold(balance, r);
                }
                booked.extend(reductions);
            } else {
                let mut posting = posting;
                if spec.date.is_none()
                    && let Some(PostingCost::Spec(s)) = &mut posting.cost
                {
                    s.date = Some(entry.date);
                }
                booked.push(posting);
            }
        }
        Ok(booked)
    }
}

/// A lot held at cost, as booking matches it.
#[derive(Clone, Debug)]
struct Lot {
    number: Decimal,
    currency: String,
    cost: LotCost,
}

fn reduce_with(posting: &Posting, number: Decimal, lot: &Lot) -> Posting {
    let mut p = posting.clone();
    p.units = Some(Amount::new(number, lot.currency.clone()));
    p.cost = Some(lot.cost.posting_cost());
    p
}

/// `handle_ambiguous_matches` and the booking methods.
fn match_lots(
    entry: &Directive,
    posting: &Posting,
    number: Decimal,
    matches: &[Lot],
    method: Booking,
) -> Result<Vec<Posting>, Vec<Error>> {
    let ambiguous = |msg: &str| {
        vec![error_at(
            ErrorKind::AmbiguousMatchError,
            &entry.meta,
            msg.to_owned(),
        )]
    };
    let sign = if number < Decimal::ZERO { d(-1) } else { d(1) };
    let strict = || -> (Vec<Posting>, bool, bool) {
        // (reductions, error, insufficient)
        if matches.len() > 1 {
            let sum = matches.iter().fold(Decimal::ZERO, |s, m| s + m.number);
            if sum == -number {
                (
                    matches
                        .iter()
                        .map(|m| reduce_with(posting, -m.number, m))
                        .collect(),
                    false,
                    false,
                )
            } else {
                (Vec::new(), true, false)
            }
        } else {
            let m = &matches[0];
            let size = py_min(m.number.abs(), number.abs());
            let n = size * sign;
            (vec![reduce_with(posting, n, m)], false, n != number)
        }
    };
    let (reductions, error, insufficient) = match method {
        Booking::Strict => strict(),
        Booking::StrictWithSize => {
            let (r, error, insufficient) = strict();
            if error && matches.len() > 1 {
                let wanted = -number;
                let mut exact: Vec<&Lot> = matches.iter().filter(|m| wanted == m.number).collect();
                if exact.is_empty() {
                    (r, error, insufficient)
                } else {
                    exact.sort_by_key(|m| m.cost.date());
                    (
                        vec![reduce_with(posting, -exact[0].number, exact[0])],
                        false,
                        false,
                    )
                }
            } else {
                (r, error, insufficient)
            }
        }
        Booking::Fifo | Booking::Lifo | Booking::Hifo => {
            let mut order: Vec<&Lot> = matches.iter().collect();
            match method {
                Booking::Fifo => order.sort_by_key(|a| a.cost.date()),
                // sorted(reverse=True) is stable: ties keep their order.
                Booking::Lifo => order.sort_by_key(|a| std::cmp::Reverse(a.cost.date())),
                // A spec has no number; Python raises there (deviation 8).
                _ => order.sort_by_key(|a| std::cmp::Reverse(a.cost.number())),
            }
            let mut remaining = number.abs();
            let mut out = Vec::new();
            for m in order {
                if remaining <= Decimal::ZERO {
                    break;
                }
                if m.number * sign > Decimal::ZERO {
                    continue;
                }
                let size = py_min(m.number.abs(), remaining);
                out.push(reduce_with(posting, size * sign, m));
                remaining = remaining - size;
            }
            (out, false, remaining > Decimal::ZERO)
        }
        Booking::Average => return Err(ambiguous("AVERAGE method is not supported")),
        Booking::None => (vec![posting.clone()], false, false),
    };
    if error {
        return Err(ambiguous(&format!(
            "Ambiguous matches for \"{}\"",
            posting.account
        )));
    }
    if insufficient {
        return Err(ambiguous(&format!(
            "Not enough lots to reduce \"{}\"",
            posting.account
        )));
    }
    Ok(reductions)
}

/// `compute_cost_number`: the per-unit cost a reduction asks for, if any.
fn compute_cost_number(spec: &CostSpec, units: Decimal) -> Option<Decimal> {
    let Maybe::Some(per) = spec.number_per else {
        return None;
    };
    match &spec.number_total {
        Some(Maybe::Missing) => None,
        Some(Maybe::Some(total)) => {
            let n = units.abs();
            div(*total + per * n, n)
        }
        None => Some(per),
    }
}

/// `replace_currencies`: give each posting of a group its resolved currencies.
fn replace_currencies(
    postings: &[Posting],
    groups: Vec<(String, Vec<Refer>)>,
) -> Vec<(String, Vec<Posting>)> {
    groups
        .into_iter()
        .map(|(currency, mut refers)| {
            refers.sort_by_key(|r| r.index);
            let out = refers
                .into_iter()
                .map(|r| {
                    let mut p = postings[r.index].clone();
                    let resolved = |c: &Cur| match c {
                        Cur::Is(s) => Maybe::Some(s.clone()),
                        _ => Maybe::Missing,
                    };
                    match &mut p.units {
                        None => {
                            p.units = Some(Amount {
                                number: Maybe::Missing,
                                currency: resolved(&r.units),
                            })
                        }
                        Some(units) => {
                            if matches!(units.currency, Maybe::Missing) {
                                units.currency = resolved(&r.units);
                            }
                            if let Some(PostingCost::Spec(c)) = &mut p.cost
                                && matches!(c.currency, Maybe::Missing)
                            {
                                c.currency = resolved(&r.cost);
                            }
                            if let Some(price) = &mut p.price
                                && truthy(price)
                                && matches!(price.currency, Maybe::Missing)
                            {
                                price.currency = resolved(&r.price);
                            }
                        }
                    }
                    p
                })
                .collect();
            (currency, out)
        })
        .collect()
}

fn key(m: &Maybe<String>) -> &str {
    match m {
        Maybe::Some(s) => s,
        Maybe::Missing => MISSING_KEY,
    }
}

fn upsert(
    map: &mut Vec<(String, Decimal)>,
    k: &str,
    v: Decimal,
    agg: impl Fn(Decimal, Decimal) -> Decimal,
) {
    match map.iter_mut().find(|(c, _)| c == k) {
        Some(slot) => slot.1 = agg(v, slot.1),
        None => map.push((k.to_owned(), v)),
    }
}

/// `defaultdict(D)[k] += v`: a new total starts at `Decimal(0)`, and `0 + v`
/// can change `v`'s exponent.
fn accumulate(map: &mut Vec<(String, Decimal)>, k: &str, v: Decimal) {
    match map.iter_mut().find(|(c, _)| c == k) {
        Some(slot) => slot.1 = slot.1 + v,
        None => map.push((k.to_owned(), Decimal::ZERO + v)),
    }
}

/// `interpolate.infer_tolerances`, with `mode="max"` or `"min"`.
pub fn infer_tolerances(postings: &[Posting], options: &Options, max: bool) -> Tolerances {
    infer_with(postings, &TolOptions::of(options), max)
}

/// The options tolerances are inferred with, looked up once for many transactions.
pub(crate) struct TolOptions<'o> {
    use_cost: bool,
    multiplier: Decimal,
    defaults: &'o [(String, Decimal)],
}

impl<'o> TolOptions<'o> {
    pub(crate) fn of(options: &'o Options) -> Self {
        Self {
            use_cost: options.truthy("infer_tolerance_from_cost"),
            multiplier: match options.get("tolerance_multiplier") {
                Some(OptValue::Decimal(m)) => *m,
                _ => half(),
            },
            defaults: match options.get("inferred_tolerance_default") {
                Some(OptValue::Dict(m)) => m.as_slice(),
                _ => &[],
            },
        }
    }
}

/// [`infer_tolerances`] with the options looked up.
pub(crate) fn infer_with(postings: &[Posting], o: &TolOptions<'_>, max: bool) -> Tolerances {
    let agg = |a: Decimal, b: Decimal| if max { py_max(a, b) } else { py_min(a, b) };
    let (use_cost, multiplier, defaults) = (o.use_cost, o.multiplier, o.defaults);
    let mut seen: Vec<&str> = Vec::new();
    for p in postings.iter().filter(|_| !defaults.is_empty()) {
        if let Some(u) = &p.units {
            seen.push(key(&u.currency));
        }
        match &p.cost {
            Some(PostingCost::Spec(c)) => seen.push(key(&c.currency)),
            Some(PostingCost::Cost(c)) => seen.push(&c.currency),
            None => {}
        }
        if let Some(pr) = &p.price
            && truthy(pr)
        {
            seen.push(key(&pr.currency));
        }
    }
    let mut tolerances: Vec<(String, Decimal)> = defaults
        .iter()
        .filter(|(c, _)| c == "*" || seen.contains(&c.as_str()))
        .cloned()
        .collect();
    let mut cost_tolerances: Vec<(String, Decimal)> = Vec::new();
    for p in postings {
        if p.meta_get(AUTOMATIC_META).is_some() {
            continue;
        }
        let Some(Amount {
            number: Maybe::Some(n),
            currency,
        }) = &p.units
        else {
            continue;
        };
        let expo = n.exponent();
        if expo >= 0 {
            continue;
        }
        let tolerance = d(1).scaleb(expo) * multiplier;
        upsert(&mut tolerances, key(currency), tolerance, agg);
        if !use_cost {
            continue;
        }
        if let Some(cost) = &p.cost {
            let (ccur, t) = match cost {
                PostingCost::Cost(c) => (c.currency.as_str(), py_min(tolerance * c.number, half())),
                PostingCost::Spec(c) => {
                    let mut t = half();
                    for n in [
                        c.number_total.as_ref().and_then(|m| m.as_option()),
                        c.number_per.as_option(),
                    ]
                    .into_iter()
                    .flatten()
                    {
                        t = py_min(tolerance * *n, t);
                    }
                    (key(&c.currency), t)
                }
            };
            accumulate(&mut cost_tolerances, ccur, t);
        }
        if let Some(Amount {
            number: Maybe::Some(pn),
            currency: pc,
        }) = &p.price
        {
            let t = py_min(tolerance * *pn, half());
            accumulate(&mut cost_tolerances, key(pc), t);
        }
    }
    for (c, t) in cost_tolerances {
        upsert(&mut tolerances, &c, t, agg);
    }
    let default = match tolerances.iter().position(|(c, _)| c == "*") {
        Some(i) => tolerances.remove(i).1,
        None => Decimal::ZERO,
    };
    Tolerances {
        per_currency: tolerances,
        default,
    }
}

/// `quantize_with_tolerance`.
fn quantize_with_tolerance(tolerances: &Tolerances, currency: &str, number: Decimal) -> Decimal {
    let tolerance = tolerances.get(currency);
    if tolerance != Decimal::ZERO {
        let quantum = (tolerance * d(2)).normalize();
        if quantum.digit_count() < 5 {
            // Python raises here when the result would need over 28 digits.
            return number.quantize(quantum).unwrap_or(number);
        }
    }
    number
}

/// `convert.get_weight` of a posting, as (number, currency); `None` when
/// a number is still missing.
pub(crate) fn weight(p: &Posting) -> Option<(Maybe<Decimal>, Maybe<String>)> {
    let units = p.units.as_ref()?;
    if let Some(PostingCost::Cost(c)) = &p.cost {
        let Maybe::Some(n) = units.number else {
            return Some((Maybe::Missing, Maybe::Some(c.currency.clone())));
        };
        return Some((Maybe::Some(c.number * n), Maybe::Some(c.currency.clone())));
    }
    match &p.price {
        Some(price) => {
            let n = match (&price.number, &units.number) {
                (Maybe::Some(a), Maybe::Some(b)) => Maybe::Some(*a * *b),
                _ => Maybe::Missing,
            };
            Some((n, price.currency.clone()))
        }
        None => Some((units.number.clone(), units.currency.clone())),
    }
}

/// `convert_costspec_to_cost`.
fn spec_to_cost(mut p: Posting) -> Posting {
    if let Some(PostingCost::Spec(spec)) = &p.cost {
        let units = p.units.as_ref().and_then(|u| u.number.as_option().copied());
        let number = match (&spec.number_total, units) {
            (Some(Maybe::Some(total)), Some(u)) => {
                let n = u.abs();
                let mut t = *total;
                if let Maybe::Some(per) = spec.number_per {
                    t = t + per * n;
                }
                div(t, n)
            }
            (Some(_), _) => None,
            (None, _) => spec.number_per.as_option().copied(),
        };
        let (Some(number), Maybe::Some(currency)) = (number, &spec.currency) else {
            return p;
        };
        let cost = Cost {
            number,
            currency: currency.clone(),
            date: spec.date,
            label: spec.label.clone(),
        };
        p.cost = Some(PostingCost::Cost(cost));
    }
    p
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Missing {
    Units,
    CostPer,
    CostTotal,
    Price,
}

/// `interpolate_group`.
fn interpolate_group(
    postings: Vec<Posting>,
    currency: &str,
    tolerances: &Tolerances,
) -> (Vec<Posting>, Vec<Error>) {
    let mut errors = Vec::new();
    let mut incomplete = Vec::new();
    for (i, p) in postings.iter().enumerate() {
        if p.units
            .as_ref()
            .is_none_or(|u| matches!(u.number, Maybe::Missing))
        {
            incomplete.push((Missing::Units, i));
        }
        if let Some(PostingCost::Spec(c)) = &p.cost {
            if matches!(c.number_per, Maybe::Missing) {
                incomplete.push((Missing::CostPer, i));
            }
            if matches!(c.number_total, Some(Maybe::Missing)) {
                incomplete.push((Missing::CostTotal, i));
            }
        }
        if let Some(pr) = &p.price
            && matches!(pr.number, Maybe::Missing)
        {
            incomplete.push((Missing::Price, i));
        }
    }

    let out: Vec<Posting> = match incomplete.len() {
        0 => postings.into_iter().map(spec_to_cost).collect(),
        1 => {
            let (missing, index) = incomplete[0];
            let others: Vec<Posting> = postings
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    if i == index {
                        p.clone()
                    } else {
                        spec_to_cost(p.clone())
                    }
                })
                .collect();
            let mut residual = Inventory::new();
            for (i, p) in others.iter().enumerate() {
                if i == index {
                    continue;
                }
                if let Some((Maybe::Some(n), Maybe::Some(c))) = weight(p) {
                    residual.add(n, &c, None);
                }
            }
            let (w, _wcur) = match residual.iter().next() {
                Some(r) => (-r.number, r.currency.clone()),
                None => (Decimal::ZERO, currency.to_owned()),
            };
            let inc = &postings[index];
            let units = inc.units.clone().expect("set by replace_currencies");
            let spec = match &inc.cost {
                Some(PostingCost::Spec(s)) => Some(s.clone()),
                _ => None,
            };
            let mut new_posting: Option<Posting> = None;
            match missing {
                Missing::Units => {
                    let number = if let Some(spec) = &spec {
                        if matches!(spec.number_per, Maybe::Some(n) if n == Decimal::ZERO) {
                            errors.push(error_at(
                                ErrorKind::InterpolationError,
                                inc.source(),
                                "Cannot infer per-unit cost only from total".into(),
                            ));
                            return (postings, errors);
                        }
                        match (
                            or_zero(spec.number_total.as_ref()),
                            spec.number_per.as_option(),
                        ) {
                            (Some(total), Some(per)) => div(w - total, *per),
                            _ => None,
                        }
                    } else if let Some(price) = inc.price.as_ref().filter(|p| truthy(p)) {
                        price.number.as_option().and_then(|pn| div(w, *pn))
                    } else {
                        Some(w)
                    };
                    if let Some(number) = number {
                        let cur = units
                            .currency
                            .as_option()
                            .map_or(MISSING_KEY, String::as_str);
                        let number = quantize_with_tolerance(tolerances, cur, number);
                        if w != Decimal::ZERO {
                            let mut p = inc.clone();
                            p.units = Some(Amount {
                                number: Maybe::Some(number),
                                currency: units.currency.clone(),
                            });
                            new_posting = Some(p);
                        }
                    }
                }
                Missing::CostPer => {
                    if let (Some(spec), Maybe::Some(u)) = (&spec, &units.number)
                        && *u != Decimal::ZERO
                        && let Some(total) = or_zero(spec.number_total.as_ref())
                        && let Some(per) = div(w - total, *u)
                    {
                        let mut p = inc.clone();
                        let mut s = spec.clone();
                        s.number_per = Maybe::Some(per);
                        p.cost = Some(PostingCost::Spec(s));
                        new_posting = Some(p);
                    }
                }
                Missing::CostTotal => {
                    if let (Some(spec), Maybe::Some(u), Maybe::Some(per)) = (
                        &spec,
                        &units.number,
                        &spec
                            .as_ref()
                            .map_or(Maybe::Missing, |s| s.number_per.clone()),
                    ) {
                        let mut p = inc.clone();
                        let mut s = spec.clone();
                        s.number_total = Some(Maybe::Some(w - *per * *u));
                        p.cost = Some(PostingCost::Spec(s));
                        new_posting = Some(p);
                    }
                }
                Missing::Price => {
                    if inc.cost.is_some() {
                        errors.push(error_at(
                            ErrorKind::InterpolationError,
                            inc.source(),
                            "Cannot infer price for postings with units held at cost".into(),
                        ));
                        return (postings, errors);
                    }
                    if let (Maybe::Some(u), Some(price)) = (&units.number, &inc.price)
                        && let Some(n) = div(w, *u)
                    {
                        let mut p = inc.clone();
                        p.price = Some(Amount {
                            number: Maybe::Some(n.abs()),
                            currency: price.currency.clone(),
                        });
                        new_posting = Some(p);
                    }
                }
            }
            let mut out = others;
            match new_posting {
                Some(mut p) => {
                    if let Some(m) = &mut p.meta {
                        m.insert(AUTOMATIC_META.into(), MetaValue::Bool(true));
                    }
                    out[index] = spec_to_cost(p);
                }
                None => {
                    out.remove(index);
                }
            }
            out
        }
        _ => {
            let (_, i) = incomplete[0];
            errors.push(error_at(
                ErrorKind::InterpolationError,
                postings[i].source(),
                format!("Too many missing numbers for currency group '{currency}'"),
            ));
            Vec::new()
        }
    };

    for p in &out {
        let Some(PostingCost::Cost(c)) = &p.cost else {
            continue;
        };
        if p.units
            .as_ref()
            .is_some_and(|u| matches!(u.number, Maybe::Some(n) if n == Decimal::ZERO))
        {
            errors.push(error_at(
                ErrorKind::InterpolationError,
                p.source(),
                "Amount is zero".into(),
            ));
        }
        if c.number < Decimal::ZERO {
            errors.push(error_at(
                ErrorKind::InterpolationError,
                p.source(),
                "Cost is negative".into(),
            ));
        }
    }
    (out, errors)
}

#[cfg(test)]
mod tests {
    //! Expectations come from Python Beancount 3.2.3 on the same input.

    use super::*;
    use adzuki_core::FileId;

    /// Per transaction: tolerances, then (account leaf, units, cost, label, price).
    type Txn = (Vec<(String, String)>, Vec<Row>);
    type Row = (
        String,
        String,
        Option<String>,
        Option<String>,
        Option<String>,
    );

    fn run(src: &str) -> (Vec<Txn>, Vec<(&'static str, u32)>) {
        let p = adzuki_syntax::parse(FileId(0), "/l/main.bean", src);
        let (entries, errors) = book(p.directives, &p.options);
        let txns = entries
            .iter()
            .filter_map(|e| {
                let Kind::Transaction { postings, .. } = &e.kind else {
                    return None;
                };
                let tol = match e.meta.get(AUTOMATIC_TOLERANCES) {
                    Some(MetaValue::Tolerances(t)) => t
                        .per_currency
                        .iter()
                        .map(|(c, d)| (c.clone(), d.to_string()))
                        .collect(),
                    _ => Vec::new(),
                };
                let rows = postings
                    .iter()
                    .map(|p| {
                        let u = p.units.as_ref().expect("booked");
                        let cost = match &p.cost {
                            Some(PostingCost::Cost(c)) => Some(c),
                            _ => None,
                        };
                        (
                            p.account.rsplit(':').next().unwrap_or_default().to_owned(),
                            format!(
                                "{} {}",
                                u.number
                                    .as_option()
                                    .map_or("MISSING".into(), |n| n.to_string()),
                                u.currency.as_option().map_or("MISSING", String::as_str)
                            ),
                            cost.map(|c| c.number.to_string()),
                            cost.and_then(|c| c.label.clone()),
                            p.price
                                .as_ref()
                                .and_then(|a| a.number.as_option().map(|n| n.to_string())),
                        )
                    })
                    .collect();
                Some((tol, rows))
            })
            .collect();
        (
            txns,
            errors.iter().map(|e| (e.kind.name(), e.line)).collect(),
        )
    }

    fn row(a: &str, u: &str, cost: Option<&str>, label: Option<&str>, price: Option<&str>) -> Row {
        (
            a.into(),
            u.into(),
            cost.map(Into::into),
            label.map(Into::into),
            price.map(Into::into),
        )
    }

    #[test]
    fn fifo_takes_lots_oldest_first() {
        let src = "option \"booking_method\" \"FIFO\"\n2024-01-01 open Assets:B\n2024-01-01 open Assets:C\n\
            2024-01-02 * \"b1\"\n  Assets:B  2 HOOL {10 USD}\n  Assets:C\n\
            2024-01-03 * \"b2\"\n  Assets:B  2 HOOL {12 USD}\n  Assets:C\n\
            2024-01-04 * \"s\"\n  Assets:B  -3 HOOL {}\n  Assets:C\n";
        let (t, err) = run(src);
        assert!(err.is_empty());
        assert_eq!(
            t[2].1,
            [
                row("B", "-2 HOOL", Some("10"), None, None),
                row("B", "-1 HOOL", Some("12"), None, None),
                row("C", "32 USD", None, None, None)
            ]
        );
    }

    #[test]
    fn lifo_keeps_insertion_order_on_a_date_tie() {
        // `sorted(reverse=True)` is stable, so the first lot of the day goes first.
        let src = "2024-01-01 open Assets:B \"LIFO\"\n2024-01-01 open Assets:C\n\
            2024-01-02 * \"b\"\n  Assets:B  1 HOOL {10 USD, \"a\"}\n  Assets:B  1 HOOL {11 USD, \"b\"}\n  Assets:C\n\
            2024-01-04 * \"s\"\n  Assets:B  -1 HOOL {}\n  Assets:C\n";
        let (t, err) = run(src);
        assert!(err.is_empty());
        assert_eq!(t[1].1[0], row("B", "-1 HOOL", Some("10"), Some("a"), None));
    }

    #[test]
    fn tolerances_from_cost_and_a_five_digit_quantum() {
        // The USD tolerance 0.055185 doubles to a 5-digit quantum, so the
        // interpolated number is left as computed.
        let src = "option \"infer_tolerance_from_cost\" \"TRUE\"\n2024-01-01 open Assets:A\n2024-01-01 open Assets:C\n\
            2024-01-02 * \"x\"\n  Assets:A  1.5 EUR @ 1.1037 USD\n  Assets:C\n\
            2024-01-03 * \"y\"\n  Assets:A  3 HOOL {1.333 USD}\n  Assets:C  -4.00 USD\n";
        let (t, err) = run(src);
        assert!(err.is_empty());
        assert_eq!(
            t[0].0,
            [
                ("EUR".to_owned(), "0.05".to_owned()),
                ("USD".to_owned(), "0.055185".to_owned())
            ]
        );
        assert_eq!(t[0].1[1], row("C", "-1.65555 USD", None, None, None));
        assert_eq!(t[1].0, [("USD".to_owned(), "0.005".to_owned())]);
    }

    #[test]
    fn average_is_an_error_and_drops_the_group() {
        let src = "2024-01-01 open Assets:B \"AVERAGE\"\n2024-01-01 open Assets:C\n\
            2024-01-02 * \"b\"\n  Assets:B  1 HOOL {10 USD}\n  Assets:C\n\
            2024-01-03 * \"s\"\n  Assets:B  -1 HOOL {}\n  Assets:C\n";
        let (t, err) = run(src);
        assert!(t[1].1.is_empty());
        assert_eq!(err, [("AmbiguousMatchError", 6)]);
    }

    #[test]
    fn an_incomplete_posting_still_lends_its_currency() {
        // The buy can't be interpolated and stays incomplete, but Python keeps
        // it in the inventory: its cost currency resolves the sale's `{date}`
        // to USD, so the sale fails in interpolation, not categorization.
        let src = "2024-01-01 open Assets:B \"NONE\"\n2024-01-01 open Assets:C\n\
            2024-01-02 * \"b\"\n  Assets:B  HOOL {{33.33 USD}}\n  Assets:C  -25 USD\n\
            2024-01-03 * \"s\"\n  Assets:B  -2 HOOL {2024-01-03}\n  Assets:C\n";
        let (t, err) = run(src);
        assert_eq!(t.len(), 2);
        assert_eq!(
            err,
            [
                ("InterpolationError", 4),
                ("InterpolationError", 7),
                ("BookingError", 3)
            ]
        );
    }

    /// Deviation 7: Python crashes in `validate_missing_eliminated` on the
    /// leftover `CostSpec`.
    #[test]
    fn a_leftover_cost_spec_is_reported_as_incomplete() {
        let src = "2024-01-01 open Assets:B\n2024-01-01 open Assets:C\n\
            2024-01-02 * \"a\"\n  Assets:B  2 HOOL {5 USD} @ USD\n  Assets:C  -10 USD\n";
        let (_, err) = run(src);
        assert_eq!(err, [("InterpolationError", 4), ("BookingError", 3)]);
    }

    /// Deviation 8: Python raises `DivisionByZero` computing the per-unit cost.
    #[test]
    fn a_division_by_zero_leaves_the_posting_incomplete() {
        let src = "2024-01-01 open Assets:B\n2024-01-01 open Assets:C\n\
            2024-01-02 * \"a\"\n  Assets:B  0 HOOL {{10 USD}}\n  Assets:C  -10 USD\n";
        let (_, err) = run(src);
        assert_eq!(err, [("BookingError", 3)]);
    }

    /// Python keeps a posting left incomplete in the inventory under its
    /// cost spec, and a later reduction with no cost number matches it.
    #[test]
    fn an_incomplete_lot_can_be_reduced() {
        let src = "2024-01-01 open Assets:B\n2024-01-01 open Assets:Cash\n\
            2024-01-02 * \"buy\"\n  Assets:B  AAPL {{125.50 USD}}\n  Assets:B  3.5 HOOL {100 USD}\n  Assets:Cash  -100.00 USD\n\
            2024-01-03 * \"sell\"\n  Assets:B  -3 HOOL {}\n  Assets:Cash  300 USD\n";
        let (txns, err) = run(src);
        assert_eq!(err, [("InterpolationError", 4), ("BookingError", 3)]);
        let sold = &txns[1].1[0];
        assert_eq!(
            (sold.1.as_str(), sold.2.as_deref()),
            ("-3 HOOL", Some("100"))
        );
    }
}
