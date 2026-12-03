//! Fetching the jobs' prices, as bean-price does: each source in turn until one answers, the price asked as at
//! 16:00 on the job's day in the local timezone, the answer dated by its time in the local timezone, `^` sources
//! turned around (1 / rate, to 28 digits).
//!
//! Sources: `yahoo` (its v8 chart API). bean-price asks it once per day, for the latest close in the five days before
//! that time; here a ticker's days are asked in one request over their whole range, and each day takes the same close
//! from it.

use std::collections::HashMap;
use std::path::PathBuf;

use adzuki_core::{Date, Decimal};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};

use crate::jobs::Job;

/// What a source answers: the price, when it was, and its currency if the source says.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Quote {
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

/// bean-price's cache: answers by source, symbol and day, kept for 30 minutes.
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

    fn key(module: &str, symbol: &str, date: Date) -> String {
        format!("{module}\t{symbol}\t{date}")
    }

    fn get(&self, module: &str, symbol: &str, date: Date) -> Option<&Quote> {
        let (created, q) = self.entries.get(&Self::key(module, symbol, date))?;
        (self.now - created <= EXPIRY_SECONDS).then_some(q)
    }

    fn put(&mut self, module: &str, symbol: &str, date: Date, q: Quote) {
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
    /// Where Yahoo's API is.
    pub yahoo_url: String,
    /// The timezone that dates the questions and the answers: the system's in bean-price.
    pub tz: TimeZone,
}

/// Yahoo Finance's API.
pub const YAHOO_URL: &str = "https://query1.finance.yahoo.com";

