//! The price sources, each as bean-price 2.1.0's module of the same name asks its service and reads the answer.
//!
//! A source answers a historical question (a ticker as at a time) or the latest price, or says it can't (`None`,
//! where bean-price's module returns `None`: the next source is tried without an error). Not ported, as their
//! services no longer answer bean-price's requests (checked 2026-12-03): `iex`, `coincap`, `quandl`, `oanda`,
//! `eastmoneyfund`. See docs/import.md.

use std::collections::HashMap;
use std::sync::LazyLock;

use adzuki_core::Decimal;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use regex::Regex;
use serde_json::Value;
use serde_json::value::RawValue;

use crate::fetch::Quote;
use crate::spec::Source;

/// The sources adzuki has, by the name `price` metadata gives them.
pub const NAMES: [&str; 7] = [
    "yahoo",
    "coinbase",
    "ratesapi",
    "ecbrates",
    "tsp",
    "alphavantage",
    "coinmarketcap",
];

/// HTTP for the sources: each service at its real address, or every one under a mock's (`{mock}/{source}`).
pub struct Http {
    agent: ureq::Agent,
    mock: Option<String>,
}

/// A day's first, highest, lowest and last price.
#[derive(Clone, Debug, PartialEq)]
pub struct Candle {
    pub date: jiff::civil::Date,
    pub prices: [f64; 4],
}

/// The last year's days of the first of `sources` there is at Yahoo, the only one that has more than a day's last price.
pub fn candles(http: &Http, sources: &[Source], now: Timestamp) -> Result<Vec<Candle>, String> {
    let Some(s) = sources.iter().find(|s| s.module == "yahoo") else {
        return Err("Only Yahoo has the prices within a day".to_owned());
    };
    let now = now.as_second();
    let mut days = Yahoo::candles(http, &s.symbol, now - 366 * 86_400, now)?;
    if s.invert {
        days.retain(|d| d.prices.iter().all(|n| *n > 0.0));
        for d in &mut days {
            let [open, high, low, close] = d.prices.map(|n| 1.0 / n);
            // the highest is the lowest the other way round
            d.prices = [open, low, high, close];
        }
    }
    Ok(days)
}

/// A response: status and body.
type Response = (u16, String);

impl Http {
    pub fn new(mock: Option<String>) -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(std::time::Duration::from_secs(30)))
            .http_status_as_error(false)
            .build()
            .into();
        Self {
            agent,
            mock: mock.map(|m| m.trim_end_matches('/').to_owned()),
        }
    }

    fn url(&self, source: &str, real: &str, path: &str) -> String {
        match &self.mock {
            Some(m) => format!("{m}/{source}{path}"),
            None => format!("{real}{path}"),
        }
    }

    fn get(
        &self,
        url: &str,
        query: &[(&str, String)],
        headers: &[(&str, &str)],
    ) -> Result<Response, String> {
        let mut req = self.agent.get(url);
        for (k, v) in query {
            req = req.query(*k, v);
        }
        for (k, v) in headers {
            req = req.header(*k, *v);
        }
        let mut response = req.call().map_err(|e| e.to_string())?;
        let status = response.status().as_u16();
        let body = response
            .body_mut()
            .read_to_string()
            .map_err(|e| e.to_string())?;
        Ok((status, body))
    }
}

/// What a source was asked: a time (16:00 local on the job's day), or the latest price.
#[derive(Clone, Copy)]
pub enum Ask {
    At(Timestamp),
    Latest,
}

/// A source's answer: a quote, `None` where the module has no answer of that kind, or an error.
pub type Answer = Result<Option<Quote>, String>;

/// The context precision Python's `decimal` has on bean-price's fetching thread: `ecbrates` sets it and never puts it
/// back, so later divisions on that thread (an inverted rate) use it too.
pub struct Context {
    pub prec: u32,
}

/// The sources' state over a run.
pub struct Sources {
    http: Http,
    tz: TimeZone,
    yahoo: Yahoo,
    keys: HashMap<String, String>,
    pub context: Context,
}

