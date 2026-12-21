//! A QIF file's entries. No established reader serves as an oracle here, so each field the format defines is
//! handled as written below and covered by the fixtures in `tests/qif` (docs/import.md, M6b).
//!
//! The file is a list of sections, each opened by a `!` line:
//! - `!Type:Bank`, `!Type:Cash`, `!Type:CCard`, `!Type:Oth A`, `!Type:Oth L`: transactions, one per record, a record
//!   being lines of one-letter fields ended by `^`. They belong to the account the last `!Account` record named
//!   (its `N`), mapped by the importer's `accounts`, else to the importer's `account`.
//! - `!Account`: records naming accounts (`N` name; `T` type, `D` description, `L` limit, `$` and `/` balance are
//!   read past). After `!Option:AutoSwitch` such records form a list that names no current account, until
//!   `!Clear:AutoSwitch`.
//! - `!Type:Invst` (investments) is refused; `!Type:Cat`, `!Type:Class`, `!Type:Memorized`, `!Type:Prices` and
//!   `!Type:Security` are lists, read past.
//!
//! A transaction record:
//! - `D` the date, by the importer's `date_format` (strftime, default `%m/%d/%Y`), with Quicken's `'` before a
//!   two-digit year meaning 20xx (`1/ 2'24` is 2 January 2024 under the default) and spaces inside dropped;
//! - `T` the amount (`U` too, read only when `T` is missing), its decimal mark the importer's `decimal` (`.` unless
//!   given), the other mark a thousands separator, dropped;
//! - `P` the payee, `M` the narration; `N` the check or reference number, kept as the entry's `number` metadata;
//! - `C` the cleared status (`*`, `c`, `X`, `R`): read past, since Beancount's flag isn't one; the entry's flag is
//!   the importer's;
//! - `L` the category: `[Name]` is a transfer to the account named Name, through `accounts`; another name goes
//!   through `categories`; either way the account found becomes the other posting, its amount left to Beancount.
//!   A category with no account leaves the entry one posting, for a rule to complete;
//! - `S`, `E`, `$`, `%` a split: each `S` (a category, as `L`) with the `$` after it becomes a posting of the negated
//!   amount, `E` its memo (kept as the posting's `memo` metadata); `%` (a percentage Quicken shows) is read past. A
//!   split's category with no account stops the file, since its amount has nowhere to go. A record with splits
//!   ignores its `L`;
//! - `A` (address lines), `F` (reimbursable), `I`, `Q`, `Y`, `O` (investment fields in a bank record) are read past.
//!
//! An unknown field letter stops the file, as does a record with no `D` or no amount.

use std::sync::Arc;

use adzuki_core::data::{Amount, Directive, Kind, Meta, MetaValue, Posting};
use adzuki_core::{Date, Decimal, FileId, Span};

use crate::config::Importer;

fn nowhere() -> Span {
    Span::new(FileId(u32::MAX), 0, 0)
}

/// What the sections hold.
#[derive(PartialEq)]
enum Section {
    Transactions,
    Accounts,
    List,
}

/// A record's date: Quicken's `'` before a two-digit year made `/20`, spaces dropped, then read by `format`.
fn date(text: &str, format: &str) -> Option<Date> {
    let mut t: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    if let Some((head, year)) = t.split_once('\'') {
        let year = if year.len() == 2 {
            format!("20{year}")
        } else {
            year.to_owned()
        };
        t = format!("{head}/{year}");
    }
    adzuki_core::pytime::strptime(&t, format)
}

/// An amount: the thousands separator (the mark that isn't `decimal`) dropped, `decimal` read as the point.
fn number(text: &str, decimal: char) -> Option<Decimal> {
    let thousands = if decimal == ',' { '.' } else { ',' };
    let t: String = text
        .chars()
        .filter(|&c| c != thousands)
        .map(|c| if c == decimal { '.' } else { c })
        .collect();
    Decimal::from_python_str(&t)
}

/// The account of a category (`L` or `S`): `[Name]` through `accounts`, another name through `categories`. A
/// subcategory (`Food:Dining`) and a class (`/Class`) are part of the name.
fn category(i: &Importer, text: &str) -> Option<String> {
    match text.strip_prefix('[').and_then(|t| t.strip_suffix(']')) {
        Some(name) => i.accounts.get(name).cloned(),
        None => i.categories.get(text).cloned(),
    }
}

