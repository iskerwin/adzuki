//! A CSV statement's entries, as beangulp 0.2.0's `CSVImporter` (`beangulp.importers.csvbase`) extracts them: one
//! single-posting transaction per row, and for each currency with a balance column, the balance after the last row
//! (the day after it), sorted as `extract_from_file` sorts them.

use std::collections::BTreeSet;
use std::sync::Arc;

use adzuki_core::data::{Amount, Directive, Kind, Meta, Posting};
use adzuki_core::{Date, Decimal, FileId, Span};

use crate::config::{AmountColumn, Columns, Format, Importer, Name, Order, TextColumn};
use crate::map::looks_dated;
use crate::text::{decode, rows};
use adzuki_core::pystr::strip;

/// A synthesized entry has no place in a source file.
fn nowhere() -> Span {
    Span::new(FileId(u32::MAX), 0, 0)
}

/// Header names to column numbers: the stripped names, a later one winning.
type Names = std::collections::HashMap<String, usize>;

fn resolve(name: &Name, names: Option<&Names>) -> Result<usize, String> {
    match name {
        Name::Index(i) => Ok(*i),
        Name::Header(h) => {
            let names = names.ok_or_else(|| {
                format!("Column '{h}' cannot be found in file without column names")
            })?;
            names
                .get(h)
                .copied()
                .ok_or_else(|| format!("Cannot find column '{h}' in column names"))
        }
    }
}

fn cell(row: &[String], i: usize) -> Result<&str, String> {
    row.get(i)
        .map(String::as_str)
        .ok_or_else(|| format!("no column {i} in a row of {}", row.len()))
}

/// A text field's value: a column stripped (its default when the cell is empty), or columns joined.
fn text(c: &TextColumn, row: &[String], names: Option<&Names>) -> Result<String, String> {
    match c {
        TextColumn::Name(n) => Ok(strip(cell(row, resolve(n, names)?)?).to_owned()),
        TextColumn::One { column, default } => {
            let v = cell(row, resolve(column, names)?)?;
            match default {
                Some(d) if v.is_empty() && !d.is_empty() => Ok(d.clone()),
                _ => Ok(strip(v).to_owned()),
            }
        }
        TextColumn::Many { columns, sep } => {
            let mut parts = Vec::new();
            for n in columns {
                let v = cell(row, resolve(n, names)?)?;
                if !v.is_empty() {
                    parts.push(strip(v));
                }
            }
            Ok(parts.join(sep))
        }
    }
}

fn amount(c: &AmountColumn, row: &[String], names: Option<&Names>) -> Result<Decimal, String> {
    let mut v = cell(row, resolve(&c.column, names)?)?.to_owned();
    for (pattern, replacement) in &c.subs {
        let re = regex::Regex::new(pattern).map_err(|e| format!("{pattern}: {e}"))?;
        v = re.replace_all(&v, replacement.as_str()).into_owned();
    }
    Decimal::from_python_str(&v).ok_or_else(|| format!("Invalid number: {v:?}"))
}

/// `d`, if Beancount reads its text back as one entry. beangulp proposes whatever the cells hold; adzuki stops the
/// file at a cell (flag, tag, link, account, currency) that makes an entry that doesn't parse (deviation 29).
pub(crate) fn readable(d: Directive) -> Result<Directive, String> {
    let text = adzuki_edit::print::entry(&d, false);
    let parsed = adzuki_syntax::parse(FileId(0), "", &text);
    if parsed.errors.is_empty() && parsed.directives.len() == 1 {
        Ok(d)
    } else {
        Err(format!(
            "row {}: not an entry Beancount reads: {}",
            d.meta.line,
            text.trim_end()
        ))
    }
}

/// What a row moved; none when it moved nothing.
fn moved(c: &Columns, row: &[String], names: Option<&Names>) -> Result<Option<Decimal>, String> {
    let Some(a) = &c.amount else {
        let one = |a: &Option<AmountColumn>| match a {
            Some(a) if strip(cell(row, resolve(&a.column, names)?)?).is_empty() => Ok(None),
            Some(a) => amount(a, row, names).map(Some),
            None => Ok(None),
        };
        let (out, into) = (one(&c.out)?, one(&c.into)?);
        // the other column is often zero rather than empty
        let out = out.filter(|n| !n.is_zero() || into.is_none());
        return Ok(match (into, out) {
            (Some(i), Some(o)) => Some(i - o),
            (None, Some(o)) => Some(-o),
            (i, None) => i,
        });
    };
    let Some(d) = &c.direction else {
        return amount(a, row, names).map(Some);
    };
    let word = strip(cell(row, resolve(&d.column, names)?)?);
    let is = |all: &[String]| all.iter().any(|w| w == word);
    Ok(match (is(&d.out), is(&d.into)) {
        (true, _) => Some(-amount(a, row, names)?),
        (_, true) => Some(amount(a, row, names)?),
        _ => None,
    })
}

