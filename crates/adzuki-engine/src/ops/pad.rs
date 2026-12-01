//! `beancount.ops.pad`: insert the transaction each `pad` stands for.
//!
//! For each padded account, the postings of the account and everything
//! below it are replayed in `posting_sortkey` order. A failing `balance`
//! after an active `pad` (and not yet padded in that currency) gets a
//! padding transaction for the difference, dated and placed at the pad.

use rustc_hash::FxHashMap as HashMap;

use adzuki_core::Decimal;
use adzuki_core::data::{
    Amount, CustomType, Directive, Error, ErrorKind, Kind, Maybe, MetaValue, Posting,
};

use super::balance::{amount_str, tolerance};
use super::{Context, Entries, Outcome, error, is_under};
use crate::held::Held;
use std::sync::Arc;

/// What `realization.postings_by_account` files under an account.
#[derive(Clone, Copy)]
pub(super) enum Item {
    Posting(usize, usize),
    Entry(usize),
}

impl Item {
    fn entry(self) -> usize {
        match self {
            Item::Posting(e, _) | Item::Entry(e) => e,
        }
    }
}

/// `postings_by_account`, keeping the order accounts first appear in.
pub(super) fn by_account(entries: &[Arc<Directive>]) -> Vec<(&str, Vec<Item>)> {
    fn file<'a>(
        index: &mut HashMap<&'a str, usize>,
        out: &mut Vec<(&'a str, Vec<Item>)>,
        account: &'a str,
        item: Item,
    ) {
        let slot = *index.entry(account).or_insert_with(|| {
            out.push((account, Vec::new()));
            out.len() - 1
        });
        out[slot].1.push(item);
    }
    let mut index: HashMap<&str, usize> = HashMap::default();
    let mut out: Vec<(&str, Vec<Item>)> = Vec::new();
    let mut file = |account, item| file(&mut index, &mut out, account, item);
    for (i, e) in entries.iter().enumerate() {
        match &e.kind {
            Kind::Transaction { postings, .. } => {
                for (j, p) in postings.iter().enumerate() {
                    file(&p.account, Item::Posting(i, j));
                }
            }
            Kind::Open { account, .. }
            | Kind::Close { account }
            | Kind::Balance { account, .. }
            | Kind::Note { account, .. }
            | Kind::Document { account, .. } => file(account, Item::Entry(i)),
            Kind::Pad {
                account,
                source_account,
            } => {
                file(account, Item::Entry(i));
                file(source_account, Item::Entry(i));
            }
            Kind::Custom {
                values: Some(values),
                ..
            } => {
                for (v, t) in values {
                    if let (MetaValue::Account(a), CustomType::Account) = (v, t) {
                        file(a, Item::Entry(i));
                    }
                }
            }
            _ => {}
        }
    }
    out
}

pub(super) fn pad(entries: Entries, ctx: &Context, _: Option<&str>) -> Outcome {
    let mut errors: Vec<Error> = Vec::new();
    let mut padded_accounts: Vec<&str> = entries
        .iter()
        .filter_map(|e| match &e.kind {
            Kind::Pad { account, .. } => Some(account.as_str()),
            _ => None,
        })
        .collect();
    padded_accounts.sort();
    padded_accounts.dedup();
    let filed = by_account(&entries);
    let mut new_entries: HashMap<usize, Vec<Directive>> = HashMap::default();

    for padded in padded_accounts {
        let mut items: Vec<Item> = filed
            .iter()
            .filter(|(a, _)| is_under(a, padded))
            .flat_map(|(_, items)| items.iter().copied())
            .collect();
        items.sort_by_key(|it| entries[it.entry()].sort_key());

        let mut active: Option<usize> = None;
        let mut padded_lots: Vec<String> = Vec::new();
        let mut balance = Held::default();
        for item in items {
            let entry = &entries[item.entry()];
            match (item, &entry.kind) {
                (Item::Posting(_, j), Kind::Transaction { postings, .. }) => {
                    if let Err(raised) = balance.add(&postings[j]) {
                        return Err((entries, raised.0.into()));
                    }
                }
                (Item::Entry(i), Kind::Pad { account, .. }) => {
                    if account == padded {
                        active = Some(i);
                        padded_lots.clear();
                    }
                }
                (
                    Item::Entry(_),
                    Kind::Balance {
                        amount,
                        tolerance: tol,
                        ..
                    },
                ) => {
                    let (Maybe::Some(check), Maybe::Some(currency)) =
                        (&amount.number, &amount.currency)
                    else {
                        continue;
                    };
                    let have = match balance.currency_units(currency) {
                        Ok(n) => n,
                        Err(raised) => return Err((entries, raised.0.into())),
                    };
                    let diff = have - *check;
                    if diff.abs() > tolerance(*check, *tol, ctx.options)
                        && let Some(pad_index) = active
                        && !padded_lots.contains(currency)
                    {
                        for p in balance.lots.iter().filter(|p| p.currency == *currency) {
                            if p.cost.is_some() {
                                errors.push(error(
                                    ErrorKind::PadError,
                                    &entry.meta,
                                    "Attempt to pad an entry with cost for balance".into(),
                                ));
                            }
                        }
                        let missing = *check - have;
                        let pad_entry = &entries[pad_index];
                        new_entries
                            .entry(pad_index)
                            .or_default()
                            .push(padding(pad_entry, entry, *check, missing, currency));
                        if let Err(raised) =
                            balance.add_amount(Some(missing), &Maybe::Some(currency.clone()), None)
                        {
                            return Err((entries, raised.0.into()));
                        }
                    }
                    padded_lots.push(currency.clone());
                }
                _ => {}
            }
        }
    }

    let mut out = Vec::with_capacity(entries.len() + new_entries.len());
    for (i, entry) in entries.into_iter().enumerate() {
        let meta = matches!(entry.kind, Kind::Pad { .. }).then(|| entry.meta.clone());
        out.push(entry);
        if let Some(meta) = meta {
            match new_entries.remove(&i) {
                Some(list) => out.extend(list.into_iter().map(Arc::new)),
                None => errors.push(error(ErrorKind::PadError, &meta, "Unused Pad entry".into())),
            }
        }
    }
    Ok((out, errors))
}

/// The padding transaction for `missing` units, filed at the pad.
fn padding(
    pad: &Directive,
    balance: &Directive,
    check: Decimal,
    missing: Decimal,
    currency: &str,
) -> Directive {
    let Kind::Pad {
        account,
        source_account,
    } = &pad.kind
    else {
        unreachable!()
    };
    let narration = format!(
        "(Padding inserted for Balance of {} for difference {})",
        amount_str(check, currency),
        amount_str(missing, currency)
    );
    let posting = |account: &str, number: Decimal| Posting {
        account: account.to_owned(),
        units: Some(Amount::new(number, currency)),
        cost: None,
        price: None,
        flag: None,
        meta: Some(balance.meta.clone()),
        span: balance.span,
    };
    Directive {
        date: pad.date,
        meta: pad.meta.clone(),
        kind: Kind::Transaction {
            flag: 'P',
            payee: None,
            narration,
            tags: Default::default(),
            links: Default::default(),
            postings: vec![posting(account, missing), posting(source_account, -missing)],
        },
        span: pad.span,
    }
}
