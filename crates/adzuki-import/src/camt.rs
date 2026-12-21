//! An ISO 20022 camt.053 statement's entries (every version, 001.02 to 001.13: elements are matched by local name,
//! whatever the namespace). No established reader is a dependency of the oracle, so `oracle/camt_diff.py` reads the
//! same generated files with Python's own XML parser by the rules below, and fixtures in `tests/camt` hold real
//! layouts (docs/import.md, M6b).
//!
//! Each statement (`Stmt`) gives:
//! - for each booked entry (`Ntry` whose `Sts`, or `Sts/Cd`, is `BOOK`; pending and information-only entries are
//!   left out, as they aren't on the account yet), a one-posting transaction: the date the booking date (`BookgDt`'s
//!   `Dt`, or the date `DtTm` was written with), else the value date (`ValDt`); the amount `Amt` in its `Ccy`,
//!   negative when `CdtDbtInd` is `DBIT`; posted to the account the importer's `accounts` gives the statement's
//!   account (`Acct/Id/IBAN`, else `Acct/Id/Othr/Id`), else `account`. With one transaction detail (`TxDtls`), the
//!   payee is the other party (the creditor's `Nm` on a debit, the debtor's on a credit, directly or under `Pty`)
//!   and the narration its unstructured remittance (`RmtInf/Ustrd`, several joined by a space), else the entry's
//!   `AddtlNtryInf`, else the transaction's `AddtlTxInf`. With none or several (a batch), no payee and the narration
//!   `AddtlNtryInf`;
//! - for the closing booked balance (`Bal` of type `CLBD`), a balance assertion the day after its date, negative
//!   when `CdtDbtInd` is `DBIT`, as M6c dates one. Other balances (opening, available, interim) are left out.

use std::sync::Arc;

use adzuki_core::data::{Amount, Directive, Kind, Meta, Posting};
use adzuki_core::{Date, Decimal, FileId, Span};
use roxmltree::Node;

use crate::config::Importer;

fn nowhere() -> Span {
    Span::new(FileId(u32::MAX), 0, 0)
}

fn child<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    n.children()
        .find(|c| c.is_element() && c.tag_name().name() == name)
}

fn children<'a, 'i: 'a>(n: Node<'a, 'i>, name: &'a str) -> impl Iterator<Item = Node<'a, 'i>> + 'a {
    n.children()
        .filter(move |c| c.is_element() && c.tag_name().name() == name)
}

/// The element at a path of local names below `n`.
fn at<'a, 'i>(n: Node<'a, 'i>, path: &[&str]) -> Option<Node<'a, 'i>> {
    path.iter().try_fold(n, |n, name| child(n, name))
}

fn text<'a>(n: Node<'a, '_>, path: &[&str]) -> Option<&'a str> {
    at(n, path).and_then(|n| n.text()).map(str::trim)
}

/// A date written `YYYY-MM-DD`, alone or starting a date-time.
fn date(s: &str) -> Option<Date> {
    let d = s.get(..10)?;
    let b = d.as_bytes();
    if b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    Date::new(
        d[..4].parse().ok()?,
        d[5..7].parse().ok()?,
        d[8..].parse().ok()?,
    )
}

/// A date element (`BookgDt`, `ValDt`, a balance's `Dt`): its `Dt`, else its `DtTm`.
fn when(n: Node) -> Option<Date> {
    text(n, &["Dt"])
        .or_else(|| text(n, &["DtTm"]))
        .and_then(date)
}

/// An amount element with its `Ccy`, signed by the `CdtDbtInd` beside it.
fn signed(parent: Node, line: u32) -> Result<Amount, String> {
    let amt = child(parent, "Amt").ok_or_else(|| format!("line {line}: no Amt"))?;
    let value = amt.text().unwrap_or("").trim();
    let n = Decimal::from_python_str(value)
        .filter(|_| !value.is_empty())
        .ok_or_else(|| format!("line {line}: not an amount: {value:?}"))?;
    let ccy = amt
        .attribute("Ccy")
        .ok_or_else(|| format!("line {line}: an amount without Ccy"))?;
    let n = match text(parent, &["CdtDbtInd"]) {
        Some("CRDT") => n,
        // a zero debit stays 0, not -0
        Some("DBIT") if !n.is_zero() => -n,
        Some("DBIT") => n,
        other => {
            return Err(format!(
                "line {line}: CdtDbtInd is {other:?}, not CRDT or DBIT"
            ));
        }
    };
    Ok(Amount::new(n, ccy))
}

