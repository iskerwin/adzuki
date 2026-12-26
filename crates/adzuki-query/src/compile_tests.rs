//! The compiler alone, without a ledger: what a query's plan reads, groups, sorts and shows, and the errors it
//! reports. Column names, types and error messages are beanquery's (as `oracle/query_dump.py` reports them for these
//! queries); the oracle checks the results the plans give.

use crate::compile::{Error, ErrorKind, Plan, Source, compile};

fn plan(q: &str) -> Plan {
    compile(q).unwrap_or_else(|e| panic!("{q}: {e:?}"))
}

/// The result's columns as `name: type`.
fn columns(q: &str) -> Vec<String> {
    plan(q)
        .result()
        .iter()
        .map(|(n, t)| format!("{n}: {}", t.name()))
        .collect()
}

fn error(q: &str) -> Error {
    match compile(q) {
        Ok(_) => panic!("{q}: compiled"),
        Err(e) => e,
    }
}

/// An error's kind, character span and message, as beanquery reports them.
fn assert_error(q: &str, kind: ErrorKind, span: Option<(usize, usize)>, message: &str) {
    let e = error(q);
    assert_eq!(e.kind, kind, "{q}");
    assert_eq!(e.span.map(|s| (s.start, s.end)), span, "{q}");
    assert_eq!(e.message, message, "{q}");
}

// What a plan reads.

#[test]
fn postings_are_the_default_table() {
    assert_eq!(plan("SELECT account").source, Source::Table("postings"));
    assert_eq!(
        plan("SELECT account FROM #accounts").source,
        Source::Table("accounts")
    );
    assert_eq!(
        plan("SELECT * FROM #prices").source,
        Source::Table("prices")
    );
}

#[test]
fn from_clauses_set_the_period() {
    let p = plan("SELECT account FROM OPEN ON 2014-01-01 CLOSE ON 2015-01-01 CLEAR");
    assert_eq!(
        p.entries.open.map(|d| d.to_string()),
        Some("2014-01-01".into())
    );
    assert_eq!(
        p.entries.close.map(|c| c.map(|d| d.to_string())),
        Some(Some("2015-01-01".into()))
    );
    assert!(p.entries.clear);

    // CLOSE without a date closes at the end
    assert_eq!(plan("SELECT account FROM CLOSE").entries.close, Some(None));
    let none = plan("SELECT account").entries;
    assert_eq!((none.open, none.close, none.clear), (None, None, false));
}

#[test]
fn a_subquery_is_the_source_and_gives_its_columns() {
    let p = plan("SELECT a FROM (SELECT account AS a, sum(number) AS n GROUP BY a) WHERE n > 0");
    let Source::Subquery(inner) = &p.source else {
        panic!("not a subquery: {:?}", p.source)
    };
    assert_eq!(inner.source, Source::Table("postings"));
    let names: Vec<&str> = p.columns.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["a", "n"]);
    assert!(p.filter.is_some());
}

#[test]
fn where_and_having_are_filters() {
    assert!(plan("SELECT account").filter.is_none());
    assert!(plan("SELECT account WHERE number > 0").filter.is_some());
    let p = plan("SELECT account, sum(number) GROUP BY account HAVING sum(number) > 0");
    assert!(p.filter.is_none());
    assert!(p.having.is_some());
}

// Grouping.

#[test]
fn aggregates_group_by_the_other_targets() {
    // implicit: the targets that aren't aggregates
    assert_eq!(
        plan("SELECT account, sum(position)").group_by,
        Some(vec![0])
    );
    assert_eq!(
        plan("SELECT sum(position), account, year").group_by,
        Some(vec![1, 2])
    );
    // aggregates alone: one group of every row
    assert_eq!(plan("SELECT count(*)").group_by, Some(vec![]));
    assert_eq!(plan("SELECT account").group_by, None);
}

