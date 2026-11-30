//! Beancount's own plugins (`beancount.plugins.*`), ported.
//!
//! Each function follows its Python namesake. Where Python iterates a
//! `set` of strings, its order changes from run to run; adzuki sorts, and
//! the differential test compares entries that tie on date, type and line
//! as a multiset (docs/dump-format.md).

use std::collections::{BTreeMap, BTreeSet};

use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};

use adzuki_core::data::{
    Amount, Booking, Cost, CustomType, Directive, Error, ErrorKind, Kind, Maybe, Meta, MetaValue,
    Posting, PostingCost,
};
use adzuki_core::inventory::{Inventory, MatchResult, Position};
use adzuki_core::{Date, Decimal, FileId, Span};
use regex::Regex;

use super::balance::opens;
use super::pad::{Item, by_account};
use super::pyliteral::{self, Py};
use super::{Context, Entries, Outcome, entry_accounts, error, is_under};
use crate::booking::{infer_tolerances, weight};
use std::sync::Arc;

fn nowhere() -> Span {
    Span {
        file: FileId(0),
        start: 0,
        end: 0,
    }
}

/// `meta.get(key)`, where Python's dict also holds `filename` and `lineno`.
fn meta_lookup(meta: &Meta, key: &str) -> Option<MetaValue> {
    match key {
        "filename" => Some(MetaValue::Str(meta.file.to_string())),
        "lineno" => Some(MetaValue::Number(Decimal::new(false, meta.line.into(), 0))),
        _ => meta.get(key).cloned(),
    }
}

/// `bool(value)`.
fn truthy(v: &MetaValue) -> bool {
    match v {
        MetaValue::Bool(b) => *b,
        MetaValue::Null => false,
        MetaValue::Str(s) | MetaValue::Account(s) => !s.is_empty(),
        MetaValue::Number(n) => !n.is_zero(),
        MetaValue::Amount(a) => !matches!(a.number, Maybe::Some(n) if n.is_zero()),
        MetaValue::Date(_) | MetaValue::Tolerances(_) => true,
    }
}

/// `account_types.get_account_type`.
fn account_type(account: &str) -> &str {
    account.split(':').next().unwrap_or("")
}

fn units_currency(p: &Posting) -> Option<&str> {
    p.units
        .as_ref()
        .and_then(|u| u.currency.as_option())
        .map(String::as_str)
}

fn cost_currency(p: &Posting) -> Option<&str> {
    match &p.cost {
        Some(PostingCost::Cost(c)) => Some(&c.currency),
        Some(PostingCost::Spec(c)) => c.currency.as_option().map(String::as_str),
        None => None,
    }
}

fn plain_error(kind: ErrorKind, file: &str, message: String) -> Error {
    Error {
        kind,
        file: file.into(),
        line: 0,
        message,
    }
}

// --- auto_accounts, implicit_prices ---------------------------------------

pub(super) fn auto_insert_open(entries: Entries, _: &Context, _: Option<&str>) -> Outcome {
    let opened: HashSet<&str> = entries
        .iter()
        .filter_map(|e| match &e.kind {
            Kind::Open { account, .. } => Some(account.as_str()),
            _ => None,
        })
        .collect();
    let mut first: BTreeMap<&str, Date> = BTreeMap::new();
    for e in &entries {
        for a in entry_accounts(e) {
            first.entry(a).or_insert(e.date);
        }
    }
    let mut new: Entries = Vec::new();
    for (index, (account, date)) in first.iter().enumerate() {
        if !opened.contains(account) {
            new.push(Arc::new(Directive {
                date: *date,
                meta: Meta::new("<auto_accounts>", index as u32),
                kind: Kind::Open {
                    account: (*account).to_owned(),
                    currencies: None,
                    booking: None,
                },
                span: nowhere(),
            }));
        }
    }
    if new.is_empty() {
        return Ok((entries, Vec::new()));
    }
    new.extend(entries);
    new.sort_by_key(|d| d.sort_key());
    Ok((new, Vec::new()))
}

