//! The grammar against adzuki's parser (which equals Beancount's, checked by `oracle/diff_corpus.py`): wherever
//! adzuki reads a ledger with no lexer or syntax error, the tree has no `ERROR` or `MISSING` node, and its entries
//! are adzuki's, kind for kind and span for span (where no rule raised an error either, which drops an entry).
//!
//! The ledgers: the oracle ledgers and the LSP code fixtures, and every ledger under the folders `ADZUKI_LEDGERS`
//! names (colon-separated; the oracle job gives the corpus, its examples and the generated cases).
//!
//! An entry's span: from its date to the end of its last line, its newline included. The directives without a date
//! (`option`, `include`, `plugin`, `pushtag` and the like) are no entry in adzuki's output; they are counted, not
//! compared.

use std::path::{Path, PathBuf};

use adzuki_core::FileId;
use adzuki_core::data::{ErrorKind, Kind};
use tree_sitter::{Node, Parser};

fn ledgers() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut todo = vec![
        root.join("../../oracle/ledgers"),
        root.join("../../crates/adzuki-lsp/tests/codes"),
    ];
    if let Ok(more) = std::env::var("ADZUKI_LEDGERS") {
        todo.extend(more.split(':').filter(|d| !d.is_empty()).map(PathBuf::from));
    }
    let mut out = Vec::new();
    while let Some(dir) = todo.pop() {
        for e in std::fs::read_dir(&dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                todo.push(p);
            } else if p
                .extension()
                .is_some_and(|x| x == "beancount" || x == "bean")
            {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

fn kind(k: &Kind) -> &'static str {
    match k {
        Kind::Open { .. } => "open",
        Kind::Close { .. } => "close",
        Kind::Commodity { .. } => "commodity",
        Kind::Pad { .. } => "pad",
        Kind::Balance { .. } => "balance",
        Kind::Transaction { .. } => "transaction",
        Kind::Note { .. } => "note",
        Kind::Event { .. } => "event",
        Kind::Query { .. } => "query",
        Kind::Price { .. } => "price",
        Kind::Document { .. } => "document",
        Kind::Custom { .. } => "custom",
    }
}

const ENTRIES: [&str; 12] = [
    "open",
    "close",
    "commodity",
    "pad",
    "balance",
    "transaction",
    "note",
    "event",
    "query",
    "price",
    "document",
    "custom",
];

/// The first `ERROR` or `MISSING` node.
fn first_error(n: Node) -> Option<Node> {
    if n.is_error() || n.is_missing() {
        return Some(n);
    }
    if !n.has_error() {
        return None;
    }
    let mut c = n.walk();
    n.children(&mut c).find_map(first_error)
}

#[test]
fn the_grammar_reads_what_adzuki_reads() {
    let mut parser = Parser::new();
    parser
        .set_language(&tree_sitter_beancount::LANGUAGE.into())
        .unwrap();
    let (mut compared, mut entries, mut others, mut not_clean, mut not_utf8, mut dropped) =
        (0, 0, 0, 0, 0, 0);
    let mut failures = Vec::new();
    for path in ledgers() {
        let Ok(src) = std::fs::read_to_string(&path) else {
            not_utf8 += 1;
            continue;
        };
        let parsed = adzuki_syntax::parse(FileId(0), "x", &src);
        if parsed
            .errors
            .iter()
            .any(|e| matches!(e.kind, ErrorKind::LexerError | ErrorKind::ParserSyntaxError))
        {
            not_clean += 1;
            continue;
        }
        compared += 1;
        let tree = parser.parse(&src, None).unwrap();
        let root = tree.root_node();
        if let Some(e) = first_error(root) {
            let at = e.start_position();
            failures.push(format!(
                "{}:{}:{}: {} node: {:?}",
                path.display(),
                at.row + 1,
                at.column + 1,
                if e.is_missing() { "MISSING" } else { "ERROR" },
                &src[e.start_byte()..e.end_byte().min(e.start_byte() + 60)]
            ));
            continue;
        }
        let mut c = root.walk();
        let mut theirs = Vec::new();
        for n in root.named_children(&mut c) {
            if ENTRIES.contains(&n.kind()) {
                theirs.push((n.kind(), n.byte_range()));
            } else if !matches!(n.kind(), "comment" | "ignored_line") {
                others += 1;
            }
        }
        // an error raised by a rule's action (three strings on a transaction, say) drops its entry: no entries
        // to compare
        if !parsed.errors.is_empty() {
            dropped += 1;
            continue;
        }
        // adzuki's entries are sorted by date; the file's order here
        let mut ours: Vec<_> = parsed
            .directives
            .iter()
            .map(|d| (kind(&d.kind), d.span.range()))
            .collect();
        ours.sort_by_key(|(_, r)| r.start);
        entries += ours.len();
        if ours != theirs {
            let i = ours.iter().zip(&theirs).take_while(|(a, b)| a == b).count();
            failures.push(format!(
                "{}: entry {i}: adzuki {:?}, tree-sitter {:?} ({} and {} entries)",
                path.display(),
                ours.get(i),
                theirs.get(i),
                ours.len(),
                theirs.len()
            ));
        }
    }
    println!(
        "{compared} ledgers read with no ERROR node, {entries} entries equal, {others} other directives \
         ({dropped} ledgers whose rules raised an error: entries not compared); {not_clean} with a lexer or \
         syntax error and {not_utf8} not UTF-8 not compared"
    );
    assert!(
        failures.is_empty(),
        "{} of {compared}:\n{}",
        failures.len(),
        failures[..failures.len().min(30)].join("\n")
    );
    assert!(compared > 10);
}