/// The entries of the QIF file at `path` (`bytes` its content). An error stops the file.
pub fn extract(i: &Importer, path: &str, bytes: &[u8]) -> Result<Vec<Directive>, String> {
    let text = crate::text::decode(bytes, &i.encoding)?;
    let format = i.date_format.as_deref().unwrap_or("%m/%d/%Y");
    let file: Arc<str> = Arc::from(path);
    let flag = i.flag.chars().next().unwrap_or('*');
    let mut section = None::<Section>;
    let mut autoswitch = false;
    let mut account = i.account.clone();
    let mut entries = Vec::new();
    // the record being read: its first line and its fields in order
    let mut start = 0u32;
    let mut fields: Vec<(char, String)> = Vec::new();
    for (n, raw) in text.lines().enumerate() {
        let line = n as u32 + 1;
        let l = raw.trim_end();
        if l.is_empty() {
            continue;
        }
        if let Some(header) = l.strip_prefix('!') {
            if !fields.is_empty() {
                return Err(format!("line {line}: a record not ended by ^ before {l}"));
            }
            let header = header.trim();
            match header {
                "Option:AutoSwitch" => autoswitch = true,
                "Clear:AutoSwitch" => autoswitch = false,
                "Account" => section = Some(Section::Accounts),
                _ => {
                    let kind = header
                        .strip_prefix("Type:")
                        .map(str::trim)
                        .ok_or_else(|| format!("line {line}: not a QIF header: {l}"))?;
                    section = Some(match kind.to_ascii_lowercase().as_str() {
                        "bank" | "cash" | "ccard" | "oth a" | "oth l" => Section::Transactions,
                        "invst" => {
                            return Err(format!("line {line}: investment records aren't read yet"));
                        }
                        "cat" | "class" | "memorized" | "prices" | "security" => Section::List,
                        _ => return Err(format!("line {line}: not a QIF section: {l}")),
                    });
                }
            }
            continue;
        }
        let Some(s) = &section else {
            return Err(format!("line {line}: a record before any ! header"));
        };
        if l == "^" {
            let record = std::mem::take(&mut fields);
            match s {
                Section::Accounts if !autoswitch => {
                    if let Some((_, name)) = record.iter().find(|(c, _)| *c == 'N') {
                        account = i.accounts.get(name.as_str()).unwrap_or(&i.account).clone();
                    }
                }
                Section::Transactions => {
                    entries.push(record_entry(
                        i, &file, start, &record, &account, format, flag,
                    )?);
                }
                _ => {}
            }
            continue;
        }
        if fields.is_empty() {
            start = line;
        }
        let mut chars = l.chars();
        let code = chars.next().expect("a line that isn't empty");
        fields.push((code, chars.as_str().to_owned()));
    }
    if !fields.is_empty() {
        return Err(format!("line {start}: the last record is not ended by ^"));
    }
    entries.sort_by_key(Directive::sort_key);
    Ok(entries)
}

fn record_entry(
    i: &Importer,
    file: &Arc<str>,
    start: u32,
    record: &[(char, String)],
    account: &str,
    format: &str,
    flag: char,
) -> Result<Directive, String> {
    let at = |what: String| format!("line {start}: {what}");
    let mut day = None;
    let (mut t, mut u) = (None, None);
    let (mut payee, mut memo, mut num, mut cat) = (None, String::new(), None, None);
    // splits: category, memo, amount
    let mut splits: Vec<(String, Option<String>, Option<Decimal>)> = Vec::new();
    for (code, value) in record {
        let v = value.trim();
        match code {
            'D' => {
                day = Some(
                    date(v, format).ok_or_else(|| at(format!("not a date by {format}: {v:?}")))?,
                )
            }
            'T' => {
                t = Some(
                    number(v, i.decimal.unwrap_or('.'))
                        .ok_or_else(|| at(format!("not a number: {v:?}")))?,
                )
            }
            'U' => {
                u = Some(
                    number(v, i.decimal.unwrap_or('.'))
                        .ok_or_else(|| at(format!("not a number: {v:?}")))?,
                )
            }
            'P' => payee = Some(v.to_owned()),
            'M' => memo = v.to_owned(),
            'N' => num = (!v.is_empty()).then(|| v.to_owned()),
            'L' => cat = (!v.is_empty()).then(|| v.to_owned()),
            'S' => splits.push((v.to_owned(), None, None)),
            'E' | '$' => {
                let last = splits
                    .last_mut()
                    .ok_or_else(|| at(format!("{code} before any S")))?;
                if *code == 'E' {
                    last.1 = Some(v.to_owned());
                } else {
                    last.2 = Some(
                        number(v, i.decimal.unwrap_or('.'))
                            .ok_or_else(|| at(format!("not a number: {v:?}")))?,
                    );
                }
            }
            'C' | 'A' | 'F' | '%' | 'I' | 'Q' | 'Y' | 'O' => {}
            other => return Err(at(format!("not a QIF field: {other}{value}"))),
        }
    }
    let day = day.ok_or_else(|| at("a record with no date (D)".into()))?;
    let n = t
        .or(u)
        .ok_or_else(|| at("a record with no amount (T)".into()))?;
    let posting = |account: String, units: Option<Amount>, memo: Option<&str>| Posting {
        account,
        units,
        cost: None,
        price: None,
        flag: None,
        meta: memo.filter(|m| !m.is_empty()).map(|m| {
            let mut meta = Meta::new(file.clone(), start);
            meta.insert("memo".into(), MetaValue::Str(m.to_owned()));
            meta
        }),
        span: nowhere(),
    };
    let mut postings = vec![posting(
        account.to_owned(),
        Some(Amount::new(n, i.currency.clone())),
        None,
    )];
    if splits.is_empty() {
        if let Some(other) = cat.as_deref().and_then(|c| category(i, c)) {
            postings.push(posting(other, None, None));
        }
    } else {
        for (c, m, amount) in &splits {
            let other = category(i, c)
                .ok_or_else(|| at(format!("a split's category has no account: {c:?}")))?;
            let a = amount.ok_or_else(|| at(format!("a split with no amount ($): {c:?}")))?;
            postings.push(posting(
                other,
                Some(Amount::new(-a, i.currency.clone())),
                m.as_deref(),
            ));
        }
    }
    let mut meta = Meta::new(file.clone(), start);
    if let Some(num) = num {
        meta.insert("number".into(), MetaValue::Str(num));
    }
    crate::csv::readable(Directive {
        date: day,
        meta,
        kind: Kind::Transaction {
            flag,
            payee,
            narration: memo,
            tags: Default::default(),
            links: Default::default(),
            postings,
        },
        span: nowhere(),
    })
}
