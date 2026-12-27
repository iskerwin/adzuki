//! `adzuki price`: prices from the sources a ledger's `price` metadata names, as bean-price 2.1.0 fetches them: on
//! one day or the latest (the default), or with `--update` every day since each commodity's last price; printed, or
//! merged into a prices file with `--write`.

use std::collections::HashMap;
use std::process::ExitCode;

use adzuki_core::display::DisplayPrecision;
use adzuki_core::{Date, Decimal};
use adzuki_engine::{FsSource, Stage, load};
use adzuki_price::{Cache, Job, Options, Rate, Settings, Style};

#[derive(clap::Args)]
pub struct Args {
    /// Ledgers, or with `-e`, price sources as `price` metadata writes them (`USD:yahoo/KITE`).
    #[arg(required = true)]
    sources: Vec<String>,
    /// The arguments are price sources, not ledgers.
    #[arg(short = 'e', long)]
    expressions: bool,
    /// Every day from each commodity's latest price up to the last day (excluded).
    #[arg(long)]
    update: bool,
    /// The day (default: the latest price; with `--update`, the last day, excluded, default today).
    #[arg(long)]
    date: Option<String>,
    /// With `--update`: `daily`, `weekday` or `weekly` (Fridays).
    #[arg(long, default_value = "weekday")]
    update_rate: String,
    /// With `--update`: join held stretches separated by fewer than this many days.
    #[arg(long, default_value_t = 0)]
    update_compress: i64,
    /// Also commodities not held (at cost, with `--update`).
    #[arg(long)]
    inactive: bool,
    /// Also commodities without `price` metadata, from Yahoo by their own name.
    #[arg(long)]
    undeclared: bool,
    /// `--inactive`, `--undeclared` and `--clobber`.
    #[arg(short = 'a', long)]
    all: bool,
    /// Keep a price even when the ledger already has one that day.
    #[arg(long)]
    clobber: bool,
    /// For a `^` source, swap the currencies instead of inverting the rate.
    #[arg(long)]
    swap_inverted: bool,
    /// List the jobs; fetch nothing.
    #[arg(long)]
    dry_run: bool,
    /// The cache file (default: in the temporary directory).
    #[arg(long)]
    cache: Option<std::path::PathBuf>,
    #[arg(long)]
    no_cache: bool,
    #[arg(long)]
    clear_cache: bool,
    /// Merge the prices into this file instead of printing them: no day and commodity twice, sorted, in the
    /// file's own style.
    #[arg(long)]
    write: Option<std::path::PathBuf>,
    /// With `--write`: decimals for a new line, rounded half up (default: the commodity's last line in the file).
    #[arg(long)]
    places: Option<usize>,
    /// With `--write`: `LIMIT=N`, N decimals instead for a number whose absolute value is below LIMIT.
    #[arg(long)]
    places_below: Option<String>,
    /// With `--write`: the column where a new line's number ends (default: the file's last price line's).
    #[arg(long)]
    column: Option<usize>,
}

fn date(text: &str) -> Option<Date> {
    let (y, m, d) = adzuki_syntax::parse_date(text)?;
    Date::new(y.into(), m.into(), d.into())
}

fn usage(message: &str) -> ExitCode {
    eprintln!("adzuki price: {message}");
    ExitCode::from(2)
}