impl Sources {
    /// `keys`: the API keys some services need, by bean-price's environment variable name.
    pub fn new(mock: Option<String>, keys: HashMap<String, String>, tz: TimeZone) -> Self {
        Self {
            http: Http::new(mock),
            tz,
            yahoo: Yahoo::default(),
            keys,
            context: Context {
                prec: adzuki_core::decimal::PRECISION,
            },
        }
    }

    /// Tells Yahoo every time its ticker will be asked at, so one request covers them.
    pub fn plan(&mut self, module: &str, symbol: &str, times: &[Timestamp]) {
        if module == "yahoo" {
            self.yahoo
                .wanted
                .entry(symbol.to_owned())
                .or_default()
                .extend(times.iter().map(|t| t.as_second()));
        }
    }

    pub fn ask(&mut self, module: &str, symbol: &str, ask: Ask) -> Answer {
        match module {
            "yahoo" => self.yahoo.ask(&self.http, symbol, ask),
            "coinbase" => coinbase(&self.http, symbol, ask),
            "ratesapi" => ratesapi(&self.http, symbol, ask),
            "ecbrates" => ecbrates(&self.http, symbol, ask, &mut self.context),
            "tsp" => tsp(&self.http, symbol, ask, &self.tz),
            "alphavantage" => {
                alphavantage(&self.http, symbol, ask, self.key("ALPHAVANTAGE_API_KEY")?)
            }
            "coinmarketcap" => {
                coinmarketcap(&self.http, symbol, ask, self.key("COINMARKETCAP_API_KEY")?)
            }
            other => Err(format!("No price source named {other}")),
        }
    }

    fn key(&self, name: &str) -> Result<&str, String> {
        self.keys
            .get(name)
            .map(String::as_str)
            .ok_or_else(|| format!("{name} isn't set"))
    }
}

fn utc_date(t: Timestamp) -> jiff::civil::Date {
    t.to_zoned_datetime(TimeZone::UTC).date()
}

/// Midnight UTC of a `YYYY-MM-DD` day (dateutil's `parse(day).replace(tzinfo=UTC)`).
fn utc_midnight(day: &str) -> Result<i64, String> {
    let d: jiff::civil::Date = day.parse().map_err(|_| format!("not a date: {day}"))?;
    Ok(d.at(0, 0, 0, 0)
        .to_zoned_datetime(TimeZone::UTC)
        .map_err(|e| e.to_string())?
        .timestamp()
        .as_second())
}

fn now() -> i64 {
    Timestamp::now().as_second()
}

/// `str(Decimal(str(x)))` for a JSON number `x` read as a Python float: the shortest text that reads back as the
/// same double, written as Python's `repr` writes it (`1.0`, `1e-05`, `1.5e+16`).
pub fn python_float(x: f64) -> Option<String> {
    if !x.is_finite() {
        return None;
    }
    // shortest round trip, as d.ddd…e±E
    let sci = format!("{:e}", x.abs());
    let (mantissa, exp) = sci.split_once('e')?;
    let exp: i32 = exp.parse().ok()?;
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let digits = digits.trim_end_matches('0');
    let digits = if digits.is_empty() { "0" } else { digits };
    let coef: u128 = digits.parse().ok()?;
    let n = digits.len() as i32;
    let neg = x.is_sign_negative() && x != 0.0;
    let d = if (-4..16).contains(&exp) {
        // fixed: at least one decimal
        let frac = (n - 1 - exp).max(1);
        let scale = frac - (n - 1 - exp);
        Decimal::new(neg, coef * 10u128.pow(scale as u32), -frac)
    } else {
        Decimal::new(neg, coef, exp - (n - 1))
    };
    Some(d.to_string())
}

fn json(body: &str) -> Result<Value, String> {
    serde_json::from_str(body).map_err(|e| format!("Invalid response: {e}"))
}

/// The JSON text at `path` (object keys, array indexes) in `text`, untouched: Yahoo's numbers are read as bean-price
/// reads them (`parse_float=Decimal`), digit for digit.
fn raw<'a>(text: &'a str, path: &[&str]) -> Option<&'a RawValue> {
    let mut at: &RawValue = serde_json::from_str(text).ok()?;
    for seg in path {
        at = match seg.parse::<usize>() {
            Ok(i) => *serde_json::from_str::<Vec<&RawValue>>(at.get())
                .ok()?
                .get(i)?,
            Err(_) => *serde_json::from_str::<HashMap<String, &RawValue>>(at.get())
                .ok()?
                .get(*seg)?,
        };
    }
    Some(at)
}

