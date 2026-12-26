//! What the tree holds, on small fictional ledgers: the harness in `corpus.rs` would pass on a grammar that read
//! nothing, so these check that it reads, and that it fails where Beancount does.

use tree_sitter::{Parser, Query, Tree};

fn parse(src: &str) -> Tree {
    let mut p = Parser::new();
    p.set_language(&tree_sitter_beancount::LANGUAGE.into())
        .unwrap();
    p.parse(src, None).unwrap()
}

#[test]
fn a_ledger_reads_as_its_entries() {
    let src = "* 2024 账本\noption \"title\" \"x\"\n2024-01-01 open Assets:现金 CNY\n2024-01-02 * \"午饭 🍜\" #food\n  Expenses:Food  12.50 CNY ; 便宜\n  Assets:现金\n  note: TRUE\n";
    let t = parse(src);
    assert_eq!(
        t.root_node().to_sexp(),
        "(file (ignored_line) (option (string) (string)) (open (date) (account) (currency)) \
         (transaction (date) (flag) (string) (tag) \
         (posting (account) (number) (currency) (comment)) (posting (account)) (key_value (key) (bool))))"
    );
}

#[test]
fn what_beancount_rejects_is_an_error() {
    for src in [
        "2024-01-01 open\n",                         // no account
        "2024-13-01 open Assets:Cash\n",             // no such month: an error token
        "2024-01-01 * \"x\"\nAssets:Cash 1 X\n",     // a posting without its indent
        "2024-01-01 balance Assets:Cash 1,00 CNY\n", // a bad thousands separator
        "2024-01-01 note Assets:Cash \"open\n",      // an unterminated string
    ] {
        assert!(parse(src).root_node().has_error(), "{src:?}");
    }
}

#[test]
fn the_queries_compile() {
    let lang = tree_sitter_beancount::LANGUAGE.into();
    Query::new(&lang, tree_sitter_beancount::HIGHLIGHTS_QUERY).unwrap();
    Query::new(&lang, tree_sitter_beancount::FOLDS_QUERY).unwrap();
}

/// Zed's copies of the queries compile, and its highlights are the grammar's.
#[test]
fn the_zed_queries_compile() {
    let lang = tree_sitter_beancount::LANGUAGE.into();
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../zed/languages/beancount");
    let highlights = std::fs::read_to_string(dir.join("highlights.scm")).unwrap();
    assert_eq!(
        highlights,
        tree_sitter_beancount::HIGHLIGHTS_QUERY,
        "copy queries/highlights.scm to Zed's"
    );
    Query::new(
        &lang,
        &std::fs::read_to_string(dir.join("outline.scm")).unwrap(),
    )
    .unwrap();
}
