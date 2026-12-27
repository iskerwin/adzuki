//! `adzuki import`: statements to entries, as beangulp 0.2.0 extracts them, with the entries the ledger already has
//! marked as duplicates. The result is a proposal, printed as `bean-extract` prints it (a duplicate commented out);
//! nothing is written until it is accepted.

pub mod camt;
pub mod config;
pub mod csv;
pub mod map;
pub mod ofx;
pub mod pdf;
pub mod qif;
pub mod reconcile;
pub mod rules;
pub mod run;
pub mod text;
pub mod transfers;
pub mod xlsx;

use std::collections::BTreeMap;
use std::sync::Arc;

use adzuki_core::data::{Directive, Kind};
use adzuki_core::{Date, Decimal};

pub use config::Config;

/// The entries of the statement at `path` (`bytes` its content), read as the importer's format reads it.
pub fn extract(i: &config::Importer, path: &str, bytes: &[u8]) -> Result<Vec<Directive>, String> {
    match i.format {
        config::Format::Csv | config::Format::Xlsx => csv::extract(i, path, bytes),
        config::Format::Ofx => ofx::extract(i, path, bytes),
        config::Format::Qif => qif::extract(i, path, bytes),
        config::Format::Camt053 => camt::extract(i, path, bytes),
        config::Format::Pdf => pdf::extract(i, path, bytes),
    }
}

/// One statement's entries, and for each a duplicate if one was found: an entry the ledger (or a statement before
/// it in this run) already has.
pub struct Extracted {
    pub path: String,
    pub account: String,
    pub entries: Vec<(Directive, Option<Arc<Directive>>)>,
}

/// The `(account, currency)` sums of an entry's postings, those booking filled in left out (beangulp's `amounts_map`).
fn amounts(d: &Directive) -> BTreeMap<(String, String), Decimal> {
    let mut out: BTreeMap<(String, String), Decimal> = BTreeMap::new();
    let Kind::Transaction { postings, .. } = &d.kind else {
        return out;
    };
    for p in postings {
        if p.meta
            .as_ref()
            .is_some_and(|m| m.get("__automatic__").is_some())
        {
            continue;
        }
        let Some(units) = &p.units else { continue };
        let (Some(n), Some(c)) = (units.number.as_option(), units.currency.as_option()) else {
            continue;
        };
        let sum = out
            .entry((p.account.clone(), c.clone()))
            .or_insert(Decimal::new(false, 0, 0));
        *sum = *sum + *n;
    }
    out
}

/// beangulp's `heuristic_comparator()`: two transactions are alike when, for some account and currency both have,
/// their sums are within 5% of each other (or both zero), and one's accounts are a subset of the other's.
pub fn alike(a: &Directive, b: &Directive) -> bool {
    let (Kind::Transaction { postings: pa, .. }, Kind::Transaction { postings: pb, .. }) =
        (&a.kind, &b.kind)
    else {
        return false;
    };
    let (ma, mb) = (amounts(a), amounts(b));
    let one = Decimal::new(false, 1, 0);
    let epsilon = Decimal::new(false, 5, -2);
    let mut found = false;
    for (key, n1) in &ma {
        let Some(n2) = mb.get(key) else { continue };
        if n1.is_zero() && n2.is_zero() {
            found = true;
            break;
        }
        if n2.is_zero() {
            return false;
        }
        let Ok(q) = n1.checked_div(*n2) else {
            return false;
        };
        let mut diff = q.abs();
        if diff.is_zero() {
            return false;
        }
        if diff.cmp_value(one).is_lt() {
            let Ok(inv) = one.checked_div(diff) else {
                return false;
            };
            diff = inv;
        }
        if (diff + -one).cmp_value(epsilon).is_lt() {
            found = true;
            break;
        }
    }
    if !found {
        return false;
    }
    let accounts = |ps: &[adzuki_core::data::Posting]| -> std::collections::BTreeSet<String> {
        ps.iter().map(|p| p.account.clone()).collect()
    };
    let (sa, sb) = (accounts(pa), accounts(pb));
    sa.is_subset(&sb) || sb.is_subset(&sa)
}

