//! Jobs where adzuki departs from bean-price on purpose, or where a first version departed by mistake.

use adzuki_core::Date;
use adzuki_engine::{FsSource, Stage, load};
use adzuki_price::{Options, Rate, jobs, jobs_at};

fn ledger(text: &str) -> Vec<std::sync::Arc<adzuki_core::data::Directive>> {
    let dir = std::env::temp_dir().join(format!(
        "adzuki-price-jobs-{}-{}",
        std::process::id(),
        text.len()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("main.beancount");
    std::fs::write(&path, text).unwrap();
    let l = load(path.to_str().unwrap(), &FsSource, Stage::Full);
    assert!(l.errors.is_empty(), "{:?}", l.errors);
    l.directives
}

fn day(m: i64, d: i64) -> Date {
    Date::new(2024, m, d).unwrap()
}

const HELD: &str = r#"
2024-01-01 open Assets:Broker
2024-01-01 open Assets:Cash
2024-03-01 * "Buy"
  Assets:Broker  2 KITE {10 USD}
  Assets:Cash
2024-03-02 * "Convert"
  Assets:Cash   -5 USD @ 0.9 EUR
  Assets:Cash
"#;

/// Deviation 26: bean-price stops with an `AttributeError` on a pair it would price from its first day but that has
/// no `commodity` directive to start from (`USD` here, converted to EUR); adzuki leaves that pair out.
#[test]
fn undeclared_and_inactive_skip_a_pair_without_a_commodity_directive() {
    let entries = ledger(HELD);
    let o = Options {
        last: day(3, 8),
        inactive: true,
        rate: Rate::Daily,
        compress: 0,
        undeclared: true,
    };
    let (jobs, _) = jobs(&entries, &o);
    let pairs: std::collections::BTreeSet<(String, String)> = jobs
        .iter()
        .map(|j| (j.base.clone(), j.quote.clone()))
        .collect();
    assert_eq!(
        pairs.into_iter().collect::<Vec<_>>(),
        [("KITE".to_owned(), "USD".to_owned())]
    );
}

/// bean-price's `--undeclared` takes pairs held at cost from the whole ledger, even after the day asked about; a first
/// version stopped at the day and asked nothing here.
#[test]
fn undeclared_takes_pairs_at_cost_from_the_whole_ledger() {
    let entries = ledger(HELD);
    let (jobs, _) = jobs_at(&entries, Some(day(2, 10)), true, true);
    assert_eq!(jobs.len(), 1);
    assert_eq!(
        (
            jobs[0].base.as_str(),
            jobs[0].quote.as_str(),
            jobs[0].sources[0].symbol.as_str()
        ),
        ("KITE", "USD", "KITE")
    );
}
