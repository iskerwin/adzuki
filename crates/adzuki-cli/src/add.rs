//! `adzuki add`: write a transaction where it belongs, after checking it with the engine.

use std::process::ExitCode;

use adzuki_core::{Date, Decimal, path};
use adzuki_edit::intent::{NewPosting, NewTxn, insert_dated, render};
use adzuki_edit::{Style, apply};
use adzuki_engine::write::{self, Write};

pub struct Args {
    pub ledger: String,
    /// None: today, in local time.
    pub date: Option<String>,
    pub payee: Option<String>,
    pub narration: String,
    pub flag: char,
    pub tags: Vec<String>,
    pub links: Vec<String>,
    pub postings: Vec<String>,
    /// Relative to the main file's folder; `{year}` is the transaction's year.
    pub file: Option<String>,
    pub dry_run: bool,
    pub force: bool,
    pub style: Style,
}

pub(crate) fn date(s: &str) -> Option<Date> {
    let (y, m, d) = adzuki_syntax::parse_date(s)?;
    Some(Date {
        year: u16::try_from(y).ok()?,
        month: u8::try_from(m).ok()?,
        day: u8::try_from(d).ok()?,
    })
}

/// `ACCOUNT [NUMBER CURRENCY [COST AND PRICE…]]`.
fn posting(s: &str) -> Result<NewPosting, String> {
    let mut words = s.split_whitespace();
    let account = words.next().ok_or("an empty posting")?.to_owned();
    let Some(number) = words.next() else {
        return Ok(NewPosting {
            account,
            ..Default::default()
        });
    };
    let (neg, digits) = number
        .strip_prefix('-')
        .map_or((false, number), |d| (true, d));
    let n = Decimal::from_literal(digits).ok_or_else(|| format!("not a number: {number}"))?;
    let currency = words
        .next()
        .ok_or_else(|| format!("no currency after {number}"))?
        .to_owned();
    Ok(NewPosting {
        account,
        units: Some((if neg { -n } else { n }, currency)),
        rest: words.collect::<Vec<_>>().join(" "),
        meta: Vec::new(),
    })
}

pub fn run(a: Args) -> ExitCode {
    match add(a) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("add: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Today's date where the user is.
pub(crate) fn today() -> Date {
    let d = jiff::ZonedDateTime::now().date();
    Date {
        year: d.year() as u16,
        month: d.month() as u8,
        day: d.day() as u8,
    }
}

fn add(a: Args) -> Result<ExitCode, String> {
    let root = path::normalize(&crate::absolute(&a.ledger));
    let d = match &a.date {
        Some(s) => date(s).ok_or_else(|| format!("not a date: {s}"))?,
        None => today(),
    };
    let txn = NewTxn {
        flag: a.flag,
        payee: a.payee,
        tags: a.tags,
        links: a.links,
        postings: a
            .postings
            .iter()
            .map(|p| posting(p))
            .collect::<Result<_, _>>()?,
        ..NewTxn::new(d, a.narration)
    };
    let text = render(&txn, a.style);

    let target = match &a.file {
        Some(f) => write::target(&root, &f.replace("{year}", &d.year.to_string())),
        None => root.clone(),
    };
    let old = write::read(&target)?;
    let was = old.as_deref().unwrap_or("");
    let now = apply(was, &[insert_dated(was, d, &text)]);
    let change = write::prepare(
        &root,
        vec![Write {
            path: target.clone(),
            was: old,
            now,
        }],
    )?;
    for e in &change.added {
        eprintln!("{}:{}: {}", e.file, e.line, e.message);
    }
    if !change.added.is_empty() && !a.force {
        eprintln!(
            "add: not written; the transaction adds {} error(s) (--force writes it anyway)",
            change.added.len()
        );
        return Ok(ExitCode::FAILURE);
    }
    print!("{target}\n{text}");
    if !a.dry_run {
        change.commit().map_err(|e| e.to_string())?;
    }
    Ok(ExitCode::SUCCESS)
}