pub(super) fn add_implicit_prices(entries: Entries, _: &Context, _: Option<&str>) -> Outcome {
    let mut out = Vec::with_capacity(entries.len());
    let mut seen: HashSet<(Date, String, Decimal, String)> = HashSet::default();
    let mut balances: HashMap<String, Inventory> = HashMap::default();
    for entry in entries {
        let mut prices = Vec::new();
        if let Kind::Transaction { postings, .. } = &entry.kind {
            for p in postings {
                let Some(Amount {
                    number: Maybe::Some(n),
                    currency: Maybe::Some(c),
                }) = &p.units
                else {
                    continue;
                };
                let cost = match &p.cost {
                    Some(PostingCost::Cost(cost)) => Some(cost),
                    _ => None,
                };
                let (_, matched) = balances
                    .entry(p.account.clone())
                    .or_default()
                    .add(*n, c, cost);
                let made = if let Some(price) = &p.price {
                    Some(("from_price", price.clone()))
                } else {
                    cost.filter(|_| matched != MatchResult::Reduced)
                        .map(|cost| ("from_cost", Amount::new(cost.number, cost.currency.clone())))
                };
                let Some((how, amount)) = made else { continue };
                let (Maybe::Some(pn), Maybe::Some(pc)) = (&amount.number, &amount.currency) else {
                    continue;
                };
                if seen.insert((entry.date, c.clone(), *pn, pc.clone())) {
                    let mut meta = Meta::new(entry.meta.file.clone(), entry.meta.line);
                    meta.insert("__implicit_prices__".into(), MetaValue::Str(how.into()));
                    prices.push(Directive {
                        date: entry.date,
                        meta,
                        kind: Kind::Price {
                            currency: c.clone(),
                            amount,
                        },
                        span: entry.span,
                    });
                }
            }
        }
        out.push(entry);
        out.extend(prices.into_iter().map(Arc::new));
    }
    Ok((out, Vec::new()))
}

// --- check_closing, close_tree, check_drained -----------------------------

pub(super) fn check_closing(mut entries: Entries, _: &Context, _: Option<&str>) -> Outcome {
    let mut out = Vec::with_capacity(entries.len());
    for mut entry in entries.drain(..) {
        let date = entry.date;
        let closing = |p: &Posting| {
            p.meta
                .as_ref()
                .and_then(|m| meta_lookup(m, "closing"))
                .as_ref()
                .is_some_and(truthy)
        };
        // a copy only of a transaction with a closing posting: the others are left as they are
        let closes = matches!(&entry.kind, Kind::Transaction { postings, .. } if postings.iter().any(closing));
        if closes && let Kind::Transaction { postings, .. } = &mut Arc::make_mut(&mut entry).kind {
            for p in postings.iter_mut() {
                let closing = p.meta.as_ref().and_then(|m| meta_lookup(m, "closing"));
                if !closing.as_ref().is_some_and(truthy) {
                    continue;
                }
                if let Some(m) = &mut p.meta {
                    m.entries.retain(|(k, _)| k != "closing");
                }
                let Some(next) = date.next_day() else {
                    return Err((out, "date value out of range".into()));
                };
                let currency = p
                    .units
                    .as_ref()
                    .map_or(Maybe::Missing, |u| u.currency.clone());
                out.push(Arc::new(Directive {
                    date: next,
                    meta: Meta::new("<check_closing>", 0),
                    kind: Kind::Balance {
                        account: p.account.clone(),
                        amount: Amount {
                            number: Maybe::Some(Decimal::ZERO),
                            currency,
                        },
                        tolerance: None,
                        diff_amount: None,
                    },
                    span: nowhere(),
                }));
            }
        }
        out.push(entry);
    }
    Ok((out, Vec::new()))
}

pub(super) fn close_tree(entries: Entries, _: &Context, _: Option<&str>) -> Outcome {
    let opens: BTreeSet<String> = entries
        .iter()
        .filter_map(|e| match &e.kind {
            Kind::Open { account, .. } => Some(account.clone()),
            _ => None,
        })
        .collect();
    let mut closes: HashSet<String> = entries
        .iter()
        .filter_map(|e| match &e.kind {
            Kind::Close { account } => Some(account.clone()),
            _ => None,
        })
        .collect();
    let mut out = Vec::with_capacity(entries.len());
    for entry in entries {
        let Kind::Close { account } = &entry.kind else {
            out.push(entry);
            continue;
        };
        let prefix = format!("{account}:");
        let subs: Vec<String> = opens
            .iter()
            .filter(|a| a.starts_with(&prefix) && !closes.contains(*a))
            .cloned()
            .collect();
        for sub in subs {
            out.push(Arc::new(Directive {
                date: entry.date,
                meta: Meta::new("<beancount.plugins.close_tree>", 0),
                kind: Kind::Close {
                    account: sub.clone(),
                },
                span: nowhere(),
            }));
            closes.insert(sub);
        }
        // A close of an account never opened is dropped.
        if opens.contains(account) {
            out.push(entry);
        }
    }
    Ok((out, Vec::new()))
}