/// `str(x)` of a JSON number as Python's `json` reads it: an integer stays one, anything else is a float.
fn python_number(v: &RawValue) -> Option<String> {
    let t = number_text(v)?;
    if t.contains(['.', 'e', 'E']) {
        python_float(t.parse().ok()?)
    } else {
        Some(t)
    }
}

/// A JSON number's text, or `None` for anything else (`null`).
fn number_text(v: &RawValue) -> Option<String> {
    let t = v.get().trim();
    t.starts_with(|c: char| c == '-' || c.is_ascii_digit())
        .then(|| t.to_owned())
}

// --- yahoo

/// Yahoo Finance: the chart API for a time (each ticker's closes over all its times in one request), the quote API
/// for the latest price.
#[derive(Default)]
struct Yahoo {
    wanted: HashMap<String, Vec<i64>>,
    series: HashMap<String, Result<Series, String>>,
    crumb: Option<String>,
}

/// A ticker's closes (seconds, the number's JSON text), sorted, and its currency.
type Series = (Vec<(i64, String)>, Option<String>);

const YAHOO: &str = "https://query1.finance.yahoo.com";
const YAHOO_PARAMS: [(&str, &str); 3] = [
    ("lang", "en-US"),
    ("corsDomain", "finance.yahoo.com"),
    (".tsrc", "finance"),
];
const BROWSER: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/121.0.0.0 Safari/537.36";

impl Yahoo {
    fn ask(&mut self, http: &Http, ticker: &str, ask: Ask) -> Answer {
        let time = match ask {
            Ask::Latest => return self.latest(http, ticker).map(Some),
            Ask::At(t) => t.as_second(),
        };
        if !self.series.contains_key(ticker) {
            let mut times = self.wanted.get(ticker).cloned().unwrap_or_default();
            times.push(time);
            let (first, last) = (
                times.iter().min().copied().unwrap_or(time),
                times.iter().max().copied().unwrap_or(time),
            );
            let answer = Self::chart(http, ticker, first - 5 * 86_400, last);
            self.series.insert(ticker.to_owned(), answer);
        }
        let (series, currency) = self.series[ticker].as_ref().map_err(Clone::clone)?;
        // bean-price's window for this time alone: the last close in the five days before it
        let Some((t, price)) = series
            .iter()
            .rfind(|(t, _)| (time - 5 * 86_400..time).contains(t))
        else {
            return Err(format!(
                "Could not find price for {ticker} before {}",
                Timestamp::from_second(time).unwrap_or_default()
            ));
        };
        Ok(Some(Quote {
            price: price.clone(),
            time: *t,
            currency: currency.clone(),
        }))
    }

    /// A ticker's days from one time to another, by the exchange's own dates; one without all four prices is left out.
    fn candles(http: &Http, ticker: &str, from: i64, to: i64) -> Result<Vec<Candle>, String> {
        let url = http.url("yahoo", YAHOO, &format!("/v8/finance/chart/{ticker}"));
        let mut query = vec![
            ("period1", from.to_string()),
            ("period2", to.to_string()),
            ("interval", "1d".to_owned()),
        ];
        query.extend(YAHOO_PARAMS.map(|(k, v)| (k, v.to_owned())));
        let (status, body) = http.get(&url, &query, &[("User-Agent", BROWSER)])?;
        let r = Self::result(status, &body, "chart")?;
        let east = r.pointer("/meta/gmtoffset").and_then(Value::as_i64);
        let list = |path: &str| r.pointer(path).and_then(Value::as_array);
        let sides =
            ["open", "high", "low", "close"].map(|k| list(&format!("/indicators/quote/0/{k}")));
        let times = list("/timestamp");
        let mut days: Vec<Candle> = Vec::new();
        for (i, t) in times.into_iter().flatten().enumerate() {
            let of = |side: &Option<&Vec<Value>>| (*side)?.get(i)?.as_f64();
            let [Some(open), Some(high), Some(low), Some(close)] = sides.each_ref().map(of) else {
                continue;
            };
            let Some(t) = t.as_i64() else { continue };
            let Ok(t) = Timestamp::from_second(t + east.unwrap_or(0)) else {
                continue;
            };
            let day = Candle {
                date: utc_date(t),
                prices: [open, high, low, close],
            };
            // the day that goes on can come twice, the later as it stands
            match days.last_mut() {
                Some(last) if last.date == day.date => *last = day,
                _ => days.push(day),
            }
        }
        if days.is_empty() {
            return Err(format!("Yahoo returned no data for ticker {ticker}"));
        }
        Ok(days)
    }

