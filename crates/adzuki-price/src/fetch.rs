//! Fetching the jobs' prices, as bean-price does: each source in turn until one answers, a dated job asked as at
//! 16:00 on its day in the local timezone, the answer dated by its time in the local timezone, `^` sources turned
//! around (1 / rate, in the decimal context the run has reached: see [`crate::sources::Context`]).

use std::collections::HashMap;
use std::path::PathBuf;

use adzuki_core::{Date, Decimal};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};

use crate::jobs::Job;
use crate::sources::{Ask, Sources};

/// What a source answers: the price, when it was, and its currency if the source says.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Quote {
    /// The number as Python's `str` of bean-price's `Decimal` would write it.
    pub price: String,
    /// Seconds since the epoch.
    pub time: i64,
    pub currency: Option<String>,
}

/// A fetched price, as the `price` directive bean-price prints.
#[derive(Clone, Debug, PartialEq)]
pub struct Price {
    pub date: Date,
    pub base: String,
    pub number: Decimal,
    pub quote: String,
}

/// bean-price's cache: answers by source, symbol and day (or latest), kept for 30 minutes; failures aren't kept.
pub struct Cache {
    path: Option<PathBuf>,
    entries: HashMap<String, (i64, Quote)>,
    now: i64,
}

pub const EXPIRY_SECONDS: i64 = 30 * 60;

impl Cache {
    /// No cache: every answer is fetched.
    pub fn none() -> Self {
        Self {
            path: None,
            entries: HashMap::new(),
            now: Timestamp::now().as_second(),
        }
    }

    /// The cache in `path`, emptied first if `clear`.
    pub fn open(path: PathBuf, clear: bool) -> Self {
        let entries = if clear {
            HashMap::new()
        } else {
            std::fs::read(&path)
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or_default()
        };
        Self {
            path: Some(path),
            entries,
            now: Timestamp::now().as_second(),
        }
    }

    fn key(module: &str, symbol: &str, date: Option<Date>) -> String {
        let day = date.map_or_else(|| "latest".to_owned(), |d| d.to_string());
        format!("{module}\t{symbol}\t{day}")
    }

    fn get(&self, module: &str, symbol: &str, date: Option<Date>) -> Option<&Quote> {
        let (created, q) = self.entries.get(&Self::key(module, symbol, date))?;
        (self.now - created <= EXPIRY_SECONDS).then_some(q)
    }

    fn put(&mut self, module: &str, symbol: &str, date: Option<Date>, q: Quote) {
        if self.path.is_some() {
            self.entries
                .insert(Self::key(module, symbol, date), (self.now, q));
        }
    }

    pub fn save(&self) -> std::io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let now = self.now;
        let live: HashMap<_, _> = self
            .entries
            .iter()
            .filter(|(_, (c, _))| now - c <= EXPIRY_SECONDS)
            .collect();
        std::fs::write(
            path,
            serde_json::to_vec(&live).map_err(std::io::Error::other)?,
        )
    }
}

/// Where bean-price keeps its cache: the temporary directory.
pub fn default_cache_path() -> PathBuf {
    std::env::temp_dir().join("adzuki-price.cache")
}

/// 16:00 on `date` in `tz`.
fn query_time(date: Date, tz: &TimeZone) -> Option<Timestamp> {
    let civil =
        jiff::civil::date(date.year as i16, date.month as i8, date.day as i8).at(16, 0, 0, 0);
    civil
        .to_zoned_datetime(tz.clone())
        .ok()
        .map(|z| z.timestamp())
}

fn local_date(seconds: i64, tz: &TimeZone) -> Option<Date> {
    let d = Timestamp::from_second(seconds)
        .ok()?
        .to_zoned_datetime(tz.clone())
        .date();
    Date::new(d.year().into(), d.month().into(), d.day().into())
}

/// How to fetch.
pub struct Settings {
    /// For a `^` source, swap the currencies instead of turning the rate around.
    pub swap_inverted: bool,
    /// Every service under this address (`{mock}/{source}`) instead of its own: the tests' mock.
    pub mock: Option<String>,
    /// The timezone that dates the questions and the answers: the system's in bean-price.
    pub tz: TimeZone,
    /// API keys, by bean-price's environment variable names (`ALPHAVANTAGE_API_KEY`, `COINMARKETCAP_API_KEY`).
    pub keys: HashMap<String, String>,
}

/// The jobs' prices, in the jobs' order (bean-price's own order is made by the caller), and the errors: each source
/// that failed, each job none answered.
pub fn fetch(jobs: &[Job], cache: &mut Cache, settings: &Settings) -> (Vec<Price>, Vec<String>) {
    let Settings {
        swap_inverted,
        mock,
        tz,
        keys,
    } = settings;
    let mut sources = Sources::new(mock.clone(), keys.clone(), tz.clone());
    // each ticker's times, so a source can ask for them at once
    let mut times: HashMap<(&str, &str), Vec<Timestamp>> = HashMap::new();
    for j in jobs {
        if let Some(t) = j.date.and_then(|d| query_time(d, tz)) {
            for s in &j.sources {
                times.entry((&s.module, &s.symbol)).or_default().push(t);
            }
        }
    }
    for ((module, symbol), t) in &times {
        sources.plan(module, symbol, t);
    }
    let mut out = Vec::new();
    let mut errors = Vec::new();
    for j in jobs {
        let ask = match j.date {
            Some(d) => match query_time(d, tz) {
                Some(t) => Ask::At(t),
                None => continue,
            },
            None => Ask::Latest,
        };
        let mut found = None;
        for s in &j.sources {
            let answer = match cache.get(&s.module, &s.symbol, j.date) {
                Some(q) => Ok(Some(q.clone())),
                None => sources.ask(&s.module, &s.symbol, ask),
            };
            match answer {
                Ok(Some(q)) => {
                    cache.put(&s.module, &s.symbol, j.date, q.clone());
                    found = Some((s, q));
                    break;
                }
                Ok(None) => {}
                Err(e) => errors.push(format!("Error fetching {}: {e}", s.symbol)),
            }
        }
        let Some((s, q)) = found else {
            if !j.sources.is_empty() {
                let day = j
                    .date
                    .map_or_else(|| "latest".to_owned(), |d| d.to_string());
                errors.push(format!(
                    "Could not fetch for job: {} /{} @ {day}",
                    j.base, j.quote
                ));
            }
            continue;
        };
        let Some(mut number) = Decimal::from_python_str(&q.price) else {
            errors.push(format!("Invalid price from {}: {}", s.module, q.price));
            continue;
        };
        let (mut base, mut quote) = (j.base.clone(), j.quote.clone());
        if s.invert {
            if *swap_inverted {
                std::mem::swap(&mut base, &mut quote);
            } else {
                match Decimal::new(false, 1, 0).checked_div_in(number, sources.context.prec) {
                    Ok(n) => number = n,
                    Err(_) => {
                        errors.push(format!(
                            "Could not invert the price of {}: {}",
                            s.symbol, q.price
                        ));
                        continue;
                    }
                }
            }
        }
        let Some(date) = local_date(q.time, tz) else {
            continue;
        };
        out.push(Price {
            date,
            base,
            number,
            quote,
        });
    }
    (out, errors)
}