#[test]
fn group_by_an_index_or_a_name_is_the_same() {
    let by_name = plan("SELECT account, sum(number) GROUP BY account");
    let by_index = plan("SELECT account, sum(number) GROUP BY 1");
    assert_eq!(by_name.group_by, Some(vec![0]));
    assert_eq!(by_name.group_by, by_index.group_by);
    assert_eq!(plan("SELECT count(*)").aggregates.len(), 1);
}

#[test]
fn balances_groups_by_account() {
    let p = plan("BALANCES");
    assert_eq!(p.group_by, Some(vec![0]));
    assert_eq!(
        columns("BALANCES"),
        ["account: str", "SUM((position)): inventory"]
    );
}

// Sorting, distinct, limit, pivot.

#[test]
fn order_by_an_index_a_name_or_a_hidden_expression() {
    assert_eq!(
        plan("SELECT account ORDER BY 1 DESC").order_by,
        vec![(0, true)]
    );
    assert_eq!(
        plan("SELECT account, date ORDER BY date, account").order_by,
        vec![(1, false), (0, false)]
    );

    // sorting by what isn't shown adds a target past the visible ones
    let p = plan("SELECT account ORDER BY date");
    assert_eq!(p.visible, 1);
    assert_eq!(p.targets.len(), 2);
    assert_eq!(p.order_by, vec![(1, false)]);
    assert_eq!(columns("SELECT account ORDER BY date"), ["account: str"]);
}

#[test]
fn distinct_and_limit() {
    let p = plan("SELECT DISTINCT account ORDER BY 1 DESC LIMIT 3");
    assert!(p.distinct);
    assert_eq!(p.limit, Some(3));
    let q = plan("SELECT account");
    assert!(!q.distinct);
    assert_eq!(q.limit, None);
}

#[test]
fn pivot_by_two_targets() {
    let p = plan("SELECT account, year, sum(number) GROUP BY 1, 2 PIVOT BY 1, 2");
    assert_eq!(p.pivot_by, Some((0, 1)));
    assert_eq!(plan("SELECT account").pivot_by, None);
}

#[test]
fn print_prints_entries() {
    assert!(plan("PRINT").prints_entries());
    assert!(plan("PRINT FROM year = 2014").prints_entries());
    assert!(!plan("SELECT account").prints_entries());
}

// Column names and types.

#[test]
fn star_and_the_tables_columns() {
    assert_eq!(
        columns("SELECT *"),
        [
            "date: date",
            "flag: str",
            "payee: str",
            "narration: str",
            "position: position"
        ]
    );
    assert_eq!(
        columns("SELECT * FROM #prices"),
        ["date: date", "currency: str", "amount: amount"]
    );
}

#[test]
fn names_are_the_expressions_unless_aliased() {
    assert_eq!(
        columns("SELECT account, sum(position) AS total"),
        ["account: str", "total: inventory"]
    );
    assert_eq!(
        columns("SELECT number > 0 AND account ~ 'Bank', NOT (number = 1), number IS NULL"),
        [
            "number > 0 AND account ~ 'Bank': bool",
            "NOT (number = 1): bool",
            "number IS NULL: bool"
        ]
    );
}

#[test]
fn arithmetic_types() {
    assert_eq!(
        columns("SELECT number * 2, number + 1, 1 + 2, 7 / 2, -number"),
        [
            "number * 2: decimal",
            "number + 1: decimal",
            "1 + 2: int",
            "7 / 2: decimal",
            "-number: decimal"
        ]
    );
    assert_eq!(
        columns("SELECT date + 1, date - 2020-01-01, year, month(date)"),
        [
            "date + 1: date",
            "date - 2020-01-01: int",
            "year: int",
            "month(date): int"
        ]
    );
}