    fn chart(http: &Http, ticker: &str, period1: i64, period2: i64) -> Result<Series, String> {
        let url = http.url("yahoo", YAHOO, &format!("/v8/finance/chart/{ticker}"));
        let mut query = vec![
            ("period1", period1.to_string()),
            ("period2", period2.to_string()),
            ("interval", "1d".to_owned()),
        ];
        query.extend(YAHOO_PARAMS.map(|(k, v)| (k, v.to_owned())));
        let (status, body) = http.get(&url, &query, &[("User-Agent", BROWSER)])?;
        let r = Self::result(status, &body, "chart")?;
        let Some(times) = r.get("timestamp").and_then(Value::as_array) else {
            return Err(format!("Yahoo returned no data for ticker {ticker}"));
        };
        let closes: Vec<&RawValue> = raw(
            &body,
            &["chart", "result", "0", "indicators", "quote", "0", "close"],
        )
        .and_then(|c| serde_json::from_str(c.get()).ok())
        .unwrap_or_default();
        let mut series: Vec<(i64, String)> = times
            .iter()
            .zip(closes)
            .filter_map(|(t, c)| Some((t.as_i64()?, number_text(c)?)))
            .collect();
        series.sort();
        let currency = r
            .pointer("/meta/currency")
            .and_then(Value::as_str)
            .map(str::to_owned);
        Ok((series, currency))
    }

    /// bean-price's `parse_response`: the first result, or the error Yahoo gave.
    fn result(status: u16, body: &str, key: &str) -> Result<Value, String> {
        let doc = json(body)?;
        let content = doc.get(key).cloned().unwrap_or(Value::Null);
        if status != 200 {
            return Err(format!(
                "Status {status}: {}",
                content.get("error").unwrap_or(&Value::Null)
            ));
        }
        if let Some(e) = content.get("error").filter(|e| !e.is_null()) {
            return Err(format!("Error fetching Yahoo data: {e}"));
        }
        match content.pointer("/result/0") {
            Some(r) => Ok(r.clone()),
            None => Err("No data returned from Yahoo, ensure that the symbol is correct".into()),
        }
    }

    fn latest(&mut self, http: &Http, ticker: &str) -> Result<Quote, String> {
        if self.crumb.is_none() {
            // the cookie the crumb is for
            let _ = http.get(
                &http.url("yahoo-cookie", "https://fc.yahoo.com", ""),
                &[],
                &[("User-Agent", BROWSER)],
            );
            let (_, crumb) = http.get(
                &http.url("yahoo", YAHOO, "/v1/test/getcrumb"),
                &[],
                &[("User-Agent", BROWSER)],
            )?;
            self.crumb = Some(crumb);
        }
        let mut query = vec![
            ("symbols", ticker.to_owned()),
            (
                "fields",
                "symbol,regularMarketPrice,regularMarketTime".to_owned(),
            ),
            ("exchange", "NYSE".to_owned()),
            ("crumb", self.crumb.clone().unwrap_or_default()),
        ];
        query.extend(YAHOO_PARAMS.map(|(k, v)| (k, v.to_owned())));
        let (status, body) = http.get(
            &http.url("yahoo", YAHOO, "/v7/finance/quote"),
            &query,
            &[("User-Agent", BROWSER)],
        )?;
        let r = Self::result(status, &body, "quoteResponse")
            .map_err(|e| format!("{e} (ticker: {ticker})"))?;
        let price = raw(
            &body,
            &["quoteResponse", "result", "0", "regularMarketPrice"],
        )
        .and_then(number_text);
        let (Some(price), Some(time)) = (price, r.get("regularMarketTime").and_then(Value::as_i64))
        else {
            return Err(format!("Invalid response from Yahoo: {r}"));
        };
        let currency = r
            .get("market")
            .and_then(Value::as_str)
            .and_then(|m| match m {
                "us_market" => Some("USD"),
                "ca_market" => Some("CAD"),
                "ch_market" => Some("CHF"),
                _ => None,
            });
        Ok(Quote {
            price,
            time,
            currency: currency.map(str::to_owned),
        })
    }
}