/// The jobs' prices, in the jobs' order (bean-price's own order is made by the caller), and an error for each job
/// no source answered.
pub fn fetch(jobs: &[Job], cache: &mut Cache, settings: &Settings) -> (Vec<Price>, Vec<String>) {
    let Settings {
        swap_inverted,
        yahoo_url,
        tz,
    } = settings;
    let mut yahoo = Yahoo::new(yahoo_url);
    // each ticker's days, to ask for at once
    let mut wanted: HashMap<(String, String), Vec<Date>> = HashMap::new();
    for j in jobs {
        for s in &j.sources {
            wanted
                .entry((s.module.clone(), s.symbol.clone()))
                .or_default()
                .push(j.date);
        }
    }
    let mut out = Vec::new();
    let mut errors = Vec::new();
    for j in jobs {
        let mut found = None;
        for s in &j.sources {
            let answer = match cache.get(&s.module, &s.symbol, j.date) {
                Some(q) => Ok(q.clone()),
                None => match s.module.as_str() {
                    "yahoo" => {
                        let days = &wanted[&(s.module.clone(), s.symbol.clone())];
                        yahoo.historical(&s.symbol, j.date, days, tz)
                    }
                    other => Err(format!("the price source {other} isn't supported")),
                },
            };
            match answer {
                Ok(q) => {
                    cache.put(&s.module, &s.symbol, j.date, q.clone());
                    found = Some((s, q));
                    break;
                }
                Err(e) => errors.push(format!("Error fetching {}: {e}", s.symbol)),
            }
        }
        let Some((s, q)) = found else {
            if !j.sources.is_empty() {
                errors.push(format!(
                    "Could not fetch for job: {} /{} @ {}",
                    j.base, j.quote, j.date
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
                match Decimal::from_literal("1").and_then(|one| one.checked_div(number).ok()) {
                    Some(n) => number = n,
                    None => {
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

/// A ticker's closes (seconds, the number's JSON text), sorted, and its currency.
type Series = (Vec<(i64, String)>, Option<String>);

/// Yahoo Finance's chart API: each ticker's daily closes over the range its jobs need, asked once.
struct Yahoo {
    base: String,
    agent: ureq::Agent,
    series: HashMap<String, Result<Series, String>>,
}

impl Yahoo {
    fn new(base: &str) -> Self {
        let base = base.trim_end_matches('/').to_owned();
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(std::time::Duration::from_secs(30)))
            .http_status_as_error(false)
            .build()
            .into();
        Self {
            base,
            agent,
            series: HashMap::new(),
        }
    }

    /// The close bean-price takes for `date`: of the closes in the five days before 16:00 that day, the last.
    fn historical(
        &mut self,
        ticker: &str,
        date: Date,
        days: &[Date],
        tz: &TimeZone,
    ) -> Result<Quote, String> {
        let time = query_time(date, tz).ok_or("no such time")?.as_second();
        if !self.series.contains_key(ticker) {
            let times: Vec<i64> = days
                .iter()
                .filter_map(|d| query_time(*d, tz))
                .map(|t| t.as_second())
                .collect();
            let (first, last) = (times.iter().min().copied(), times.iter().max().copied());
            let range = first.zip(last).ok_or("no days")?;
            let answer = self.chart(ticker, range.0 - 5 * 86_400, range.1);
            self.series.insert(ticker.to_owned(), answer);
        }
        let (series, currency) = self.series[ticker].as_ref().map_err(Clone::clone)?;
        // bean-price's window for this day alone
        let window: Vec<&(i64, String)> = series
            .iter()
            .filter(|(t, _)| (time - 5 * 86_400..time).contains(t))
            .collect();
        if window.is_empty() {
            return Err(format!(
                "Yahoo returned no data for ticker {ticker} before {date}"
            ));
        }
        let (t, price) = window[window.len() - 1];
        Ok(Quote {
            price: price.clone(),
            time: *t,
            currency: currency.clone(),
        })
    }

    /// The daily closes from `period1` to `period2` (seconds), sorted, and the currency.
    fn chart(&self, ticker: &str, period1: i64, period2: i64) -> Result<Series, String> {
        let url = format!("{}/v8/finance/chart/{ticker}", self.base);
        let mut response = self
            .agent
            .get(&url)
            .query("period1", period1.to_string())
            .query("period2", period2.to_string())
            .query("interval", "1d")
            .query("lang", "en-US")
            .query("corsDomain", "finance.yahoo.com")
            .query(".tsrc", "finance")
            .header(
                "User-Agent",
                "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko)",
            )
            .call()
            .map_err(|e| e.to_string())?;
        let status = response.status().as_u16();
        let body = response
            .body_mut()
            .read_to_string()
            .map_err(|e| e.to_string())?;
        parse_chart(status, &body)
    }
}

#[derive(Deserialize)]
struct Chart<'a> {
    #[serde(borrow)]
    chart: ChartContent<'a>,
}

#[derive(Deserialize)]
struct ChartContent<'a> {
    #[serde(borrow)]
    result: Option<Vec<ChartResult<'a>>>,
    error: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct ChartResult<'a> {
    meta: ChartMeta,
    timestamp: Option<Vec<i64>>,
    #[serde(borrow)]
    indicators: Option<Indicators<'a>>,
}

#[derive(Deserialize)]
struct ChartMeta {
    currency: Option<String>,
}

#[derive(Deserialize)]
struct Indicators<'a> {
    #[serde(borrow)]
    quote: Vec<QuoteSeries<'a>>,
}

#[derive(Deserialize)]
struct QuoteSeries<'a> {
    #[serde(borrow)]
    close: Vec<Option<&'a serde_json::value::RawValue>>,
}

/// A chart answer's closes (their JSON text, as bean-price reads them into `Decimal`) and currency.
fn parse_chart(status: u16, body: &str) -> Result<Series, String> {
    let chart: Chart =
        serde_json::from_str(body).map_err(|e| format!("Invalid response from Yahoo: {e}"))?;
    let c = chart.chart;
    if status != 200 {
        return Err(format!("Status {status}: {}", c.error.unwrap_or_default()));
    }
    if let Some(e) = c.error.filter(|e| !e.is_null()) {
        return Err(format!("Error fetching Yahoo data: {e}"));
    }
    let Some(r) = c.result.and_then(|r| r.into_iter().next()) else {
        return Err("No data returned from Yahoo, ensure that the symbol is correct".into());
    };
    let Some(times) = r.timestamp else {
        return Err("Yahoo returned no data".into());
    };
    let closes = r
        .indicators
        .and_then(|i| i.quote.into_iter().next())
        .map(|q| q.close)
        .unwrap_or_default();
    let mut series: Vec<(i64, String)> = times
        .into_iter()
        .zip(closes)
        .filter_map(|(t, c)| {
            c.filter(|c| c.get() != "null")
                .map(|c| (t, c.get().to_owned()))
        })
        .collect();
    series.sort();
    Ok((series, r.meta.currency))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chart_answer() {
        let body = r#"{"chart":{"result":[{"meta":{"currency":"USD","gmtoffset":-18000,"exchangeTimezoneName":"America/New_York"},
            "timestamp":[1704205800,1704292200,1704378600],"indicators":{"quote":[{"close":[185.63999938964844,null,181.91000366210938]}]}}],"error":null}}"#;
        let (s, c) = parse_chart(200, body).unwrap();
        assert_eq!(
            s,
            [
                (1704205800, "185.63999938964844".into()),
                (1704378600, "181.91000366210938".into())
            ]
        );
        assert_eq!(c.as_deref(), Some("USD"));
        let missing = r#"{"chart":{"result":null,"error":{"code":"Not Found","description":"No data found, symbol may be delisted"}}}"#;
        assert!(
            parse_chart(404, missing)
                .unwrap_err()
                .starts_with("Status 404")
        );
    }
}
