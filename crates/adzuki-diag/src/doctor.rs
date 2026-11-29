//! Explanations of a loaded ledger, for `adzuki doctor` and the editor: what an entry did to its accounts, which
//! entries are linked, which opens are missing.

use std::collections::{BTreeMap, BTreeSet};

use adzuki_core::data::{Directive, Kind, PostingCost};
use adzuki_core::inventory::Inventory;
use adzuki_engine::Parsed;

/// The entry of `file` (absolute) that covers line `line`: its index in the ledger's directives.
pub fn entry_at(ledger: &Parsed, file: &str, line: u32) -> Option<usize> {
    let f = ledger.files.iter().find(|f| f.path == file)?;
    let offset = if line <= 1 {
        0
    } else {
        f.text.match_indices('\n').nth(line as usize - 2)?.0 + 1
    };
    ledger.directives.iter().position(|d| {
        d.span.file == f.id && (d.span.start as usize) <= offset && offset <= d.span.end as usize
    })
}

/// One account's balance before and after an entry.
pub struct Change {
    pub account: String,
    pub before: String,
    pub after: String,
}

fn show(inv: &Inventory) -> String {
    if inv.is_empty() {
        return "0".into();
    }
    inv.iter()
        .map(|p| match &p.cost {
            Some(c) => {
                let mut cost = format!("{} {}", c.number, c.currency);
                if let Some(d) = c.date {
                    cost.push_str(&format!(", {d}"));
                }
                if let Some(l) = &c.label {
                    cost.push_str(&format!(", {}", adzuki_edit::intent::quoted(l)));
                }
                format!("{} {} {{{cost}}}", p.number, p.currency)
            }
            None => format!("{} {}", p.number, p.currency),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn accounts(d: &Directive) -> Vec<&str> {
    match &d.kind {
        Kind::Transaction { postings, .. } => postings.iter().map(|p| p.account.as_str()).collect(),
        Kind::Open { account, .. }
        | Kind::Close { account }
        | Kind::Balance { account, .. }
        | Kind::Note { account, .. } => vec![account],
        Kind::Pad {
            account,
            source_account,
        } => vec![account, source_account],
        Kind::Document { account, .. } => vec![account],
        _ => Vec::new(),
    }
}

/// The balances of every account entry `i` touches, before and after it (units, at cost where held at cost).
pub fn context(ledger: &Parsed, i: usize) -> Vec<Change> {
    let wanted: BTreeSet<&str> = accounts(&ledger.directives[i]).into_iter().collect();
    let mut inv: BTreeMap<&str, Inventory> = BTreeMap::new();
    let mut before = BTreeMap::new();
    for (j, d) in ledger.directives.iter().enumerate().take(i + 1) {
        if j == i {
            before = wanted
                .iter()
                .map(|a| (*a, inv.get(a).map(show).unwrap_or_else(|| "0".into())))
                .collect();
        }
        if let Kind::Transaction { postings, .. } = &d.kind {
            for p in postings
                .iter()
                .filter(|p| wanted.contains(p.account.as_str()))
            {
                let Some(u) = &p.units else { continue };
                let (adzuki_core::data::Maybe::Some(n), adzuki_core::data::Maybe::Some(c)) =
                    (&u.number, &u.currency)
                else {
                    continue;
                };
                let cost = match &p.cost {
                    Some(PostingCost::Cost(c)) => Some(c),
                    _ => None,
                };
                inv.entry(p.account.as_str()).or_default().add(*n, c, cost);
            }
        }
    }
    wanted
        .into_iter()
        .map(|a| Change {
            account: a.to_owned(),
            before: before.get(a).cloned().unwrap_or_default(),
            after: inv.get(a).map(show).unwrap_or_else(|| "0".into()),
        })
        .collect()
}

/// The entries sharing a link with entry `i`, itself included, in date order.
pub fn linked(ledger: &Parsed, i: usize) -> Vec<usize> {
    let links_of = |d: &Directive| match &d.kind {
        Kind::Transaction { links, .. } | Kind::Note { links, .. } => links.clone(),
        Kind::Document { links, .. } => links.clone(),
        _ => BTreeSet::new(),
    };
    let mine = links_of(&ledger.directives[i]);
    if mine.is_empty() {
        return vec![i];
    }
    (0..ledger.directives.len())
        .filter(|&j| j == i || !links_of(&ledger.directives[j]).is_disjoint(&mine))
        .collect()
}

/// The `open` directives the ledger lacks, one per account, dated at its first use.
pub fn missing_opens(ledger: &Parsed) -> Vec<String> {
    let opened: BTreeSet<&str> = ledger
        .directives
        .iter()
        .filter_map(|d| {
            if let Kind::Open { account, .. } = &d.kind {
                Some(account.as_str())
            } else {
                None
            }
        })
        .collect();
    let mut first: BTreeMap<&str, adzuki_core::Date> = BTreeMap::new();
    for d in &ledger.directives {
        for a in accounts(d) {
            if !opened.contains(a) {
                first.entry(a).or_insert(d.date);
            }
        }
    }
    let mut v: Vec<_> = first.into_iter().map(|(a, d)| (d, a)).collect();
    v.sort();
    v.into_iter()
        .map(|(d, a)| format!("{d} open {a}"))
        .collect()
}

/// How `region` sums postings: their units (lots merged), or their cost where held at cost.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Conversion {
    Units,
    Cost,
}

/// The transactions of a region of a file and what they add up to.
pub struct Region {
    /// Indexes into the ledger's directives, in date order.
    pub entries: Vec<usize>,
    /// Each account's total over them, by account name.
    pub balances: Vec<(String, String)>,
    /// The negated total of the income and expense accounts.
    pub net_income: String,
}

/// `bean-doctor region`: the transactions of `file` (absolute) whose line is in `first..=last`, and their totals.
pub fn region(
    ledger: &Parsed,
    file: &str,
    first: u32,
    last: u32,
    conversion: Conversion,
) -> Region {
    let entries: Vec<usize> = ledger
        .directives
        .iter()
        .enumerate()
        .filter(|(_, d)| {
            matches!(d.kind, Kind::Transaction { .. })
                && &*d.meta.file == file
                && (first..=last).contains(&d.meta.line)
        })
        .map(|(i, _)| i)
        .collect();
    let mut totals: BTreeMap<&str, Inventory> = BTreeMap::new();
    let roots = ledger.options.root_names();
    let mut income = Inventory::new();
    for &i in &entries {
        let Kind::Transaction { postings, .. } = &ledger.directives[i].kind else {
            continue;
        };
        for p in postings {
            let Some(u) = &p.units else { continue };
            let (adzuki_core::data::Maybe::Some(n), adzuki_core::data::Maybe::Some(c)) =
                (&u.number, &u.currency)
            else {
                continue;
            };
            let cost = match &p.cost {
                Some(PostingCost::Cost(c)) => Some(c),
                _ => None,
            };
            let add = |inv: &mut Inventory, sign: bool| {
                let n = if sign { -*n } else { *n };
                match (conversion, cost) {
                    (Conversion::Cost, Some(k)) => inv.add(n * k.number, &k.currency, None),
                    _ => inv.add(n, c, None),
                }
            };
            add(totals.entry(p.account.as_str()).or_default(), false);
            let root = p.account.split(':').next().unwrap_or("");
            if root == roots[3] || root == roots[4] {
                add(&mut income, true);
            }
        }
    }
    Region {
        entries,
        balances: totals
            .into_iter()
            .map(|(a, inv)| (a.to_owned(), show(&inv)))
            .collect(),
        net_income: show(&income),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use adzuki_engine::{Overlay, Stage, load};

    fn ledger(text: &str) -> Parsed {
        struct Nothing;
        impl adzuki_engine::FileSource for Nothing {
            fn read(&self, _: &str) -> Result<String, adzuki_engine::SourceError> {
                Err(adzuki_engine::SourceError::NotFound)
            }
            fn glob(&self, _: &str) -> Result<Vec<String>, adzuki_engine::SourceError> {
                Ok(Vec::new())
            }
            fn exists(&self, _: &str) -> bool {
                false
            }
            fn walk(
                &self,
                _: &str,
            ) -> Result<Vec<adzuki_engine::WalkDir>, adzuki_engine::SourceError> {
                Ok(Vec::new())
            }
        }
        let mut o = Overlay::new(Nothing);
        o.set("/l/main.bean", text);
        load("/l/main.bean", &o, Stage::Full)
    }

    const L: &str = "2024-01-01 open Assets:Cash\n2024-01-01 open Expenses:Food\n2024-01-01 open Assets:Stock\n\n2024-01-02 * \"a\" ^t1\n  Expenses:Food 10 CNY\n  Assets:Cash\n\n2024-01-03 * \"b\" ^t1\n  Expenses:Food 5 CNY\n  Assets:Cash\n\n2024-01-04 * \"c\"\n  Assets:Stock 2 AAPL {100 CNY}\n  Assets:Cash\n";

    #[test]
    fn balances_around_an_entry() {
        let l = ledger(L);
        let i = entry_at(&l, "/l/main.bean", 10).unwrap();
        let c = context(&l, i);
        let cash = c.iter().find(|c| c.account == "Assets:Cash").unwrap();
        assert_eq!(
            (cash.before.as_str(), cash.after.as_str()),
            ("-10 CNY", "-15 CNY")
        );
        let i = entry_at(&l, "/l/main.bean", 14).unwrap();
        let stock = context(&l, i)
            .into_iter()
            .find(|c| c.account == "Assets:Stock")
            .unwrap();
        assert_eq!(
            (stock.before.as_str(), stock.after.as_str()),
            ("0", "2 AAPL {100 CNY, 2024-01-04}")
        );
    }

    #[test]
    fn linked_entries_and_missing_opens() {
        let l = ledger(L);
        let i = entry_at(&l, "/l/main.bean", 5).unwrap();
        assert_eq!(linked(&l, i).len(), 2);
        let l = ledger(
            "2024-01-02 * \"a\"\n  Expenses:Food 1 CNY\n  Assets:Cash\n2024-01-01 balance Assets:Cash 0 CNY\n",
        );
        assert_eq!(
            missing_opens(&l),
            [
                "2024-01-01 open Assets:Cash",
                "2024-01-02 open Expenses:Food"
            ]
        );
    }

    #[test]
    fn region_totals() {
        let l = ledger(L);
        let r = region(&l, "/l/main.bean", 5, 12, Conversion::Units);
        assert_eq!(r.entries.len(), 2);
        assert_eq!(
            r.balances,
            [
                ("Assets:Cash".to_owned(), "-15 CNY".to_owned()),
                ("Expenses:Food".to_owned(), "15 CNY".to_owned())
            ]
        );
        assert_eq!(r.net_income, "-15 CNY");
        let r = region(&l, "/l/main.bean", 13, 15, Conversion::Cost);
        assert!(
            r.balances
                .contains(&("Assets:Stock".to_owned(), "200 CNY".to_owned())),
            "{:?}",
            r.balances
        );
    }
}