// --- coinbase

fn coinbase(http: &Http, ticker: &str, ask: Ask) -> Answer {
    let url = http.url(
        "coinbase",
        "https://api.coinbase.com",
        &format!("/v2/prices/{}/spot", ticker.to_lowercase()),
    );
    let query = match ask {
        Ask::At(t) => vec![("date", utc_date(t).to_string())],
        Ask::Latest => vec![],
    };
    let (status, body) = http.get(&url, &query, &[])?;
    if status != 200 {
        return Err(format!("Invalid response ({status}): {body}"));
    }
    let doc = json(&body)?;
    let price = doc
        .pointer("/data/amount")
        .and_then(Value::as_str)
        .ok_or("Invalid response: no amount")?;
    let currency = doc
        .pointer("/data/currency")
        .and_then(Value::as_str)
        .map(str::to_owned);
    // the time asked, or now
    let time = match ask {
        Ask::At(t) => t.as_second(),
        Ask::Latest => now(),
    };
    Ok(Some(Quote {
        price: price.to_owned(),
        time,
        currency,
    }))
}

// --- ratesapi (frankfurter.app)

static PAIR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\w+)-(\w+)$").unwrap());

fn pair(ticker: &str) -> Result<(String, String), String> {
    let m = PAIR
        .captures(ticker)
        .ok_or("Invalid ticker. Use \"BASE-SYMBOL\" format.")?;
    Ok((m[1].to_owned(), m[2].to_owned()))
}

fn ratesapi(http: &Http, ticker: &str, ask: Ask) -> Answer {
    let (base, symbol) = pair(ticker)?;
    let day = match ask {
        Ask::At(t) => utc_date(t).to_string(),
        Ask::Latest => "latest".to_owned(),
    };
    let url = http.url(
        "ratesapi",
        "https://api.frankfurter.app",
        &format!("/{day}"),
    );
    let (status, body) = http.get(&url, &[("base", base), ("symbol", symbol.clone())], &[])?;
    if status != 200 {
        return Err(format!("Invalid response ({status}): {body}"));
    }
    let doc = json(&body)?;
    let rate = raw(&body, &["rates", &symbol])
        .and_then(python_number)
        .ok_or("Invalid response: no rate")?;
    let date = doc
        .get("date")
        .and_then(Value::as_str)
        .ok_or("Invalid response: no date")?;
    Ok(Some(Quote {
        price: rate,
        time: utc_midnight(date)?,
        currency: Some(symbol),
    }))
}

// --- ecbrates

/// Euros in `currency` on the last day up to `day`, the day, and the precision bean-price gives that rate.
fn eur_in(
    http: &Http,
    currency: &str,
    day: Option<&str>,
) -> Result<Option<(Decimal, String, u32)>, String> {
    let url = http.url(
        "ecbrates",
        "https://data-api.ecb.europa.eu",
        &format!("/service/data/EXR/D.{currency}.EUR.SP00.A"),
    );
    let mut query = vec![
        ("format", "csvdata".to_owned()),
        ("detail", "full".to_owned()),
        ("lastNObservations", "1".to_owned()),
    ];
    if let Some(d) = day {
        query.push(("endPeriod", d.to_owned()));
    }
    let (status, body) = http.get(&url, &query, &[])?;
    if status != 200 {
        return Err(format!("Invalid response ({status}): {body}"));
    }
    let rows = csv(&body);
    let Some((header, first)) = rows
        .split_first()
        .and_then(|(h, rest)| Some((h, rest.first()?)))
    else {
        return Ok(None);
    };
    let field = |name: &str| {
        header
            .iter()
            .position(|h| h == name)
            .and_then(|i| first.get(i))
            .cloned()
    };
    let (Some(rate), Some(day), Some(decimals)) =
        (field("OBS_VALUE"), field("TIME_PERIOD"), field("DECIMALS"))
    else {
        return Err("Invalid response: missing columns".into());
    };
    let decimals: u32 = decimals
        .trim()
        .parse()
        .map_err(|_| format!("Invalid DECIMALS: {decimals}"))?;
    let int_digits = rate
        .split('.')
        .next()
        .unwrap_or("")
        .trim_start_matches('0')
        .len() as u32;
    let rate = Decimal::from_python_str(&rate).ok_or_else(|| format!("Invalid rate: {rate}"))?;
    Ok(Some((rate, day, decimals + int_digits)))
}

