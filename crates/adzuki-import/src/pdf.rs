//! A PDF statement's entries, read through a profile: the statement's text as poppler's `pdftotext -layout` lays it
//! out (columns kept apart by spaces, pages by a form feed), then each line matched against the profile's regular
//! expressions. Banks lay out their statements each their own way, so a profile is written per statement layout;
//! `tests/pdf` holds fictional ones, and real banks' profiles wait for real statements (docs/import.md).
//!
//! ```toml
//! [[importer]]
//! name = "card"
//! format = "pdf"
//! files = "card-*.pdf"
//! account = "Liabilities:Card"
//! currency = "CNY"
//! [importer.pdf]
//! row = '^(?P<date>\d{4}-\d{2}-\d{2})\s+(?P<narration>.+?)\s{2,}(?P<amount>-?[\d,]+\.\d{2})$'
//! date_format = "%Y-%m-%d"
//! negate = true                  # a card statement shows a charge as positive
//! closing = '^New balance\s+(?P<amount>-?[\d,]+\.\d{2})$'
//! statement_date = '^Statement date:\s+(?P<date>\S+)$'
//! ```
//!
//! - `row`: a transaction's line. Groups: `date` and `amount` (required), `narration`, `payee`. Each row is a
//!   one-posting entry on the importer's `account` in its `currency`, the amount negated when `negate` is set.
//! - `more` (optional): a line that continues the row above it (a description wrapped onto the next line), its
//!   `narration` group joined to the row's narration with a space. Only lines right after a row, or after another
//!   such line, continue it.
//! - `closing` (optional): the closing balance's line, its `amount` group (negated with `negate`) and optionally its
//!   `date`; the balance becomes an assertion the day after that date, else after the date `statement_date`'s line
//!   gives, else after the last row's date.
//! - Dates are read by `date_format` (strftime, `%Y-%m-%d` unless given); amounts with the importer's `decimal`
//!   mark (`.` unless given), the other mark a thousands separator, dropped.
//!
//! Lines are matched with trailing spaces removed. A file with no row and no closing balance is an error, since a
//! profile that matches nothing more likely fits another layout than an empty statement.

use std::sync::Arc;

use adzuki_core::data::{Amount, Directive, Kind, Meta, Posting};
use adzuki_core::{Date, Decimal, FileId, Span};
use regex::Regex;
use serde::Deserialize;

use crate::config::Importer;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub row: String,
    pub more: Option<String>,
    pub closing: Option<String>,
    pub statement_date: Option<String>,
    pub date_format: Option<String>,
    #[serde(default)]
    pub negate: bool,
}

fn nowhere() -> Span {
    Span::new(FileId(u32::MAX), 0, 0)
}

/// The profile's expressions, compiled; an error names the one that doesn't compile or lacks a group it needs.
struct Compiled {
    row: Regex,
    more: Option<Regex>,
    closing: Option<Regex>,
    statement_date: Option<Regex>,
}

pub fn compile_check(p: &Profile) -> Result<(), String> {
    compile(p).map(|_| ())
}

fn compile(p: &Profile) -> Result<Compiled, String> {
    let re = |name: &str, s: &str, needs: &[&str]| -> Result<Regex, String> {
        let r = Regex::new(s).map_err(|e| format!("`{name}`: {e}"))?;
        for g in needs {
            if !r.capture_names().flatten().any(|n| n == *g) {
                return Err(format!("`{name}` needs a group named {g}"));
            }
        }
        Ok(r)
    };
    Ok(Compiled {
        row: re("row", &p.row, &["date", "amount"])?,
        more: p
            .more
            .as_deref()
            .map(|s| re("more", s, &["narration"]))
            .transpose()?,
        closing: p
            .closing
            .as_deref()
            .map(|s| re("closing", s, &["amount"]))
            .transpose()?,
        statement_date: p
            .statement_date
            .as_deref()
            .map(|s| re("statement_date", s, &["date"]))
            .transpose()?,
    })
}