pub(super) fn check_drained(entries: Entries, ctx: &Context, _: Option<&str>) -> Outcome {
    let roots = ctx.options.root_names();
    let covered = |a: &str| roots[..3].contains(&account_type(a));
    let mut currencies: HashMap<String, BTreeSet<String>> = HashMap::default();
    let mut asserted: HashMap<String, HashSet<(Date, String)>> = HashMap::default();
    let mut out = Vec::with_capacity(entries.len());
    for entry in entries {
        match &entry.kind {
            Kind::Transaction { postings, .. } => {
                for p in postings {
                    if covered(&p.account)
                        && let Some(c) = units_currency(p)
                    {
                        currencies
                            .entry(p.account.clone())
                            .or_default()
                            .insert(c.to_owned());
                    }
                }
            }
            Kind::Open {
                account,
                currencies: Some(cs),
                ..
            } if covered(account) => {
                currencies
                    .entry(account.clone())
                    .or_default()
                    .extend(cs.iter().cloned());
            }
            Kind::Balance {
                account, amount, ..
            } if covered(account) => {
                if let Some(c) = amount.currency.as_option() {
                    asserted
                        .entry(account.clone())
                        .or_default()
                        .insert((entry.date, c.clone()));
                }
            }
            Kind::Close { account } if covered(account) => {
                let done = asserted.get(account);
                for c in currencies.get(account).into_iter().flatten() {
                    if done.is_some_and(|d| d.contains(&(entry.date, c.clone()))) {
                        continue;
                    }
                    let Some(next) = entry.date.next_day() else {
                        return Err((out, "date value out of range".into()));
                    };
                    out.push(Arc::new(Directive {
                        date: next,
                        meta: entry.meta.clone(),
                        kind: Kind::Balance {
                            account: account.clone(),
                            amount: Amount::new(Decimal::ZERO, c.clone()),
                            tolerance: None,
                            diff_amount: None,
                        },
                        span: entry.span,
                    }));
                }
            }
            _ => {}
        }
        out.push(entry);
    }
    Ok((out, Vec::new()))
}

// --- validations ----------------------------------------------------------

pub(super) fn validate_coherent_cost(entries: Entries, _: &Context, _: Option<&str>) -> Outcome {
    let mut with_cost: HashMap<&str, &Directive> = HashMap::default();
    let mut without_cost: HashMap<&str, &Directive> = HashMap::default();
    for e in &entries {
        let Kind::Transaction { postings, .. } = &e.kind else {
            continue;
        };
        for p in postings {
            let Some(c) = units_currency(p) else { continue };
            let target = if p.cost.is_none() {
                &mut without_cost
            } else {
                &mut with_cost
            };
            target.entry(c).or_insert(e);
        }
    }
    let errors = with_cost
        .keys()
        .filter_map(|c| without_cost.get(c).map(|e| (c, e)))
        .map(|(c, e)| {
            error(
                ErrorKind::CoherentCostError,
                &e.meta,
                format!("Currency '{c}' is used both with and without cost"),
            )
        })
        .collect();
    Ok((entries, errors))
}

/// `value in values` across Python's types.
fn py_contains(values: &[Py], value: &MetaValue) -> bool {
    values.iter().any(|v| match (v, value) {
        (Py::Str(a), MetaValue::Str(b) | MetaValue::Account(b)) => a == b,
        (Py::Int(a), MetaValue::Number(n)) => {
            Decimal::from_python_str(&a.to_string()).is_some_and(|d| d == *n)
        }
        (Py::Int(a), MetaValue::Bool(b)) => *a == i128::from(*b),
        (Py::Bool(a), MetaValue::Bool(b)) => a == b,
        (Py::Bool(a), MetaValue::Number(n)) => *n == Decimal::new(false, u128::from(*a), 0),
        (Py::None, MetaValue::Null) => true,
        _ => false,
    })
}