fn ecbrates(http: &Http, ticker: &str, ask: Ask, context: &mut Context) -> Answer {
    let (base, symbol) = pair(ticker)?;
    if base == symbol {
        return Err(format!(
            "Base currency {base} must be different than symbol currency {symbol}"
        ));
    }
    let day = match ask {
        Ask::At(t) => Some(utc_date(t).to_string()),
        Ask::Latest => None,
    };
    let one = |r: Option<(Decimal, String, u32)>| {
        r.map_or((None, None, None), |(a, b, c)| (Some(a), Some(b), Some(c)))
    };
    let full = Decimal::new(false, 1, 0);
    let ((to_base, base_day, base_prec), (to_symbol, symbol_day, symbol_prec)) = if base == "EUR" {
        let (r, d, p) = one(eur_in(http, &symbol, day.as_deref())?);
        ((Some(full), d.clone(), Some(28)), (r, d, p))
    } else if symbol == "EUR" {
        let (r, d, p) = one(eur_in(http, &base, day.as_deref())?);
        ((r, d.clone(), p), (Some(full), d, Some(28)))
    } else {
        (
            one(eur_in(http, &base, day.as_deref())?),
            one(eur_in(http, &symbol, day.as_deref())?),
        )
    };
    if base_day != symbol_day {
        return Err(format!(
            "Subrates for different dates: ({base}, {}) vs. ({symbol}, {})",
            base_day.as_deref().unwrap_or("None"),
            symbol_day.as_deref().unwrap_or("None")
        ));
    }
    let (Some(to_base), Some(to_symbol), Some(day)) = (to_base, to_symbol, base_day) else {
        return Err(format!(
            "At least one of the subrates returned None: (EUR{symbol}, EUR{base})"
        ));
    };
    context.prec = base_prec
        .unwrap_or(28)
        .min(symbol_prec.unwrap_or(28))
        .max(5);
    let price = to_symbol
        .checked_div_in(to_base, context.prec)
        .map_err(|e| format!("{e:?}"))?;
    Ok(Some(Quote {
        price: price.to_string(),
        time: utc_midnight(&day)?,
        currency: Some(symbol),
    }))
}

/// Rows of comma-separated values, with `"…"` quoting (`""` for a quote inside).
fn csv(text: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                field.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            ',' if !quoted => row.push(std::mem::take(&mut field)),
            '\r' if !quoted => {}
            '\n' if !quoted => {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
            }
            c => field.push(c),
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows
}

// --- tsp

const TSP_FUNDS: [&str; 15] = [
    "LInco", "L2025", "L2030", "L2035", "L2040", "L2045", "L2050", "L2055", "L2060", "L2065",
    "GFund", "FFund", "CFund", "SFund", "IFund",
];
const TSP_COLUMNS: [&str; 15] = [
    "L Income", "L 2025", "L 2030", "L 2035", "L 2040", "L 2045", "L 2050", "L 2055", "L 2060",
    "L 2065", "G Fund", "F Fund", "C Fund", "S Fund", "I Fund",
];