pub fn run(mut a: Args) -> ExitCode {
    if a.all {
        (a.inactive, a.clobber, a.undeclared) = (true, true, true);
    }
    let below = match a.places_below.as_deref().map(|t| {
        t.split_once('=')
            .and_then(|(l, n)| Some((Decimal::from_python_str(l)?, n.parse().ok()?)))
    }) {
        None => None,
        Some(Some(b)) => Some(b),
        Some(None) => return usage("--places-below takes LIMIT=N, as 10=4"),
    };
    let style = Style {
        places: a.places,
        places_below: below,
        column: a.column,
    };
    let rate = match a.update_rate.as_str() {
        "daily" => Rate::Daily,
        "weekday" => Rate::Weekday,
        "weekly" => Rate::Weekly,
        other => {
            return usage(&format!(
                "no update rate {other} (daily, weekday or weekly)"
            ));
        }
    };
    let day = match a.date.as_deref() {
        None => None,
        Some(t) => match date(t) {
            Some(d) => Some(d),
            None => return usage(&format!("not a date: {t}")),
        },
    };

    let mut jobs: Vec<Job> = Vec::new();
    let mut directives = Vec::new();
    let mut display = None;
    if a.expressions {
        for spec in &a.sources {
            let map = match adzuki_price::spec::parse(spec) {
                Ok(m) => m,
                Err(_) => {
                    return usage(&format!(
                        "Invalid source \"{spec}\". Supported format is \"CCY:module/SYMBOL\""
                    ));
                }
            };
            for (quote, sources) in map {
                let base = sources[0].symbol.clone();
                jobs.push(Job {
                    base,
                    quote,
                    date: day,
                    sources,
                });
            }
        }
    } else {
        for path in &a.sources {
            let root = adzuki_core::path::normalize(&crate::absolute(path));
            let ledger = load(&root, &FsSource, Stage::Full);
            if !ledger.unread.is_empty() {
                eprintln!(
                    "adzuki price: {} files of {path} weren't read",
                    ledger.unread.len()
                );
                return ExitCode::FAILURE;
            }
            let (more, warnings) = if a.update {
                let last = day.unwrap_or_else(today);
                let options = Options {
                    last,
                    inactive: a.inactive,
                    rate,
                    compress: a.update_compress,
                    undeclared: a.undeclared,
                };
                adzuki_price::jobs(&ledger.directives, &options)
            } else {
                adzuki_price::jobs_at(&ledger.directives, day, a.inactive, a.undeclared)
            };
            for w in warnings {
                eprintln!("{w}");
            }
            jobs.extend(more);
            // the first ledger's precision prints them all, as in bean-price
            display.get_or_insert(ledger.display);
            directives.extend(ledger.directives);
        }
    }
    if a.dry_run {
        for j in &jobs {
            let sources: Vec<String> = j
                .sources
                .iter()
                .map(|s| {
                    format!(
                        "{}({}{})",
                        s.module,
                        if s.invert { "1/" } else { "" },
                        s.symbol
                    )
                })
                .collect();
            let when = j
                .date
                .map_or_else(|| "latest".to_owned(), |d| d.to_string());
            println!(
                "{:<32} @ {when:10} [ {} ]",
                format!("{} /{}", j.base, j.quote),
                sources.join(",")
            );
        }
        return ExitCode::SUCCESS;
    }
    let mut cache = if a.no_cache {
        Cache::none()
    } else {
        Cache::open(
            a.cache
                .unwrap_or_else(adzuki_price::fetch::default_cache_path),
            a.clear_cache,
        )
    };
    let settings = settings(a.swap_inverted);
    let (prices, errors) = adzuki_price::fetch(&jobs, &mut cache, &settings);
    if let Err(e) = cache.save() {
        eprintln!("adzuki price: the cache wasn't saved: {e}");
    }
    for e in &errors {
        eprintln!("{e}");
    }
    let prices = adzuki_price::arrange(prices, &directives, a.clobber, a.update);
    let display = display.unwrap_or_else(DisplayPrecision::default);
    match a.write {
        None => {
            for p in &prices {
                print!("{}", adzuki_price::render(p, &display));
            }
        }
        Some(path) => {
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            let (out, added) = adzuki_price::merge(&text, &prices, &display, &style);
            if !added.is_empty()
                && let Err(e) = std::fs::write(&path, out)
            {
                eprintln!("adzuki price: {}: {e}", path.display());
                return ExitCode::FAILURE;
            }
            for l in &added {
                println!("{l}");
            }
        }
    }
    ExitCode::SUCCESS
}