pub(super) fn validate_commodity_attr(
    entries: Entries,
    _: &Context,
    config: Option<&str>,
) -> Outcome {
    let parsed = match pyliteral::parse(config.unwrap_or_default()) {
        Ok(p) => p,
        Err(why) => return Err((entries, why)),
    };
    let Py::Dict(pairs) = parsed else {
        let e = plain_error(
            ErrorKind::ConfigError,
            "<commodity_attr>",
            "Invalid configuration for commodity_attr plugin; skipping.".into(),
        );
        return Ok((entries, vec![e]));
    };
    // `frozenset(values)`; a string is a set of its characters.
    let mut rules: Vec<(Py, Option<Vec<Py>>)> = Vec::new();
    for (attr, values) in pairs {
        let values = match values {
            Py::None => None,
            Py::Seq(v) => Some(v),
            Py::Str(s) => Some(s.chars().map(|c| Py::Str(c.into())).collect()),
            Py::Dict(d) => Some(d.into_iter().map(|(k, _)| k).collect()),
            _ => return Err((entries, "a value is not iterable".into())),
        };
        match rules.iter_mut().find(|(a, _)| *a == attr) {
            Some(slot) => slot.1 = values,
            None => rules.push((attr, values)),
        }
    }
    let mut errors = Vec::new();
    for e in &entries {
        let Kind::Commodity { currency } = &e.kind else {
            continue;
        };
        for (attr, values) in &rules {
            let value = match attr {
                Py::Str(a) => meta_lookup(&e.meta, a).filter(|v| *v != MetaValue::Null),
                _ => None,
            };
            let name = match attr {
                Py::Str(a) => a.clone(),
                other => format!("{other:?}"),
            };
            let Some(value) = value else {
                errors.push(error(
                    ErrorKind::CommodityError,
                    &e.meta,
                    format!("Missing attribute '{name}' for Commodity directive {currency}"),
                ));
                continue;
            };
            if let Some(vs) = values
                && !vs.is_empty()
                && !py_contains(vs, &value)
            {
                errors.push(error(
                    ErrorKind::CommodityError,
                    &e.meta,
                    format!("Invalid value for attribute {name}, Commodity directive {currency}"),
                ));
            }
        }
    }
    Ok((entries, errors))
}

pub(super) fn validate_leaf_only(entries: Entries, _: &Context, _: Option<&str>) -> Outcome {
    let filed = by_account(&entries);
    let accounts: Vec<&str> = filed.iter().map(|(a, _)| *a).collect();
    let opens = opens(&entries);
    let mut errors = Vec::new();
    for (account, items) in &filed {
        if items.is_empty()
            || !accounts
                .iter()
                .any(|a| a != account && is_under(a, account))
        {
            continue;
        }
        let only_declarations = items.iter().all(|it| match it {
            Item::Entry(i) => matches!(entries[*i].kind, Kind::Open { .. } | Kind::Balance { .. }),
            Item::Posting(..) => false,
        });
        if only_declarations {
            continue;
        }
        let message = format!("Non-leaf account '{account}' has postings on it");
        errors.push(match opens.get(account) {
            Some(open) => error(ErrorKind::LeafOnlyError, &open.meta, message),
            None => plain_error(ErrorKind::LeafOnlyError, "<leafonly>", message),
        });
    }
    Ok((entries, errors))
}