fn tsp(http: &Http, fund: &str, ask: Ask, tz: &TimeZone) -> Answer {
    // the days asked for: a time's in UTC; for the latest, bean-price's naive `now()`, so the local date
    let (t, zone) = match ask {
        Ask::At(t) => (t, TimeZone::UTC),
        Ask::Latest => (Timestamp::now(), tz.clone()),
    };
    let Some(index) = TSP_FUNDS.iter().position(|f| *f == fund) else {
        return Err(format!(
            "Invalid TSP Fund Name '{fund}'. Valid Funds are:\n\t{}",
            TSP_FUNDS.join("\n\t")
        ));
    };
    let day = |t: Timestamp| {
        t.to_zoned_datetime(zone.clone())
            .date()
            .strftime("%Y%m%d")
            .to_string()
    };
    let start = t
        .checked_sub(jiff::SignedDuration::from_hours(14 * 24))
        .map_err(|e| e.to_string())?;
    let url = http.url(
        "tsp",
        "https://secure.tsp.gov",
        "/components/CORS/getSharePricesRaw.html",
    );
    let query = [
        ("startdate", day(start)),
        ("enddate", day(t)),
        ("download", "0".to_owned()),
        ("Lfunds", "1".to_owned()),
        ("InvFunds", "1".to_owned()),
    ];
    let (status, body) = http.get(&url, &query, &[])?;
    if status != 200 {
        return Err(format!("Error from TSP Parsing Status {status}"));
    }
    let rows: Vec<Vec<String>> = body
        .lines()
        .map(|l| l.split(',').map(str::to_owned).collect())
        .collect();
    let Some((header, rows)) = rows.split_first() else {
        return Err("Invalid response from TSP: no rows".into());
    };
    let column = |name: &str| header.iter().position(|h| h.trim() == name);
    let (Some(date_col), Some(fund_col)) = (column("Date"), column(TSP_COLUMNS[index])) else {
        return Err("Invalid response from TSP: missing columns".into());
    };
    // the latest trading day, at 16:00 New York (UTC-4, as bean-price fixes it)
    let mut latest: Option<(i64, String)> = None;
    for r in rows {
        let Some(date) = r.get(date_col) else {
            continue;
        };
        let d = jiff::civil::Date::strptime("%b %d. %Y", date.trim())
            .map_err(|_| format!("Invalid TSP date: {date}"))?;
        let time = d
            .at(16, 0, 0, 0)
            .to_zoned_datetime(TimeZone::fixed(jiff::tz::offset(-4)))
            .map_err(|e| e.to_string())?;
        let time = time.timestamp().as_second();
        let price = r
            .get(fund_col)
            .map(|p| p.trim())
            .filter(|p| !p.is_empty())
            .unwrap_or("0")
            .to_owned();
        if latest.as_ref().is_none_or(|(t, _)| time > *t) {
            latest = Some((time, price));
        }
    }
    let (time, price) = latest.ok_or("Invalid response from TSP: no prices")?;
    Ok(Some(Quote {
        price,
        time,
        currency: Some("USD".into()),
    }))
}

// --- alphavantage (latest only)

static ALPHAVANTAGE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(price|fx):([^:]+):(\w+)$").unwrap());

