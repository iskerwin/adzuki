//! Fetching against a mock of Yahoo's chart API: fallback sources (with no cache, where bean-price would stop at the
//! first error), one request per ticker for all its days, a second run answered from the cache, inverted rates.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use adzuki_core::{Date, Decimal};
use adzuki_price::spec::Source;
use adzuki_price::{Cache, Job, Settings, fetch};
use jiff::tz::TimeZone;

/// A server answering every request, and the paths it was asked for.
fn mock() -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let asked = Arc::new(Mutex::new(Vec::new()));
    let log = asked.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut first = String::new();
            reader.read_line(&mut first).unwrap();
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap() > 2 {
                line.clear();
            }
            let path = first.split(' ').nth(1).unwrap_or_default().to_owned();
            log.lock().unwrap().push(path.clone());
            let (status, body) = if path.contains("/KITE?") {
                // Monday 2024-03-04 to Friday 2024-03-08, 14:30 UTC
                let times: Vec<String> = (0..5)
                    .map(|d| (1_709_562_600 + d * 86_400).to_string())
                    .collect();
                (
                    "200 OK",
                    format!(
                        r#"{{"chart":{{"result":[{{"meta":{{"currency":"USD"}},"timestamp":[{}],"indicators":{{"quote":[{{"close":[150.5,151,null,152.25,3]}}]}}}}],"error":null}}}}"#,
                        times.join(",")
                    ),
                )
            } else if path.contains("/DAYS?") {
                // 23:00 UTC is the next day in Shanghai; the second has no lowest price, the last comes twice
                (
                    "200 OK",
                    r#"{"chart":{"result":[{"meta":{"gmtoffset":28800},"timestamp":[1709506800,1709593200,1709679600,1709690000],
                        "indicators":{"quote":[{"open":[2,3,4,4],"high":[4,5,8,10],"low":[1,null,2,2],"close":[2.5,3,5,8]}]}}],"error":null}}"#
                        .to_owned(),
                )
            } else {
                (
                    "404 Not Found",
                    r#"{"chart":{"result":null,"error":{"code":"Not Found","description":"No data found"}}}"#
                        .to_owned(),
                )
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    (url, asked)
}

fn day(d: u8) -> Date {
    Date::new(2024, 3, d.into()).unwrap()
}

fn source(symbol: &str, invert: bool) -> Source {
    Source {
        module: "yahoo".into(),
        symbol: symbol.into(),
        invert,
    }
}

fn job(d: u8, sources: Vec<Source>) -> Job {
    Job {
        base: "KITE".into(),
        quote: "USD".into(),
        date: Some(day(d)),
        sources,
    }
}

fn settings(url: &str) -> Settings {
    Settings {
        swap_inverted: false,
        mock: Some(url.to_owned()),
        tz: TimeZone::UTC,
        keys: Default::default(),
    }
}

fn charts(asked: &Mutex<Vec<String>>) -> Vec<String> {
    asked
        .lock()
        .unwrap()
        .iter()
        .filter(|p| p.contains("/chart/"))
        .map(|p| p.split('?').next().unwrap().to_owned())
        .collect()
}

#[test]
fn a_failing_source_falls_back_to_the_next_without_a_cache() {
    let (url, asked) = mock();
    let jobs = [job(
        6,
        vec![source("MISSING", false), source("KITE", false)],
    )];
    let (prices, errors) = fetch(&jobs, &mut Cache::none(), &settings(&url));
    assert_eq!(prices.len(), 1);
    assert_eq!(prices[0].date, day(5));
    assert_eq!(prices[0].number.to_string(), "151");
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(
        errors[0].starts_with("Error fetching MISSING: Status 404"),
        "{errors:?}"
    );
    assert_eq!(
        charts(&asked),
        [
            "/yahoo/v8/finance/chart/MISSING",
            "/yahoo/v8/finance/chart/KITE"
        ]
    );
}

#[test]
fn a_ticker_is_asked_once_and_then_answered_from_the_cache() {
    let (url, asked) = mock();
    let jobs: Vec<Job> = (5..=9)
        .map(|d| job(d, vec![source("KITE", false)]))
        .collect();
    let path = std::env::temp_dir().join(format!("adzuki-price-test-{}.cache", std::process::id()));
    let mut cache = Cache::open(path.clone(), true);
    let (first, errors) = fetch(&jobs, &mut cache, &settings(&url));
    cache.save().unwrap();
    assert!(errors.is_empty(), "{errors:?}");
    // each day takes the last close before 16:00 that day; the 6th's is null, the 9th a Saturday
    let got: Vec<(Date, String)> = first
        .iter()
        .map(|p| (p.date, p.number.to_string()))
        .collect();
    let want = [(5, "151"), (5, "151"), (7, "152.25"), (8, "3"), (8, "3")];
    assert_eq!(got, want.map(|(d, n)| (day(d), n.to_owned())));
    assert_eq!(charts(&asked).len(), 1);

    let mut again = Cache::open(path.clone(), false);
    let (second, _) = fetch(&jobs, &mut again, &settings(&url));
    std::fs::remove_file(path).unwrap();
    assert_eq!(second, first);
    assert_eq!(charts(&asked).len(), 1, "the second run asked again");
}

#[test]
fn an_inverted_source_turns_the_rate_around() {
    let (url, _) = mock();
    let jobs = [job(9, vec![source("KITE", true)])];
    let (prices, _) = fetch(&jobs, &mut Cache::none(), &settings(&url));
    assert_eq!(
        prices[0].number,
        Decimal::from_literal("0.3333333333333333333333333333").unwrap()
    );
    let swapped = Settings {
        swap_inverted: true,
        ..settings(&url)
    };
    let (prices, _) = fetch(&jobs, &mut Cache::none(), &swapped);
    assert_eq!(
        (prices[0].base.as_str(), prices[0].quote.as_str()),
        ("USD", "KITE")
    );
    assert_eq!(prices[0].number.to_string(), "3");
}

#[test]
fn a_days_prices_are_by_the_exchanges_dates_and_turned_around() {
    let (url, _) = mock();
    let days = |s: &[Source]| {
        let http = adzuki_price::sources::Http::new(Some(url.clone()));
        let days = adzuki_price::sources::candles(&http, s, jiff::Timestamp::UNIX_EPOCH);
        days.map(|all| {
            let all = all.into_iter();
            all.map(|d| (d.date.to_string(), d.prices))
                .collect::<Vec<_>>()
        })
    };
    let at = |d: &str, p| (d.to_owned(), p);
    assert_eq!(
        days(&[source("DAYS", false)]).unwrap(),
        [
            at("2024-03-04", [2.0, 4.0, 1.0, 2.5]),
            at("2024-03-06", [4.0, 10.0, 2.0, 8.0])
        ]
    );
    assert_eq!(
        days(&[source("DAYS", true)]).unwrap()[1],
        at("2024-03-06", [0.25, 0.5, 0.1, 0.125])
    );
    assert!(days(&[source("NONE", false)]).is_err());
    let other = Source {
        module: "ecbrates".into(),
        ..source("USD-EUR", false)
    };
    assert!(days(&[other]).unwrap_err().contains("Yahoo"));
}