/// What `compare.hash_entry(entry, exclude_meta=True)` hashes: the `str()`
/// of every field but `meta` and `diff_amount`, concatenated; lists and sets
/// as the sorted hashes of their elements.
fn entry_key(d: &Directive) -> String {
    fn amount(a: &Amount) -> String {
        let n = a.number.as_option().map_or(String::new(), |n| n.to_fixed());
        let c = a.currency.as_option().map_or(MISSING, String::as_str);
        format!("{n} {c}")
    }
    fn opt<T: ToString>(v: Option<T>) -> String {
        v.map_or("None".into(), |v| v.to_string())
    }
    fn set<'a>(items: impl Iterator<Item = String> + 'a) -> String {
        let mut v: Vec<String> = items.map(|s| format!("\u{1}{s}\u{2}")).collect();
        v.sort();
        v.concat()
    }
    const MISSING: &str = "<class 'beancount.core.number.MISSING'>";
    fn maybe_num(m: &Maybe<Decimal>) -> String {
        m.as_option()
            .map_or(MISSING.into(), |n| format!("Decimal('{n}')"))
    }
    fn posting(p: &Posting) -> String {
        let units = p.units.as_ref().map_or(MISSING.into(), amount);
        let cost = match &p.cost {
            None => "None".into(),
            Some(PostingCost::Cost(c)) => {
                format!(
                    "Cost({}|{}|{:?}|{:?})",
                    c.number, c.currency, c.date, c.label
                )
            }
            Some(PostingCost::Spec(c)) => format!(
                "CostSpec({}|{}|{}|{:?}|{:?}|{:?})",
                maybe_num(&c.number_per),
                c.number_total.as_ref().map_or("None".into(), maybe_num),
                c.currency.as_option().map_or(MISSING, String::as_str),
                c.date,
                c.label,
                c.merge
            ),
        };
        let price = p.price.as_ref().map_or("None".into(), amount);
        format!("{}{units}{cost}{price}{}", p.account, opt(p.flag))
    }
    let date = d.date.to_string();
    match &d.kind {
        Kind::Open {
            account,
            currencies,
            booking,
        } => format!(
            "{date}{account}{}{}",
            currencies
                .as_ref()
                .map_or("None".into(), |cs| set(cs.iter().cloned())),
            booking.map_or("None".into(), |b| format!("Booking.{}", b.name()))
        ),
        Kind::Close { account } => format!("{date}{account}"),
        Kind::Commodity { currency } => format!("{date}{currency}"),
        Kind::Pad {
            account,
            source_account,
        } => format!("{date}{account}{source_account}"),
        Kind::Balance {
            account,
            amount: a,
            tolerance,
            ..
        } => format!("{date}{account}{}{}", amount(a), opt(*tolerance)),
        Kind::Transaction {
            flag,
            payee,
            narration,
            tags,
            links,
            postings,
        } => format!(
            "{date}{flag}{}{narration}{}{}{}",
            opt(payee.as_ref()),
            set(tags.iter().cloned()),
            set(links.iter().cloned()),
            set(postings.iter().map(posting))
        ),
        Kind::Note {
            account,
            comment,
            tags,
            links,
        } => {
            format!(
                "{date}{account}{comment}{}{}",
                set(tags.iter().cloned()),
                set(links.iter().cloned())
            )
        }
        Kind::Event { kind, description } => format!("{date}{kind}{description}"),
        Kind::Query { name, query_string } => format!("{date}{name}{query_string}"),
        Kind::Price {
            currency,
            amount: a,
        } => format!("{date}{currency}{}", amount(a)),
        Kind::Document {
            account,
            filename,
            tags,
            links,
        } => {
            format!(
                "{date}{account}{filename}{}{}",
                set(tags.iter().cloned()),
                set(links.iter().cloned())
            )
        }
        Kind::Custom { kind, values } => {
            let values = values.as_ref().map_or("None".into(), |vs| {
                set(vs.iter().map(|(v, t)| {
                    let value = match v {
                        MetaValue::Str(s) | MetaValue::Account(s) => s.clone(),
                        MetaValue::Number(n) => n.to_string(),
                        MetaValue::Date(d) => d.to_string(),
                        MetaValue::Bool(b) => if *b { "True" } else { "False" }.into(),
                        MetaValue::Amount(a) => amount(a),
                        MetaValue::Null => "None".into(),
                        MetaValue::Tolerances(_) => String::new(),
                    };
                    let dtype = match t {
                        CustomType::Str => "<class 'str'>",
                        CustomType::Decimal => "<class 'decimal.Decimal'>",
                        CustomType::Date => "<class 'datetime.date'>",
                        CustomType::Bool => "<class 'bool'>",
                        CustomType::Amount => "<class 'beancount.core.amount.Amount'>",
                        CustomType::Account => "<AccountDummy>",
                    };
                    format!("{value}{dtype}")
                }))
            });
            format!("{date}{kind}{values}")
        }
    }
}

pub(super) fn validate_no_duplicates(entries: Entries, _: &Context, _: Option<&str>) -> Outcome {
    let mut seen: HashSet<String> = HashSet::default();
    let mut errors = Vec::new();
    for e in &entries {
        if !seen.insert(entry_key(e)) && !matches!(e.kind, Kind::Price { .. }) {
            errors.push(error(
                ErrorKind::CompareError,
                &e.meta,
                "Duplicate entry".into(),
            ));
        }
    }
    Ok((entries, errors))
}

pub(super) fn validate_unused_accounts(entries: Entries, _: &Context, _: Option<&str>) -> Outcome {
    let mut open_map: HashMap<&str, &Directive> = HashMap::default();
    let mut referenced: HashSet<&str> = HashSet::default();
    for e in &entries {
        if let Kind::Open { account, .. } = &e.kind {
            open_map.insert(account, e);
        } else {
            referenced.extend(entry_accounts(e));
        }
    }
    let errors = open_map
        .iter()
        .filter(|(a, _)| !referenced.contains(*a))
        .map(|(a, e)| {
            error(
                ErrorKind::UnusedAccountError,
                &e.meta,
                format!("Unused account '{a}'"),
            )
        })
        .collect();
    Ok((entries, errors))
}