fn alphavantage(http: &Http, ticker: &str, ask: Ask, key: &str) -> Answer {
    if let Ask::At(_) = ask {
        return Ok(None);
    }
    let m = ALPHAVANTAGE
        .captures(ticker)
        .ok_or("Invalid ticker. Use \"price:SYMBOL:BASE\" or \"fx:CCY:BASE\" format.")?;
    let (kind, symbol, base) = (&m[1], m[2].to_owned(), m[3].to_owned());
    let mut query = if kind == "price" {
        vec![("function", "GLOBAL_QUOTE".to_owned()), ("symbol", symbol)]
    } else {
        vec![
            ("function", "CURRENCY_EXCHANGE_RATE".to_owned()),
            ("from_currency", symbol),
            ("to_currency", base.clone()),
        ]
    };
    query.push(("apikey", key.to_owned()));
    let url = http.url("alphavantage", "https://www.alphavantage.co", "/query");
    let (mut status, mut body) = http.get(&url, &query, &[])?;
    if json(&body).is_ok_and(|d| d.get("Note").is_some()) {
        // the rate limit's notice: bean-price waits a minute and asks once more
        std::thread::sleep(std::time::Duration::from_secs(60));
        (status, body) = http.get(&url, &query, &[])?;
    }
    if status != 200 {
        return Err(format!("Invalid response ({status}): {body}"));
    }
    let doc = json(&body)?;
    if let Some(e) = doc.get("Error Message") {
        return Err(format!(
            "Invalid response: {}",
            e.as_str().unwrap_or_default()
        ));
    }
    let field = |group: &str, name: &str| {
        doc.get(group)
            .and_then(|g| g.get(name))
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    if kind == "price" {
        let (Some(price), Some(day)) = (
            field("Global Quote", "05. price"),
            field("Global Quote", "07. latest trading day"),
        ) else {
            return Err("Invalid response: no quote".into());
        };
        Ok(Some(Quote {
            price,
            time: utc_midnight(&day)?,
            currency: Some(base),
        }))
    } else {
        let group = "Realtime Currency Exchange Rate";
        let (Some(price), Some(when), Some(zone)) = (
            field(group, "5. Exchange Rate"),
            field(group, "6. Last Refreshed"),
            field(group, "7. Time Zone"),
        ) else {
            return Err("Invalid response: no rate".into());
        };
        let civil: jiff::civil::DateTime =
            when.parse().map_err(|_| format!("Invalid time: {when}"))?;
        let tz = TimeZone::get(&zone).map_err(|e| e.to_string())?;
        let time = civil
            .to_zoned_datetime(tz)
            .map_err(|e| e.to_string())?
            .timestamp()
            .as_second();
        Ok(Some(Quote {
            price,
            time,
            currency: Some(base),
        }))
    }
}

// --- coinmarketcap (latest only)

fn coinmarketcap(http: &Http, ticker: &str, ask: Ask, key: &str) -> Answer {
    if let Ask::At(_) = ask {
        return Ok(None);
    }
    let (symbol, base) = pair(ticker)?;
    let url = http.url(
        "coinmarketcap",
        "https://pro-api.coinmarketcap.com",
        "/v1/cryptocurrency/quotes/latest",
    );
    let (status, body) = http.get(
        &url,
        &[("symbol", symbol.clone()), ("convert", base.clone())],
        &[("X-CMC_PRO_API_KEY", key)],
    )?;
    if status != 200 {
        return Err(format!("Invalid response ({status}): {body}"));
    }
    let doc = json(&body)?;
    let code = doc
        .pointer("/status/error_code")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if code != 0 {
        let message = doc
            .pointer("/status/error_message")
            .and_then(Value::as_str)
            .unwrap_or_default();
        return Err(format!("Invalid response ({code}): {message}"));
    }
    let quote = doc
        .get("data")
        .and_then(|d| d.get(&symbol))
        .and_then(|d| d.get("quote"))
        .and_then(|q| q.get(&base));
    let (Some(price), Some(updated)) = (
        raw(&body, &["data", &symbol, "quote", &base, "price"]).and_then(python_number),
        quote
            .and_then(|q| q.get("last_updated"))
            .and_then(Value::as_str),
    ) else {
        return Err("Invalid response: no quote".into());
    };
    let time: Timestamp = updated
        .parse()
        .map_err(|_| format!("Invalid time: {updated}"))?;
    Ok(Some(Quote {
        price,
        time: time.as_second(),
        currency: Some(base),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floats_as_python_writes_them() {
        for (x, want) in [
            (1.0, "1.0"),
            (1.1, "1.1"),
            (0.0001, "0.0001"),
            (0.00001, "0.00001"),
            (1230.0, "1230.0"),
            (1.5e16, "1.5E+16"),
            (1e16, "1E+16"),
            (0.1 + 0.2, "0.30000000000000004"),
            (-2.5, "-2.5"),
        ] {
            // `str(Decimal(repr(x)))`
            assert_eq!(python_float(x).unwrap(), want, "{x}");
        }
    }

    #[test]
    fn csv_with_quotes() {
        assert_eq!(
            csv("A,B,C\r\n1,\"x, \"\"y\"\"\",3\r\n"),
            [vec!["A", "B", "C"], vec!["1", "x, \"y\"", "3"]]
        );
    }
}