/// A party's name, directly (`Cdtr/Nm`, versions before 08) or under `Pty` (from 08).
fn party<'a>(n: Node<'a, '_>, role: &str) -> Option<&'a str> {
    let p = at(n, &["RltdPties", role])?;
    text(p, &["Nm"]).or_else(|| text(p, &["Pty", "Nm"]))
}

/// The entries of the camt.053 file at `path` (`bytes` its content). An error stops the file.
pub fn extract(i: &Importer, path: &str, bytes: &[u8]) -> Result<Vec<Directive>, String> {
    let xml = std::str::from_utf8(bytes).map_err(|e| format!("not UTF-8: {e}"))?;
    let doc = roxmltree::Document::parse(xml).map_err(|e| e.to_string())?;
    let line = |n: Node| doc.text_pos_at(n.range().start).row;
    let file: Arc<str> = Arc::from(path);
    let root = doc.root_element();
    let body = child(root, "BkToCstmrStmt")
        .ok_or("not a camt.053 statement: no BkToCstmrStmt under the root")?;
    let flag = i.flag.chars().next().unwrap_or('*');
    let mut entries = Vec::new();
    for stmt in children(body, "Stmt") {
        let id = text(stmt, &["Acct", "Id", "IBAN"])
            .or_else(|| text(stmt, &["Acct", "Id", "Othr", "Id"]))
            .ok_or_else(|| format!("line {}: a statement without its account's Id", line(stmt)))?;
        let account = i.accounts.get(id).unwrap_or(&i.account).clone();
        for ntry in children(stmt, "Ntry") {
            let l = line(ntry);
            let status = text(ntry, &["Sts", "Cd"]).or_else(|| text(ntry, &["Sts"]));
            if status != Some("BOOK") {
                continue;
            }
            let units = signed(ntry, l)?;
            let day = child(ntry, "BookgDt")
                .and_then(when)
                .or_else(|| child(ntry, "ValDt").and_then(when))
                .ok_or_else(|| format!("line {l}: an entry without a booking or value date"))?;
            let details: Vec<Node> = children(ntry, "NtryDtls")
                .flat_map(|d| children(d, "TxDtls").collect::<Vec<_>>())
                .collect();
            let addtl = text(ntry, &["AddtlNtryInf"]);
            let (payee, narration) = match details.as_slice() {
                [tx] => {
                    let other = if text(ntry, &["CdtDbtInd"]) == Some("DBIT") {
                        "Cdtr"
                    } else {
                        "Dbtr"
                    };
                    let ustrd: Vec<&str> = child(*tx, "RmtInf")
                        .map(|r| {
                            children(r, "Ustrd")
                                .filter_map(|u| u.text())
                                .map(str::trim)
                                .collect()
                        })
                        .unwrap_or_default();
                    let narration = if ustrd.is_empty() {
                        addtl
                            .or_else(|| text(*tx, &["AddtlTxInf"]))
                            .unwrap_or("")
                            .to_owned()
                    } else {
                        ustrd.join(" ")
                    };
                    (party(*tx, other).map(str::to_owned), narration)
                }
                _ => (None, addtl.unwrap_or("").to_owned()),
            };
            entries.push(crate::csv::readable(Directive {
                date: day,
                meta: Meta::new(file.clone(), l),
                kind: Kind::Transaction {
                    flag,
                    payee,
                    narration,
                    tags: Default::default(),
                    links: Default::default(),
                    postings: vec![Posting {
                        account: account.clone(),
                        units: Some(units),
                        cost: None,
                        price: None,
                        flag: None,
                        meta: None,
                        span: nowhere(),
                    }],
                },
                span: nowhere(),
            })?);
        }
        for bal in children(stmt, "Bal") {
            if text(bal, &["Tp", "CdOrPrtry", "Cd"]) != Some("CLBD") {
                continue;
            }
            let l = line(bal);
            let amount = signed(bal, l)?;
            let day = child(bal, "Dt")
                .and_then(when)
                .and_then(|d| d.next_day())
                .ok_or_else(|| format!("line {l}: a balance without a date"))?;
            entries.push(crate::csv::readable(Directive {
                date: day,
                meta: Meta::new(file.clone(), l),
                kind: Kind::Balance {
                    account: account.clone(),
                    amount,
                    tolerance: None,
                    diff_amount: None,
                },
                span: nowhere(),
            })?);
        }
    }
    entries.sort_by_key(Directive::sort_key);
    Ok(entries)
}