pub(super) fn validate_one_commodity(
    entries: Entries,
    _: &Context,
    config: Option<&str>,
) -> Outcome {
    let accounts_re = match config.filter(|c| !c.is_empty()) {
        Some(pattern) => match Regex::new(&format!("^(?:{pattern})")) {
            Ok(r) => Some(r),
            Err(e) => return Err((entries, e.to_string())),
        },
        None => None,
    };
    let multi = |cs: &Option<Vec<String>>| cs.as_ref().is_some_and(|c| c.len() > 1);
    let mut skip: HashSet<&str> = HashSet::default();
    for e in &entries {
        let Kind::Open {
            account,
            currencies,
            ..
        } = &e.kind
        else {
            continue;
        };
        let wanted = meta_lookup(&e.meta, "onecommodity").is_none_or(|v| truthy(&v));
        if !wanted
            || accounts_re.as_ref().is_some_and(|r| !r.is_match(account))
            || multi(currencies)
        {
            skip.insert(account);
        }
    }
    let mut units: HashMap<&str, HashSet<&str>> = HashMap::default();
    let mut costs: HashMap<&str, HashSet<&str>> = HashMap::default();
    let mut units_source: HashMap<&str, &Directive> = HashMap::default();
    let mut cost_source: HashMap<&str, &Directive> = HashMap::default();
    for e in &entries {
        match &e.kind {
            Kind::Transaction { postings, .. } => {
                for p in postings {
                    if skip.contains(p.account.as_str()) {
                        continue;
                    }
                    let set = units.entry(&p.account).or_default();
                    set.insert(units_currency(p).unwrap_or(""));
                    if set.len() > 1 {
                        units_source.insert(&p.account, e);
                    }
                    if p.cost.is_some() {
                        let set = costs.entry(&p.account).or_default();
                        set.insert(cost_currency(p).unwrap_or(""));
                        if set.len() > 1 {
                            cost_source.insert(&p.account, e);
                        }
                    }
                }
            }
            Kind::Balance {
                account, amount, ..
            } => {
                if skip.contains(account.as_str()) {
                    continue;
                }
                let set = units.entry(account).or_default();
                set.insert(amount.currency.as_option().map_or("", String::as_str));
                if set.len() > 1 {
                    units_source.insert(account, e);
                }
            }
            Kind::Open {
                account,
                currencies,
                ..
            } if multi(currencies) => {
                skip.insert(account);
            }
            _ => {}
        }
    }
    let mut errors = Vec::new();
    for (map, source, what) in [
        (&units, &units_source, "currency"),
        (&costs, &cost_source, "cost currency"),
    ] {
        for (account, cs) in map {
            if !skip.contains(account) && cs.len() > 1 {
                let mut cs: Vec<&str> = cs.iter().copied().collect();
                cs.sort();
                errors.push(error(
                    ErrorKind::OneCommodityError,
                    &source[account].meta,
                    format!(
                        "More than one {what} in account '{account}': {}",
                        cs.join(",")
                    ),
                ));
            }
        }
    }
    Ok((entries, errors))
}

pub(super) fn validate_sell_gains(entries: Entries, ctx: &Context, _: Option<&str>) -> Outcome {
    let roots = ctx.options.root_names();
    let proceeds_types = [roots[0], roots[1], roots[2], roots[4]];
    let two = Decimal::new(false, 2, 0);
    let mut errors = Vec::new();
    for e in &entries {
        let Kind::Transaction { postings, .. } = &e.kind else {
            continue;
        };
        let at_cost: Vec<&Posting> = postings.iter().filter(|p| p.cost.is_some()).collect();
        if at_cost.is_empty() || !at_cost.iter().all(|p| p.price.is_some()) {
            continue;
        }
        let mut price_total = Inventory::new();
        let mut proceeds = Inventory::new();
        for p in postings {
            if p.cost.is_some() {
                let (Some(price), Some(Maybe::Some(u))) =
                    (&p.price, p.units.as_ref().map(|u| &u.number))
                else {
                    continue;
                };
                if let (Maybe::Some(pn), Maybe::Some(pc)) = (&price.number, &price.currency) {
                    price_total.add(*pn * -*u, pc, None);
                }
            } else if proceeds_types.contains(&account_type(&p.account))
                && let Some((Maybe::Some(n), Maybe::Some(c))) = weight(p)
            {
                proceeds.add(n, &c, None);
            }
        }
        let mut left: Vec<(String, Decimal)> = proceeds
            .iter()
            .map(|p| (p.currency.clone(), p.number))
            .collect();
        let tolerances = infer_tolerances(postings, ctx.options, true);
        let mut invalid = false;
        for p in price_total.iter() {
            let tolerance = tolerances.get(&p.currency) * two;
            let got = match left.iter().position(|(c, _)| *c == p.currency) {
                Some(i) => left.remove(i).1,
                None => Decimal::ZERO,
            };
            if (p.number - got).abs() > tolerance {
                invalid = true;
                break;
            }
        }
        if invalid || !left.is_empty() {
            errors.push(error(
                ErrorKind::SellGainsError,
                &e.meta,
                "Invalid price vs. proceeds/gains".into(),
            ));
        }
    }
    Ok((entries, errors))
}

