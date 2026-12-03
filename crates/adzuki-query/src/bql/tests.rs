use super::*;

/// Statements beanquery 0.2.0 reads (each ran there on Beancount's example ledger, `oracle/query_dump.py`).
const READ: &[&str] = &[
    "SELECT DISTINCT account",
    "SELECT * LIMIT 1",
    "SELECT account FROM year = 2014",
    "SELECT account FROM OPEN ON 2014-01-01 CLOSE ON 2015-01-01 CLEAR",
    "SELECT account, sum(position) GROUP BY 1 HAVING count(*) > 2",
    "SELECT account GROUP BY account ORDER BY account DESC",
    "SELECT year, account, sum(number) GROUP BY 1,2 PIVOT BY account, year",
    "BALANCES AT cost",
    "BALANCES FROM year=2014 WHERE account ~ \"Assets\"",
    "JOURNAL \"Assets:US\" AT units",
    "PRINT FROM year = 2014",
    "SELECT account FROM #postings",
    "SELECT account AS a, 1+2 AS b",
    "SELECT account WHERE account IN (\"x\",\"y\")",
    "SELECT account WHERE number BETWEEN 1 AND 2",
    "SELECT account WHERE payee IS NULL",
    "SELECT open.date FROM #accounts",
    "SELECT account WHERE account !~ \"Assets\"",
    "SELECT account WHERE account ?~ \"Assets\"",
    "SELECT x FROM (SELECT account AS x)",
    "CREATE TABLE t (x int)",
    "SELECT account WHERE date > 2014-01-01",
    "SELECT TRUE, FALSE, NULL, 1.5, \"s\", 't'",
    "SELECT entry.narration LIMIT 1",
    "SELECT meta[\"x\"] LIMIT 1",
    "SELECT 1 /* c */",
    "SELECT 2014-01-01 - 1",
    "SELECT 3 - -1",
    "SELECT +number",
    "SELECT 1.",
    "SELECT .5",
    "SELECT count(*)",
    "SELECT account AS \"x y\"",
    "select account limit 1",
];

/// Statements it rejects with a syntax error.
const REJECTED: &[&str] = &[
    "SELEC x",
    "SELECT account WHERE",
    "SELECT account WHERE account ~* \"assets\"",
    "SELECT 1 UNION SELECT 2",
    "SELECT 1 = 1 = TRUE",
    "SELECT 1e3",
    "SELECT account AS x y",
    "SELECT account NOT BETWEEN 1 AND 2",
    "SELECT 1 AS 'x'",
    "SELECT +(1)",
    "SELECT (account).x",
    "SELECT 1 IN (1, year)",
    "SELECT 1 LIMIT 2 PIVOT BY 1, 2",
    "SELECT 1 ORDER BY 1.5",
    "SELECT 1 FROM open_date > 2014-01-01",
];

/// Statements that only beanquery's way of reading accepts.
const READ_TOO: &[&str] = &[
    "SELECT 1 IN (1,,2)",
    "SELECT 'it''s'",
    "SELECT 1; anything",
    "SELECT * FROM #",
    "SELECT count(, 1)",
    "SELECT account = any(other_accounts)",
    "SELECT 1 IN (SELECT 1)",
    "SELECT account, year, count(*) GROUP BY 1, 2 PIVOT BY 1, 2 LIMIT 3",
];

/// Where beanquery puts the syntax error (`oracle/parse_errors.bql` has many more).
const POSITIONS: &[(&str, usize)] = &[
    // a reserved word where a name is wanted: its end
    ("SELECT nosuch, DISTINCT x", 23),
    ("SELECT * FROM FROM #postings LIMIT 6", 18),
    ("BALANCES AT TRUE", 16),
    // a clause left out after its first word: where reading stopped, at that word
    ("SELECT year ORDER AND BY 1 LIMIT 12", 12),
    ("SELECT * FROM #postings LIMIT", 24),
    ("SELECT * FROM #documents LIMIT TRUE", 25),
    // an integer read where one is wanted first
    ("SELECT 1 ORDER BY 1.5", 19),
    ("SELECT 1 GROUP BY 2014-01-01", 22),
    // inside a call, a list, a comment
    ("SELECT count(*, 1)", 13),
    ("SELECT 1 IN (1, year)", 16),
    ("SELECT 1 /* unterminated", 10),
    ("SELECT 1 FROM OPEN ON year", 22),
    ("SELECT 1 FROM CLOSE ON x", 20),
];

#[test]
fn reads_what_beanquery_reads() {
    for q in READ {
        if let Err(e) = parse(q) {
            panic!("{q}: {e}");
        }
    }
}

#[test]
fn reads_beanquery_quirks() {
    for q in READ_TOO {
        if let Err(e) = parse(q) {
            panic!("{q}: {e}");
        }
    }
}

#[test]
fn errors_where_beanquery_puts_them() {
    for (q, at) in POSITIONS {
        assert_eq!(parse(q).map(|_| ()).unwrap_err().at, *at, "{q}");
    }
}

#[test]
fn names_are_lowercased_unless_quoted() {
    let Statement::Select(s) = parse("SELECT Account AS aOR, 1 AS \"Bar\"").unwrap() else {
        panic!()
    };
    let Targets::List(ts) = &s.targets else {
        panic!()
    };
    assert_eq!(ts[0].expr.kind, ExprKind::Name("account".into()));
    assert_eq!(ts[0].alias.as_deref(), Some("aor"));
    assert_eq!(ts[1].alias.as_deref(), Some("Bar"));
}

#[test]
fn rejects_what_beanquery_rejects() {
    for q in REJECTED {
        assert!(parse(q).is_err(), "{q} parsed");
    }
}

#[test]
fn spans_cover_what_was_written() {
    let q = "SELECT 3 - -1, COUNT(*), (number), meta[\"x\"] AS m";
    let Statement::Select(s) = parse(q).unwrap() else {
        panic!()
    };
    let Targets::List(ts) = &s.targets else {
        panic!()
    };
    let texts: Vec<&str> = ts
        .iter()
        .map(|t| &q[t.expr.span.start..t.expr.span.end])
        .collect();
    assert_eq!(texts, ["3 - -1", "COUNT(*)", "(number)", "meta[\"x\"]"]);
    assert_eq!(ts[3].alias.as_deref(), Some("m"));
}

#[test]
fn precedence() {
    // NOT binds looser than a comparison, AND tighter than OR, * tighter than +
    let Statement::Select(s) = parse("SELECT NOT a = 1 OR b AND c + 2 * 3 > 0").unwrap() else {
        panic!()
    };
    let Targets::List(ts) = &s.targets else {
        panic!()
    };
    let ExprKind::Binary(BinaryOp::Or, l, r) = &ts[0].expr.kind else {
        panic!("{:?}", ts[0].expr)
    };
    assert!(matches!(l.kind, ExprKind::Unary(UnaryOp::Not, _)));
    let ExprKind::Binary(BinaryOp::And, _, cmp) = &r.kind else {
        panic!()
    };
    let ExprKind::Binary(BinaryOp::Gt, sum, _) = &cmp.kind else {
        panic!()
    };
    let ExprKind::Binary(BinaryOp::Add, _, prod) = &sum.kind else {
        panic!()
    };
    assert!(matches!(prod.kind, ExprKind::Binary(BinaryOp::Mul, ..)));
}
