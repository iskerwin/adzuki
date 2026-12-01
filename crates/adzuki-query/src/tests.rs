//! What `docs/deviations.md` lists for queries: where adzuki answers differently from beanquery on purpose.

use adzuki_engine::{FileSource, SourceError, Stage, WalkDir, load};

use crate::Value;
use crate::compile::compile;
use crate::exec::run;

/// A fictional ledger.
const LEDGER: &str = "\
2020-01-01 open Assets:Bank
2020-01-01 open Income:Salary
2020-01-05 * \"Employer\" \"Pay\" #b #a
  Assets:Bank  1000 USD
  Income:Salary
2020-01-06 * \"Employer\" \"Bonus\"
  Assets:Bank  10 USD
  Income:Salary
2020-01-07 * \"Shop\" \"Coffee\"
  Assets:Bank  -3 EUR
  Income:Salary
";

struct One;

impl FileSource for One {
    fn read(&self, path: &str) -> Result<String, SourceError> {
        if path == "/ledger.beancount" {
            Ok(LEDGER.to_owned())
        } else {
            Err(SourceError::NotFound)
        }
    }
    fn glob(&self, pattern: &str) -> Result<Vec<String>, SourceError> {
        Ok(self
            .read(pattern)
            .map(|_| vec![pattern.to_owned()])
            .unwrap_or_default())
    }
    fn exists(&self, path: &str) -> bool {
        self.read(path).is_ok()
    }
    fn walk(&self, _: &str) -> Result<Vec<WalkDir>, SourceError> {
        Ok(Vec::new())
    }
}

/// The first row of a query's result.
fn first(q: &str) -> Vec<Value> {
    let parsed = load("/ledger.beancount", &One, Stage::Full);
    let plan = compile(q).unwrap_or_else(|e| panic!("{q}: {e:?}"));
    run(&parsed, &plan).rows.into_iter().next().expect("a row")
}

fn text(q: &str) -> String {
    first(q)[0].to_string()
}

/// beanquery hashes Python's fields; adzuki an entry's place, the same from run to run.
#[test]
fn entry_id_is_a_hash_of_its_place() {
    let q = "SELECT id FROM #entries WHERE type = 'transaction'";
    let id = text(q);
    assert_eq!(id.len(), 16);
    assert_eq!(id, text(q));
    let parsed = load("/ledger.beancount", &One, Stage::Full);
    let rows = run(&parsed, &compile(q).unwrap()).rows;
    assert_ne!(rows[0][0], rows[1][0]);
}

/// beanquery crashes (`AttributeError: __mro__`) looking up a function for a `set[str]` argument; no function takes
/// one, so adzuki reports that.
#[test]
fn set_of_strings_arguments_match_no_function() {
    let e = compile("SELECT length(accounts) FROM #transactions").unwrap_err();
    assert_eq!(
        e.message,
        "no function matches \"length(set[str])\" name and argument types"
    );
}

/// Where beanquery raises a Python exception at run time (here `IndexError`), adzuki gives null.
#[test]
fn python_exceptions_are_null() {
    assert_eq!(first("SELECT splitcomp('a', ':', 5)")[0], Value::Null);
}

/// A set of more than one string comes out in Python's hash order, which changes from run to run; adzuki sorts.
#[test]
fn sets_come_out_sorted() {
    let q = "SELECT joinstr(tags), repr(tags) FROM #transactions";
    let row = first(q);
    assert_eq!(row[0], Value::Str("a,b".into()));
    assert_eq!(row[1], Value::Str("frozenset({'a', 'b'})".into()));
}

/// `parse_date(s)` without a format is dateutil's free-form parser in beanquery; adzuki reads ISO dates only.
#[test]
fn parse_date_without_a_format_reads_iso_dates() {
    assert_eq!(text("SELECT parse_date('2020-01-05')"), "2020-01-05");
    assert_eq!(first("SELECT parse_date('Jan 5 2020')")[0], Value::Null);
}

/// Patterns are Rust regular expressions: no lookaround or backreferences; such a pattern matches nothing (null).
#[test]
fn regex_without_lookaround() {
    assert_eq!(first("SELECT 'Assets' ~ '(?=A)'")[0], Value::Null);
    assert_eq!(first("SELECT 'Assets' ~ '^a'")[0], Value::Bool(true));
}

/// Positions in a query are characters, as beanquery counts them, and text that isn't ASCII reads.
#[test]
fn error_positions_count_characters() {
    let e = compile("SELECT '食堂', nosuch").unwrap_err();
    assert_eq!(e.span.map(|s| (s.start, s.end)), Some((13, 19)));
    let e = compile("SELECT 'Café' AS é").unwrap_err();
    assert_eq!(e.span.map(|s| (s.start, s.end)), Some((17, 18)));
    assert_eq!(text("SELECT '食堂'"), "食堂");
}

/// `max` keeps a value Python's `>` finds greater: for positions that is by units' number first, while `min` uses
/// Beancount's sort key (currency rank first).
#[test]
fn max_of_positions_compares_numbers_first() {
    let row = first("SELECT max(position), min(position)");
    assert_eq!(row[0].to_string(), "1000 USD");
    assert_eq!(row[1].to_string(), "-1000 USD");
}
