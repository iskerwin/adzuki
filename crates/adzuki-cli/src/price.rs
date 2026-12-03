//! `adzuki price`: the prices a ledger's commodities need, from the sources their `price` metadata names, as
//! `bean-price --update` fetches them; printed, or merged into a prices file with `--write`.

use std::process::ExitCode;

use adzuki_core::{Date, Decimal};
use adzuki_engine::{FsSource, Stage, load};
use adzuki_price::{Cache, Options, Rate, Settings, Style, YAHOO_URL};

#[derive(clap::Args)]
pub struct Args {
    ledger: String,
    /// Fetch from the day after each commodity's latest price up to today (bean-price's `--update`). Required
    /// for now: prices at a single date come later.
    #[arg(long)]
    update: bool,
    /// The last day, excluded (default: today).
    #[arg(long)]
    date: Option<String>,
    /// `daily`, `weekday` or `weekly` (Fridays).
    #[arg(long, default_value = "weekday")]
    update_rate: String,
    /// Join held stretches separated by fewer than this many days.
    #[arg(long, default_value_t = 0)]
    update_compress: i64,
    /// Also commodities not held at cost (all declared ones, from their first use or `commodity` directive).
    #[arg(long)]
    inactive: bool,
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

pub fn run(a: Args) -> ExitCode {
    let below = match a.places_below.as_deref().map(|t| {
        t.split_once('=')
            .and_then(|(l, n)| Some((Decimal::from_python_str(l)?, n.parse().ok()?)))
    }) {
        None => None,
        Some(Some(b)) => Some(b),
        Some(None) => {
            eprintln!("adzuki price: --places-below takes LIMIT=N, as 10=4");
            return ExitCode::from(2);
        }
    };
    let style = Style {
        places: a.places,
        places_below: below,
        column: a.column,
    };
    if !a.update {
        eprintln!("adzuki price: only --update is supported for now");
        return ExitCode::from(2);
    }
    let rate = match a.update_rate.as_str() {
        "daily" => Rate::Daily,
        "weekday" => Rate::Weekday,
        "weekly" => Rate::Weekly,
        other => {
            eprintln!("adzuki price: no update rate {other} (daily, weekday or weekly)");
            return ExitCode::from(2);
        }
    };
    let last = match a.date.as_deref() {
        None => {
            let today = jiff::ZonedDateTime::now().date();
            Date::new(
                today.year().into(),
                today.month().into(),
                today.day().into(),
            )
        }
        Some(t) => date(t),
    };
    let Some(last) = last else {
        eprintln!("adzuki price: not a date: {}", a.date.unwrap_or_default());
        return ExitCode::from(2);
    };
    let ledger = load(&a.ledger, &FsSource, Stage::Full);
    if !ledger.unread.is_empty() {
        eprintln!(
            "adzuki price: {} files of the ledger weren't read",
            ledger.unread.len()
        );
        return ExitCode::FAILURE;
    }
    let options = Options {
        last,
        inactive: a.inactive,
        rate,
        compress: a.update_compress,
    };
    let (jobs, warnings) = adzuki_price::jobs(&ledger.directives, &options);
    for w in warnings {
        eprintln!("{w}");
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
            println!(
                "{:<32} @ {:10} [ {} ]",
                format!("{} /{}", j.base, j.quote),
                j.date,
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
    let (prices, errors) = adzuki_price::fetch(
        &jobs,
        &mut cache,
        &Settings {
            swap_inverted: a.swap_inverted,
            // the tests' mock
            yahoo_url: std::env::var("ADZUKI_YAHOO_URL").unwrap_or_else(|_| YAHOO_URL.to_owned()),
            tz: jiff::tz::TimeZone::system(),
        },
    );
    if let Err(e) = cache.save() {
        eprintln!("adzuki price: the cache wasn't saved: {e}");
    }
    for e in &errors {
        eprintln!("{e}");
    }
    let prices = adzuki_price::arrange(prices, &ledger.directives, a.clobber);
    match a.write {
        None => {
            for p in &prices {
                print!("{}", adzuki_price::render(p, &ledger.display));
            }
        }
        Some(path) => {
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            let (out, added) = adzuki_price::merge(&text, &prices, &ledger.display, &style);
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