#[test]
fn functions_resolve_by_argument_types() {
    // units() of a position is an amount, of an inventory an inventory
    assert_eq!(
        columns("SELECT units(position), cost(position), units(sum(position))"),
        [
            "units(position): amount",
            "cost(position): amount",
            "units(sum(position)): inventory"
        ]
    );
    assert_eq!(
        columns("SELECT count(*), first(narration), last(date), max(number), min(date)"),
        [
            "count(*): int",
            "first(narration): str",
            "last(date): date",
            "max(number): decimal",
            "min(date): date"
        ]
    );
    assert_eq!(
        columns("SELECT str(number), repr(account), bool(number), int(number), decimal(account)"),
        [
            "str(number): str",
            "repr(account): str",
            "bool(number): bool",
            "int(number): int",
            "decimal(account): decimal"
        ]
    );
    assert_eq!(
        columns("SELECT meta('x'), entry_meta('x'), meta"),
        ["meta('x'): object", "entry_meta('x'): object", "meta: dict"]
    );
}

#[test]
fn journal_columns() {
    assert_eq!(
        columns("JOURNAL 'Assets'"),
        [
            "date: date",
            "flag: str",
            "MAXWIDTH(payee, 48): str",
            "MAXWIDTH(narration, 80): str",
            "account: str",
            "position: position",
            "balance: inventory"
        ]
    );
}

// Errors.

#[test]
fn unknown_names() {
    use ErrorKind::Compile;
    assert_error(
        "SELECT nosuchcolumn",
        Compile,
        Some((7, 19)),
        "column \"nosuchcolumn\" not found in table \"postings\"",
    );
    assert_error(
        "SELECT name, value FROM #prices",
        Compile,
        Some((7, 11)),
        "column \"name\" not found in table \"prices\"",
    );
    assert_error(
        "SELECT nosuch(account)",
        Compile,
        Some((7, 22)),
        "no function matches \"nosuch(str)\" name and argument types",
    );
    // a subquery's table has no name
    assert_error(
        "SELECT a FROM (SELECT account AS a) WHERE b > 0",
        Compile,
        Some((42, 43)),
        "column \"b\" not found in table \"\"",
    );
}

#[test]
fn operators_need_matching_types() {
    use ErrorKind::Compile;
    assert_error(
        "SELECT account + 1",
        Compile,
        Some((7, 18)),
        "operator \"add(str, int)\" not supported",
    );
    // positions count characters, not bytes
    assert_error(
        "SELECT 'é食' + 1",
        Compile,
        Some((7, 15)),
        "operator \"add(str, int)\" not supported",
    );
}

#[test]
fn column_indexes_must_exist() {
    use ErrorKind::Compile;
    assert_error(
        "SELECT account, sum(number) GROUP BY 3",
        Compile,
        None,
        "invalid GROUP-BY column index 3",
    );
    assert_error(
        "SELECT account GROUP BY account ORDER BY 2",
        Compile,
        None,
        "invalid ORDER-BY column index 2",
    );
    assert_error(
        "SELECT account, sum(number) PIVOT BY 1, 3",
        Compile,
        None,
        "invalid PIVOT BY column index 3",
    );
}

#[test]
fn aggregate_rules() {
    use ErrorKind::Compile;
    assert_error(
        "SELECT account, number GROUP BY account",
        Compile,
        None,
        "all non-aggregates must be covered by GROUP-BY clause in aggregate query: the following targets are missing: \
         \"number\"",
    );
    assert_error(
        "SELECT sum(number) WHERE sum(number) > 0",
        Compile,
        None,
        "aggregates are not allowed in WHERE clause",
    );
    assert_error(
        "SELECT sum(sum(number))",
        Compile,
        None,
        "aggregates of aggregates are not allowed",
    );
}

#[test]
fn syntax_errors_point_past_the_last_token() {
    use ErrorKind::Parse;
    assert_error("SELECT FROM", Parse, Some((11, 12)), "syntax error");
    assert_error(
        "SELECT account WHERE",
        Parse,
        Some((20, 21)),
        "syntax error",
    );
}
