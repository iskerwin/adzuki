//! The entry a document belongs to: the one that names it, or one its text fits.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use adzuki_core::data::{Directive, Kind, MetaValue};
use adzuki_core::{Date, path};

use crate::facts::{Facts, amount_key, plain};

/// Days an entry may be before the document's day, and after it: a payment is often booked later.
const BEFORE: i64 = 3;
const AFTER: i64 = 10;
/// The same, when the payee is named.
const FAR: i64 = 45;

/// The document that `name`, in the metadata of an entry in `file`, stands for, as Fava finds it: by its path from
/// there, or by its name alone among those of the entry's accounts. `documents` are `(account, whole path)`.
pub fn named<'a>(
    documents: &'a [(String, String)],
    name: &str,
    file: &str,
    accounts: &[&str],
) -> Option<&'a str> {
    let whole = path::normalize(&path::join(path::dirname(file), name));
    let found = documents.iter().find(|(account, filename)| {
        *filename == whole
            || (accounts.contains(&account.as_str()) && filename.rsplit('/').next() == Some(name))
    });
    found.map(|(_, filename)| filename.as_str())
}

/// The transactions that name each document in their metadata, or share a link with it, by their places in
/// `directives`.
pub fn linked(directives: &[Arc<Directive>]) -> HashMap<String, Vec<usize>> {
    let mut documents = Vec::new();
    let mut by_link: HashMap<&str, Vec<&str>> = HashMap::new();
    for d in directives {
        if let Kind::Document {
            account,
            filename,
            links,
            ..
        } = &d.kind
        {
            documents.push((account.to_string(), filename.to_string()));
            for l in links.iter() {
                by_link.entry(l).or_default().push(filename);
            }
        }
    }
    let mut out: HashMap<String, Vec<usize>> = HashMap::new();
    if documents.is_empty() {
        return out;
    }
    for (i, d) in directives.iter().enumerate() {
        let Kind::Transaction {
            postings, links, ..
        } = &d.kind
        else {
            continue;
        };
        let mut own: BTreeSet<&str> = BTreeSet::new();
        for l in links.iter() {
            own.extend(by_link.get(&**l).into_iter().flatten());
        }
        let accounts: Vec<&str> = postings.iter().map(|p| &*p.account).collect();
        let metas = std::iter::once(&d.meta).chain(postings.iter().filter_map(|p| p.meta.as_ref()));
        for (k, v) in metas.flat_map(|m| &m.entries) {
            if let (true, MetaValue::Str(s)) = (k.starts_with("document"), v) {
                own.extend(named(&documents, s, &d.meta.file, &accounts));
            }
        }
        for f in own {
            out.entry(f.to_owned()).or_default().push(i);
        }
    }
    out
}

/// The transactions, by their amounts.
pub struct Entries<'a> {
    directives: &'a [Arc<Directive>],
    by_amount: HashMap<String, Vec<usize>>,
    /// Those with a document already.
    taken: BTreeSet<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// Its place in the directives.
    pub entry: usize,
    pub score: u32,
}

impl<'a> Entries<'a> {
    pub fn new(directives: &'a [Arc<Directive>], linked: &HashMap<String, Vec<usize>>) -> Self {
        let mut by_amount: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, d) in directives.iter().enumerate() {
            let Kind::Transaction { postings, .. } = &d.kind else {
                continue;
            };
            let numbers = postings
                .iter()
                .filter_map(|p| p.units.as_ref()?.number.as_option());
            let keys: BTreeSet<String> = numbers.map(|n| amount_key(&n.to_fixed())).collect();
            for k in keys {
                by_amount.entry(k).or_default().push(i);
            }
        }
        Self {
            directives,
            by_amount,
            taken: linked.values().flatten().copied().collect(),
        }
    }

    /// The entries a document fits best, equally well when there are several; none when none fits. It has to have an
    /// amount of the entry, and a day near it or its payee. `account` and `dated` are the document's own.
    pub fn of(&self, f: &Facts, account: &str, dated: Option<Date>) -> Vec<Found> {
        let mut all: HashMap<usize, u32> = HashMap::new();
        let has_total = f.amounts.values().any(|t| *t);
        for (a, total) in &f.amounts {
            // an item's price, where the total is told
            let worth = if *total || !has_total { 4 } else { 1 };
            for i in self.by_amount.get(a).into_iter().flatten() {
                let w = all.entry(*i).or_default();
                *w = (*w).max(worth);
            }
        }
        let mut found: Vec<Found> = Vec::new();
        for (i, amount) in all {
            let d = &self.directives[i];
            let Kind::Transaction {
                payee,
                narration,
                postings,
                ..
            } = &d.kind
            else {
                continue;
            };
            let later = |day: &Date| d.date.ordinal() - day.ordinal();
            // what the text says of the day counts before what the file's name does
            let days: Vec<i64> = if f.days.is_empty() {
                dated.iter().map(later).collect()
            } else {
                f.days.iter().map(later).collect()
            };
            let near = |from: i64, to: i64| days.iter().filter(move |n| (from..=to).contains(*n));
            let day = match near(-BEFORE, AFTER).map(|n| n.abs()).min() {
                Some(0) => 4,
                Some(1..=3) => 3,
                Some(_) => 2,
                None => 0,
            };
            let title = payee.as_deref().unwrap_or("");
            let name = said(&f.words, title).max(said(&f.words, narration).min(2));
            if day == 0 && (name < 3 || near(-FAR, FAR).next().is_none()) {
                continue;
            }
            // an amount among many, near in time: nothing says it is this one
            if amount == 1 && name < 3 {
                continue;
            }
            let own = postings.iter().any(|p| *p.account == *account);
            let score = amount + day + name + u32::from(own);
            found.push(Found {
                entry: i,
                score: score.saturating_sub(if self.taken.contains(&i) { 3 } else { 0 }),
            });
        }
        let best = found.iter().map(|x| x.score).max().unwrap_or(0);
        found.retain(|x| x.score == best);
        found.sort_by_key(|x| x.entry);
        found
    }
}

/// How much of `title` the text says: 3 for the whole, 1 for a longer word of it.
fn said(words: &str, title: &str) -> u32 {
    let t = plain(title);
    if t.chars().count() < 2 {
        return 0;
    }
    if t.is_ascii() {
        // `ann` isn't in `channel`
        let whole = |w: &str| {
            words.match_indices(w).any(|(i, _)| {
                let edge = |c: Option<char>| c.is_none_or(|c| !c.is_ascii_alphanumeric());
                edge(words[..i].chars().next_back()) && edge(words[i + w.len()..].chars().next())
            })
        };
        if whole(&t) {
            return 3;
        }
        return u32::from(t.split(' ').any(|w| w.len() >= 5 && whole(w)));
    }
    if words.contains(&t) { 3 } else { 0 }
}
