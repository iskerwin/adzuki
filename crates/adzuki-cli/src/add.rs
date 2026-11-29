//! `adzuki add`: write a transaction where it belongs, after checking it with the engine.

use std::collections::HashMap;
use std::process::ExitCode;

use adzuki_core::{Date, Decimal, path};
use adzuki_edit::intent::{NewPosting, NewTxn, insert_dated, render};
use adzuki_edit::{Style, TextEdit, apply};
use adzuki_engine::{FsSource, Overlay, Stage, load, load_parsed};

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

fn date(s: &str) -> Option<Date> {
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

fn messages(errors: &[adzuki_core::data::Error]) -> HashMap<String, usize> {
    let mut m = HashMap::new();
    for e in errors {
        *m.entry(e.message.clone()).or_default() += 1;
    }
    m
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
fn today() -> Date {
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

    let dir = root.rsplit_once('/').map_or("", |(d, _)| d).to_owned();
    let target = match &a.file {
        Some(f) => path::normalize(&format!(
            "{dir}/{}",
            f.replace("{year}", &d.year.to_string())
        )),
        None => root.clone(),
    };
    let old = match std::fs::read_to_string(&target) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("{target}: {e}")),
    };
    let new = apply(&old, &[insert_dated(&old, d, &text)]);
    let mut writes = vec![(target.clone(), new.clone())];

    // a file the ledger doesn't read yet gets an include in the main file, unless a wildcard already reads it
    let mut overlay = Overlay::new(&FsSource);
    overlay.set(target.clone(), new);
    if !load_parsed(&root, &overlay)
        .files
        .iter()
        .any(|f| f.path == target)
    {
        let main = std::fs::read_to_string(&root).map_err(|e| format!("{root}: {e}"))?;
        let rel = target.strip_prefix(&format!("{dir}/")).unwrap_or(&target);
        let line = format!("include {}\n", adzuki_edit::intent::quoted(rel));
        let at = include_point(&main);
        let lead = if at > 0 && !main[..at].ends_with('\n') {
            "\n"
        } else {
            ""
        };
        let main = apply(&main, &[TextEdit::insert(at, format!("{lead}{line}"))]);
        overlay.set(root.clone(), main.clone());
        writes.push((root.clone(), main));
    }

    let before = messages(&load(&root, &FsSource, Stage::Full).errors);
    let after = load(&root, &overlay, Stage::Full);
    let mut seen = before;
    let added: Vec<_> = after
        .errors
        .iter()
        .filter(|e| match seen.get_mut(&e.message) {
            Some(n) if *n > 0 => {
                *n -= 1;
                false
            }
            _ => true,
        })
        .collect();
    for e in &added {
        eprintln!("{}:{}: {}", e.file, e.line, e.message);
    }
    if !added.is_empty() && !a.force {
        eprintln!(
            "add: not written; the transaction adds {} error(s) (--force writes it anyway)",
            added.len()
        );
        return Ok(ExitCode::FAILURE);
    }
    print!("{target}\n{text}");
    if !a.dry_run {
        for (p, t) in writes {
            if let Some((d, _)) = p.rsplit_once('/') {
                std::fs::create_dir_all(d).map_err(|e| format!("{d}: {e}"))?;
            }
            std::fs::write(&p, t).map_err(|e| format!("{p}: {e}"))?;
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// After the main file's last `include` line, or at its end.
fn include_point(main: &str) -> usize {
    let mut at = None;
    let mut pos = 0;
    for line in main.split_inclusive('\n') {
        pos += line.len();
        if line.starts_with("include ") {
            at = Some(pos);
        }
    }
    at.unwrap_or(main.len())
}