pub(super) fn validate_unique_prices(entries: Entries, _: &Context, _: Option<&str>) -> Outcome {
    let mut groups: HashMap<(Date, &str, Option<&String>), Vec<&Directive>> = HashMap::default();
    for e in &entries {
        if let Kind::Price { currency, amount } = &e.kind {
            groups
                .entry((e.date, currency, amount.currency.as_option()))
                .or_default()
                .push(e);
        }
    }
    let mut errors = Vec::new();
    for list in groups.values().filter(|l| l.len() > 1) {
        let number = |e: &Directive| match &e.kind {
            Kind::Price { amount, .. } => amount.number.as_option().copied(),
            _ => None,
        };
        let first = number(list[0]);
        if list.iter().any(|e| number(e) != first) {
            // `{number: entry}` keeps the first number's key with its last entry.
            let last = list
                .iter()
                .rev()
                .find(|e| number(e) == first)
                .expect("the first is there");
            errors.push(error(
                ErrorKind::UniquePricesError,
                &last.meta,
                "Disagreeing price entries".into(),
            ));
        }
    }
    Ok((entries, errors))
}

/// `Inventory.average().get_only_position()`: `Err` when there is more
/// than one (Python asserts).
fn only_average(inv: &Inventory) -> Result<Option<(Decimal, String, Option<Cost>)>, String> {
    type Group<'a> = ((String, Option<String>), Vec<&'a Position>);
    let mut groups: Vec<Group> = Vec::new();
    for p in inv.iter() {
        let key = (
            p.currency.clone(),
            p.cost.as_ref().map(|c| c.currency.clone()),
        );
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, v)) => v.push(p),
            None => groups.push((key, vec![p])),
        }
    }
    let mut out = Vec::new();
    for ((currency, cost_currency), positions) in groups {
        let total = positions.iter().fold(Decimal::ZERO, |s, p| s + p.number);
        if total.is_zero() {
            continue;
        }
        let cost = match cost_currency {
            Some(cc) => {
                let total_cost = positions.iter().fold(Decimal::ZERO, |s, p| {
                    s + p.cost.as_ref().map_or(p.number, |c| c.number * p.number)
                });
                let number = total_cost
                    .checked_div(total)
                    .map_err(|_| "division failed".to_owned())?;
                let date = positions
                    .iter()
                    .filter_map(|p| p.cost.as_ref().and_then(|c| c.date))
                    .min();
                Some(Cost {
                    number,
                    currency: cc,
                    date,
                    label: None,
                })
            }
            None => None,
        };
        out.push((total, currency, cost));
    }
    match out.len() {
        0 => Ok(None),
        1 => Ok(out.pop()),
        _ => Err("Inventory has more than one expected position".into()),
    }
}

pub(super) fn validate_average_cost(
    entries: Entries,
    _: &Context,
    config: Option<&str>,
) -> Outcome {
    let tolerance = match config.map(str::trim).filter(|c| !c.is_empty()) {
        None => 0.01,
        Some(text) => match pyliteral::parse(text) {
            Ok(Py::Float(f)) => f,
            Ok(_) => {
                return Err((
                    entries,
                    "Invalid configuration for check_average_cost: must be a float".into(),
                ));
            }
            Err(why) => return Err((entries, why)),
        },
    };
    let opens = opens(&entries);
    let none_booking: HashSet<&str> = opens
        .iter()
        .filter(|(_, e)| {
            matches!(
                e.kind,
                Kind::Open {
                    booking: Some(Booking::None),
                    ..
                }
            )
        })
        .map(|(a, _)| *a)
        .collect();
    let mut balances: HashMap<(String, String, Option<String>), Inventory> = HashMap::default();
    let mut errors = Vec::new();
    let mut failure = None;
    'entries: for e in &entries {
        let Kind::Transaction { postings, .. } = &e.kind else {
            continue;
        };
        for p in postings {
            if !none_booking.contains(p.account.as_str()) {
                continue;
            }
            let Some(Amount {
                number: Maybe::Some(n),
                currency: Maybe::Some(c),
            }) = &p.units
            else {
                continue;
            };
            let cost = match &p.cost {
                Some(PostingCost::Cost(c)) => Some(c),
                _ => None,
            };
            let key = (
                p.account.clone(),
                c.clone(),
                cost.map(|c| c.currency.clone()),
            );
            let balance = balances.entry(key).or_default();
            if *n < Decimal::ZERO {
                match only_average(balance) {
                    Err(why) => {
                        failure = Some(why);
                        break 'entries;
                    }
                    Ok(Some((_, _, avg_cost))) => {
                        let (Some(avg), Some(cost)) = (avg_cost, cost) else {
                            failure = Some("'NoneType' object has no attribute 'number'".into());
                            break 'entries;
                        };
                        let low = avg.number.mul_f64(1.0 - tolerance);
                        let high = avg.number.mul_f64(1.0 + tolerance);
                        let (Some(low), Some(high)) = (low, high) else {
                            continue;
                        };
                        if !(low <= cost.number && cost.number <= high) {
                            errors.push(error(
                                ErrorKind::MatchBasisError,
                                &e.meta,
                                format!(
                                    "Cost basis on reducing posting is too far from the average cost ({} vs. {})",
                                    cost.number, avg.number
                                ),
                            ));
                        }
                    }
                    Ok(None) => {}
                }
            }
            balance.add(*n, c, cost);
        }
    }
    match failure {
        Some(why) => Err((entries, why)),
        None => Ok((entries, errors)),
    }
}