/// The statement's text as `pdftotext -layout -enc UTF-8` gives it, the PDF given on its standard input.
pub fn text(bytes: &[u8]) -> Result<String, String> {
    use std::io::Write;
    let mut child = std::process::Command::new("pdftotext")
        .args(["-layout", "-enc", "UTF-8", "-", "-"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("pdftotext (from poppler) is needed to read PDF statements: {e}"))?;
    let mut stdin = child.stdin.take().expect("a piped stdin");
    let input = bytes.to_vec();
    let writer = std::thread::spawn(move || stdin.write_all(&input));
    let out = child
        .wait_with_output()
        .map_err(|e| format!("pdftotext: {e}"))?;
    let _ = writer.join();
    if !out.status.success() {
        return Err(format!(
            "pdftotext couldn't read it: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    String::from_utf8(out.stdout).map_err(|e| format!("pdftotext gave text that isn't UTF-8: {e}"))
}

fn number(text: &str, decimal: char) -> Option<Decimal> {
    let thousands = if decimal == ',' { '.' } else { ',' };
    let t: String = text
        .chars()
        .filter(|&c| c != thousands && !c.is_whitespace())
        .map(|c| if c == decimal { '.' } else { c })
        .collect();
    Decimal::from_python_str(&t)
}

/// The entries of the PDF statement at `path` (`bytes` its content), read with the importer's profile.
pub fn extract(i: &Importer, path: &str, bytes: &[u8]) -> Result<Vec<Directive>, String> {
    let text = text(bytes)?;
    extract_text(i, path, &text)
}

/// The entries of a statement's laid-out text (what [`text`] gives).
pub fn extract_text(i: &Importer, path: &str, text: &str) -> Result<Vec<Directive>, String> {
    let profile = i
        .pdf
        .as_ref()
        .ok_or("a PDF importer needs a `pdf` profile")?;
    let c = compile(profile)?;
    let format = profile.date_format.as_deref().unwrap_or("%Y-%m-%d");
    let decimal = i.decimal.unwrap_or('.');
    let file: Arc<str> = Arc::from(path);
    let flag = i.flag.chars().next().unwrap_or('*');
    let sign = |n: Decimal| {
        if profile.negate && !n.is_zero() {
            -n
        } else {
            n
        }
    };
    let mut entries: Vec<Directive> = Vec::new();
    // whether the line before was a row or continued one, so the next may continue it
    let mut open = false;
    let mut statement_date = None;
    let mut closing: Option<(Decimal, Option<Date>, u32)> = None;
    for (n, raw) in text.lines().enumerate() {
        let line = n as u32 + 1;
        let l = raw.trim_start_matches('\u{c}').trim_end();
        let at = |what: String| format!("line {line}: {what}");
        let date_of = |s: &str| {
            adzuki_core::pytime::strptime(s.trim(), format)
                .ok_or_else(|| at(format!("not a date by {format}: {s:?}")))
        };
        let amount_of =
            |s: &str| number(s, decimal).ok_or_else(|| at(format!("not an amount: {s:?}")));
        if let Some(m) = c.row.captures(l) {
            let day = date_of(&m["date"])?;
            let amount = sign(amount_of(&m["amount"])?);
            let narration = m
                .name("narration")
                .map_or("", |x| x.as_str().trim())
                .to_owned();
            let payee = m.name("payee").map(|x| x.as_str().trim().to_owned());
            entries.push(Directive {
                date: day,
                meta: Meta::new(file.clone(), line),
                kind: Kind::Transaction {
                    flag,
                    payee,
                    narration,
                    tags: Default::default(),
                    links: Default::default(),
                    postings: vec![Posting {
                        account: i.account.clone(),
                        units: Some(Amount::new(amount, i.currency.clone())),
                        cost: None,
                        price: None,
                        flag: None,
                        meta: None,
                        span: nowhere(),
                    }],
                },
                span: nowhere(),
            });
            open = true;
            continue;
        }
        if open
            && let Some(m) = c.more.as_ref().and_then(|r| r.captures(l))
            && let Some(Kind::Transaction { narration, .. }) =
                entries.last_mut().map(|e| &mut e.kind)
        {
            let more = m["narration"].trim();
            if !more.is_empty() {
                if !narration.is_empty() {
                    narration.push(' ');
                }
                narration.push_str(more);
            }
            continue;
        }
        open = false;
        if let Some(m) = c.closing.as_ref().and_then(|r| r.captures(l)) {
            let day = m.name("date").map(|d| date_of(d.as_str())).transpose()?;
            closing = Some((sign(amount_of(&m["amount"])?), day, line));
        }
        if let Some(m) = c.statement_date.as_ref().and_then(|r| r.captures(l)) {
            statement_date = Some(date_of(&m["date"])?);
        }
    }
    if entries.is_empty() && closing.is_none() {
        return Err("the profile matched no row and no closing balance".into());
    }
    if let Some((n, day, line)) = closing {
        let last = day
            .or(statement_date)
            .or_else(|| entries.iter().map(|e| e.date).max())
            .ok_or("a closing balance with no date to put it on")?;
        let after = last.next_day().ok_or("no day after the statement's last")?;
        entries.push(Directive {
            date: after,
            meta: Meta::new(file.clone(), line),
            kind: Kind::Balance {
                account: i.account.clone(),
                amount: Amount::new(n, i.currency.clone()),
                tolerance: None,
                diff_amount: None,
            },
            span: nowhere(),
        });
    }
    let entries = entries
        .into_iter()
        .map(crate::csv::readable)
        .collect::<Result<Vec<_>, _>>()?;
    let mut entries = entries;
    entries.sort_by_key(Directive::sort_key);
    Ok(entries)
}