/// The entries of the statement at `path` (`bytes` its content). An error is beangulp's exception for the file.
pub fn extract(i: &Importer, path: &str, bytes: &[u8]) -> Result<Vec<Directive>, String> {
    let comment = |l: &str| !i.comments.is_empty() && l.starts_with(&i.comments);
    let table = if i.format == Format::Xlsx {
        let all = crate::xlsx::rows(bytes, i.sheet.as_deref())?.into_iter();
        let all = all.skip(i.skip_lines);
        all.filter(|r| !r.first().is_some_and(|c| comment(c)))
            .collect()
    } else {
        let decoded = decode(bytes, &i.encoding)?;
        let lines = decoded.split_inclusive('\n').skip(i.skip_lines);
        rows(lines.filter(|l| !comment(l)), i.delimiter, i.quote)
    };
    let mut table = table.into_iter();
    let names: Option<Names> = if i.header {
        let headers = table
            .next()
            .ok_or("The input file does not contain an header line")?;
        Some(
            headers
                .iter()
                .enumerate()
                .map(|(n, h)| (strip(h).to_owned(), n))
                .collect(),
        )
    } else {
        None
    };
    let names = names.as_ref();
    let c = i.columns.as_ref().ok_or("a CSV importer needs `columns`")?;
    let file: Arc<str> = Arc::from(path);
    // beangulp numbers rows from the first after the skipped lines and the header, counting no dropped comment
    let first = (i.skip_lines + usize::from(i.header) + 1) as u32;
    let mut entries = Vec::new();
    // per currency, in the order first met: each row's balance
    let mut balances: Vec<(String, Vec<Directive>)> = Vec::new();
    for (n, row) in table.enumerate() {
        if row.is_empty() {
            continue;
        }
        let line = first + n as u32;
        let date_at = resolve(&c.date.column, names)?;
        if i.skip_undated && !row.get(date_at).is_some_and(|d| looks_dated(d)) {
            continue;
        }
        let date_cell = cell(&row, date_at)?;
        let date =
            adzuki_core::pytime::strptime(strip(date_cell), &c.date.format).ok_or_else(|| {
                format!(
                    "time data {:?} does not match format {:?}",
                    strip(date_cell),
                    c.date.format
                )
            })?;
        let get = |f: &Option<TextColumn>| f.as_ref().map(|f| text(f, &row, names)).transpose();
        let tags: BTreeSet<String> = get(&c.tag)?.filter(|t| !t.is_empty()).into_iter().collect();
        let links: BTreeSet<String> = get(&c.link)?
            .filter(|t| !t.is_empty())
            .into_iter()
            .collect();
        let flag = get(&c.flag)?.unwrap_or_else(|| i.flag.clone());
        let mut flags = flag.chars();
        let (Some(flag), None) = (flags.next(), flags.next()) else {
            return Err(format!("not a flag: {flag:?}"));
        };
        let payee = get(&c.payee)?;
        let account = get(&c.account)?.unwrap_or_else(|| i.account.clone());
        let currency = get(&c.currency)?.unwrap_or_else(|| i.currency.clone());
        let narration = text(&c.narration, &row, names)?;
        let Some(number) = moved(c, &row, names)? else {
            continue;
        };
        let meta = Meta::new(file.clone(), line);
        let posting = Posting {
            account: account.clone(),
            units: Some(Amount::new(number, currency.clone())),
            cost: None,
            price: None,
            flag: None,
            // beangulp's posting has no metadata
            meta: None,
            span: nowhere(),
        };
        entries.push(readable(Directive {
            date,
            meta: meta.clone(),
            kind: Kind::Transaction {
                flag,
                payee,
                narration,
                tags,
                links,
                postings: vec![posting],
            },
            span: nowhere(),
        })?);
        if let Some(b) = &c.balance {
            let units = Amount::new(amount(b, &row, names)?, currency.clone());
            let day = date.next_day().ok_or("no day after the last")?;
            let balance = readable(Directive {
                date: day,
                meta: Meta::new(file.clone(), line),
                kind: Kind::Balance {
                    account,
                    amount: units,
                    tolerance: None,
                    diff_amount: None,
                },
                span: nowhere(),
            })?;
            match balances.iter_mut().find(|(c, _)| *c == currency) {
                Some((_, list)) => list.push(balance),
                None => balances.push((currency, vec![balance])),
            }
        }
    }
    let (Some(first), Some(last)) = (entries.first(), entries.last()) else {
        return Ok(Vec::new());
    };
    let order = i.order.unwrap_or(if first.date <= last.date {
        Order::Ascending
    } else {
        Order::Descending
    });
    if order == Order::Descending {
        entries.reverse();
    }
    for (_, mut list) in balances {
        let b = if order == Order::Ascending {
            list.pop()
        } else {
            (!list.is_empty()).then(|| list.remove(0))
        };
        entries.extend(b);
    }
    // `importer.sort`: by date, type and line, stably
    entries.sort_by_key(Directive::sort_key);
    Ok(entries)
}

/// The latest date in the statement (beangulp's `date`), for ordering statements.
pub fn dates(entries: &[Directive]) -> Option<(Date, Date)> {
    let min = entries.iter().map(|e| e.date).min()?;
    let max = entries.iter().map(|e| e.date).max()?;
    Some((min, max))
}