// --- currency_accounts ----------------------------------------------------

pub(super) fn insert_currency_trading_postings(
    entries: Entries,
    _: &Context,
    config: Option<&str>,
) -> Outcome {
    let Some(config) = config else {
        return Err((
            entries,
            "missing 1 required positional argument: 'config'".into(),
        ));
    };
    let base = config.trim();
    let base = if super::documents::is_valid_account(base) {
        base
    } else {
        "Equity:CurrencyAccounts"
    };
    let Some(earliest) = entries.first().map(|e| e.date) else {
        return Err((entries, "list index out of range".into()));
    };
    let mut new_accounts: BTreeSet<String> = BTreeSet::new();
    let mut out = Vec::with_capacity(entries.len());
    for mut entry in entries.iter().cloned() {
        // the postings a transaction gets instead, when it trades currencies: only that one is copied
        let mut replaced: Option<Vec<Posting>> = None;
        if let Kind::Transaction { postings, .. } = &entry.kind {
            // `group_postings_by_weight_currency`.
            let mut groups: Vec<(String, Vec<Posting>)> = Vec::new();
            let mut has_price = false;
            for p in postings.iter() {
                let priced = p
                    .price
                    .as_ref()
                    .is_some_and(|a| !matches!(a.number, Maybe::Some(n) if n.is_zero()));
                let mut currency = units_currency(p).unwrap_or("").to_owned();
                if p.cost.is_some() {
                    currency = cost_currency(p).unwrap_or("").to_owned();
                    if priced
                        && p.price.as_ref().and_then(|a| a.currency.as_option()) != Some(&currency)
                    {
                        return Err((entries, "AssertionError".into()));
                    }
                }
                has_price |= priced;
                match groups.iter_mut().find(|(c, _)| *c == currency) {
                    Some((_, v)) => v.push(p.clone()),
                    None => groups.push((currency, vec![p.clone()])),
                }
            }
            if has_price && groups.len() > 1 {
                let mut new_postings = Vec::new();
                for (currency, group) in groups {
                    // `get_neutralizing_postings`: the group's cost, summed.
                    let mut inv = Inventory::new();
                    for p in &group {
                        let Some(Amount {
                            number: Maybe::Some(n),
                            currency: Maybe::Some(c),
                        }) = &p.units
                        else {
                            continue;
                        };
                        match &p.cost {
                            Some(PostingCost::Cost(cost)) => {
                                inv.add(cost.number * *n, &cost.currency, None)
                            }
                            _ => inv.add(*n, c, None),
                        };
                    }
                    if inv.is_empty() {
                        new_postings.extend(group);
                        continue;
                    }
                    if inv.len() > 1 {
                        return Err((
                            entries,
                            "Inventory has more than one expected position".into(),
                        ));
                    }
                    let total = inv.iter().next().expect("one").clone();
                    for mut p in group {
                        p.price = None;
                        new_postings.push(p);
                    }
                    let account = format!("{base}:{currency}");
                    new_accounts.insert(account.clone());
                    new_postings.push(Posting {
                        account,
                        units: Some(Amount::new(-total.number, total.currency)),
                        cost: None,
                        price: None,
                        flag: None,
                        meta: None,
                        span: nowhere(),
                    });
                }
                replaced = Some(new_postings);
            }
        }
        if let Some(new_postings) = replaced {
            let e = Arc::make_mut(&mut entry);
            if let Kind::Transaction { postings, .. } = &mut e.kind {
                *postings = new_postings;
            }
            e.meta
                .insert("currency_accounts_processed".into(), MetaValue::Bool(true));
        }
        out.push(entry);
    }
    let mut result: Entries = new_accounts
        .into_iter()
        .enumerate()
        .map(|(i, account)| {
            Arc::new(Directive {
                date: earliest,
                meta: Meta::new("<currency_accounts>", i as u32),
                kind: Kind::Open {
                    account,
                    currencies: None,
                    booking: None,
                },
                span: nowhere(),
            })
        })
        .collect();
    result.extend(out);
    Ok((result, Vec::new()))
}