/// beangulp's extract command after each statement is read: statements ordered by their last date, account, first
/// date and path; each one's entries compared with the ledger's and the earlier statements' within two days either
/// side, a match marking it (the last match in date order).
pub fn deduplicate(
    mut statements: Vec<(String, String, Vec<Directive>)>,
    ledger: &[Arc<Directive>],
) -> Vec<Extracted> {
    let far = Date::new(9999, 1, 1).expect("a date");
    statements.sort_by(|(pa, aa, ea), (pb, ab, eb)| {
        let key = |e: &Vec<Directive>| {
            let (min, max) = csv::dates(e).unwrap_or((far, far));
            (max, min)
        };
        let ((maxa, mina), (maxb, minb)) = (key(ea), key(eb));
        (maxa, aa, mina, pa).cmp(&(maxb, ab, minb, pb))
    });
    let mut existing: Vec<Arc<Directive>> = ledger.to_vec();
    let mut out = Vec::new();
    for (path, account, entries) in statements {
        // `existing.sort(key=date)`, stably
        existing.sort_by_key(|e| e.date);
        let marked: Vec<(Directive, Option<Arc<Directive>>)> = entries
            .into_iter()
            .map(|e| {
                let lo =
                    existing.partition_point(|x| x.date.add_days(2).is_some_and(|d| d < e.date));
                let hi =
                    existing.partition_point(|x| e.date.add_days(2).is_none_or(|d| x.date <= d));
                let dup = existing[lo..hi.max(lo)]
                    .iter()
                    .rfind(|t| alike(&e, t))
                    .cloned();
                (e, dup)
            })
            .collect();
        existing.extend(marked.iter().map(|(e, _)| Arc::new(e.clone())));
        out.push(Extracted {
            path,
            account,
            entries: marked,
        });
    }
    out
}

/// The proposal, as `bean-extract` prints it: a header, a section per statement, each entry as Beancount's printer
/// writes it, a duplicate commented out under a line naming what it duplicates.
pub fn print(extracted: &[Extracted]) -> String {
    let mut out = String::new();
    if !extracted.is_empty() {
        out.push_str(";; -*- mode: beancount -*-\n\n");
    }
    for x in extracted {
        out.push_str(&format!("**** {}\n\n", x.path));
        for (e, dup) in &x.entries {
            let mut text = adzuki_edit::print::entry(e, false);
            if let Some(d) = dup {
                if std::mem::discriminant(&d.kind) == std::mem::discriminant(&e.kind)
                    && d.meta.line > 0
                {
                    out.push_str(&format!("; duplicate of {}:{}\n", d.meta.file, d.meta.line));
                }
                text = text
                    .split_inclusive('\n')
                    .map(|l| {
                        if adzuki_core::pystr::strip(l).is_empty() {
                            l.to_owned()
                        } else {
                            format!("; {l}")
                        }
                    })
                    .collect();
            }
            out.push_str(&text);
            out.push('\n');
        }
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use adzuki_core::data::{Amount, Directive, Kind, Meta, Posting};
    use adzuki_core::{Date, Decimal, FileId, Span};

    fn txn(postings: &[(&str, &str)]) -> Directive {
        let nowhere = Span::new(FileId(0), 0, 0);
        Directive {
            date: Date::new(2024, 1, 1).unwrap(),
            meta: Meta::new(Arc::from("x"), 1),
            kind: Kind::Transaction {
                flag: '*',
                payee: None,
                narration: String::new(),
                tags: Default::default(),
                links: Default::default(),
                postings: postings
                    .iter()
                    .map(|(a, n)| Posting {
                        account: (*a).to_owned(),
                        units: Some(Amount::new(Decimal::from_python_str(n).unwrap(), "EUR")),
                        cost: None,
                        price: None,
                        flag: None,
                        meta: None,
                        span: nowhere,
                    })
                    .collect(),
            },
            span: nowhere,
        }
    }

    #[test]
    fn alike_as_beangulp_compares() {
        // each expectation is beangulp 0.2.0's `heuristic_comparator()(a, b)`
        type Postings<'a> = &'a [(&'a str, &'a str)];
        let cases: [(Postings, Postings, bool); 8] = [
            (
                &[("A", "10"), ("B", "-10")],
                &[("A", "10"), ("C", "-10")],
                false,
            ),
            (&[("A", "10")], &[("A", "10.4"), ("X", "-10.4")], true),
            (&[("A", "10")], &[("A", "10.6"), ("X", "-10.6")], false),
            (&[("A", "0")], &[("A", "0"), ("X", "0")], true),
            (&[("A", "0")], &[("A", "5")], false),
            (
                &[("A", "10"), ("B", "-10")],
                &[("A", "30"), ("B", "-10.2")],
                true,
            ),
            (&[("A", "0"), ("B", "5")], &[("A", "3"), ("B", "5")], false),
            (&[("A", "-10")], &[("A", "10")], true),
        ];
        for (a, b, want) in cases {
            assert_eq!(super::alike(&txn(a), &txn(b)), want, "{a:?} {b:?}");
        }
    }
}