fn today() -> Date {
    let d = jiff::ZonedDateTime::now().date();
    Date::new(d.year().into(), d.month().into(), d.day().into()).expect("today is a date")
}

fn settings(swap_inverted: bool) -> Settings {
    let keys = ["ALPHAVANTAGE_API_KEY", "COINMARKETCAP_API_KEY"].into_iter();
    let keys = keys.filter_map(|k| Some((k.to_owned(), std::env::var(k).ok()?)));
    Settings {
        swap_inverted,
        // the tests' mock of every service
        mock: std::env::var("ADZUKI_PRICE_MOCK").ok(),
        tz: jiff::tz::TimeZone::system(),
        keys: keys.collect::<HashMap<_, _>>(),
    }
}

/// Where a pair's price is asked for: from the source its commodity declares, else from Yahoo.
fn job(declared: &[Job], (base, quote): &(String, String)) -> Option<Job> {
    let same = |j: &&Job| j.base == *base && j.quote == *quote;
    if let Some(j) = declared.iter().find(same) {
        return Some(j.clone());
    }
    let symbol = if CURRENCIES.contains(&&**base) {
        format!("{base}{quote}=X")
    } else {
        base.clone()
    };
    let map = adzuki_price::spec::parse(&format!("{quote}:yahoo/{symbol}")).ok()?;
    let (_, sources) = map.into_iter().next()?;
    Some(Job {
        base: base.clone(),
        quote: quote.clone(),
        date: None,
        sources,
    })
}

/// A pair's last year for Rava's prices page, each day's first, highest, lowest and last price.
pub fn candles(
    entries: &[std::sync::Arc<adzuki_core::data::Directive>],
    pair: &(String, String),
) -> Result<Vec<(String, [f64; 4])>, String> {
    let (declared, _) = adzuki_price::jobs_at(entries, None, true, false);
    let job = job(&declared, pair).ok_or_else(|| format!("Yahoo can't be asked for {}", pair.0))?;
    let http = adzuki_price::sources::Http::new(settings(false).mock);
    let days = adzuki_price::sources::candles(&http, &job.sources, jiff::Timestamp::now())?;
    let days = days.into_iter().map(|d| (d.date.to_string(), d.prices));
    Ok(days.collect())
}

/// The latest prices for Rava's prices page: from the source a commodity declares, else from Yahoo, a currency as the
/// pair (`EURUSD=X`) and anything else by its own name. Those of ten and more have four decimals, others six.
pub fn quotes(
    entries: &[std::sync::Arc<adzuki_core::data::Directive>],
    pairs: &[(String, String)],
) -> (Vec<adzuki_rava::Quote>, Vec<String>) {
    let (declared, _) = adzuki_price::jobs_at(entries, None, true, false);
    let jobs: Vec<Job> = pairs.iter().filter_map(|p| job(&declared, p)).collect();
    let (prices, errors) = adzuki_price::fetch(&jobs, &mut Cache::none(), &settings(false));
    let ten = Decimal::new(false, 10, 0);
    let found = prices.into_iter().filter_map(|p| {
        let places = if p.number < ten { -6 } else { -4 };
        let n = p.number.quantize(Decimal::new(false, 0, places)).ok()?;
        Some(adzuki_rava::Quote {
            price: n.normalize().to_fixed(),
            base: p.base,
            quote: p.quote,
            date: p.date,
        })
    });
    (found.collect(), errors)
}

/// Those Yahoo knows as currencies that a ledger is likely to hold.
const CURRENCIES: [&str; 24] = [
    "USD", "EUR", "GBP", "JPY", "CNY", "HKD", "MOP", "TWD", "KRW", "SGD", "AUD", "CAD", "NZD",
    "CHF", "SEK", "NOK", "DKK", "PLN", "CZK", "THB", "MYR", "PHP", "INR", "BRL",
];
