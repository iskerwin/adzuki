//! Error-recovery and builder cases. Expectations come from running Python
//! Beancount 3.2.3 on the same input, except where a test says otherwise.

use super::*;

/// (type, line) of each entry and of each error.
type Outcome = (Vec<(&'static str, u32)>, Vec<(&'static str, u32)>);

fn run(src: &str) -> Outcome {
    let p = parse(FileId(0), "/l/main.bean", src);
    let entries = p
        .directives
        .iter()
        .map(|d| (d.type_name(), d.meta.line))
        .collect();
    let errors = p.errors.iter().map(|e| (e.kind.name(), e.line)).collect();
    (entries, errors)
}

#[test]
fn lexer_error_loses_the_pending_directive() {
    let (e, err) = run("2024-01-01 open Assets:A\n2024-01-02 open Assets:B\nHello");
    assert_eq!(e, [("Open", 1)]);
    assert_eq!(err, [("LexerError", 3)]);
}

#[test]
fn incomplete_directive_at_eof() {
    let (e, err) = run("2024-01-01 open Assets:A\n2024-01-02 open Assets:B\n2024-01-03 open");
    assert_eq!(e, [("Open", 1), ("Open", 2)]);
    assert_eq!(err, [("ParserSyntaxError", 3)]);
}

#[test]
fn bad_token_at_line_start_keeps_the_finished_directive() {
    let (e, err) = run("2024-01-01 open Assets:A\n100\n2024-01-03 open Assets:C\n");
    assert_eq!(e, [("Open", 1), ("Open", 3)]);
    assert_eq!(err, [("ParserSyntaxError", 2)]);
}

#[test]
fn bad_indented_line_loses_the_directive_above() {
    let (e, err) = run("2024-01-01 open Assets:A\n  Hello\n2024-01-03 open Assets:C\n");
    assert_eq!(e, [("Open", 3)]);
    assert_eq!(err, [("LexerError", 2)]);
}

#[test]
fn errors_within_three_tokens_are_reported_once() {
    let (e, err) = run("2024-01-01 open Assets:A USD USD USD @ @\n2024-01-02 open Assets:B\n");
    assert_eq!(e, [("Open", 2)]);
    assert_eq!(err, [("ParserSyntaxError", 1)]);
}

#[test]
fn an_error_at_eol_is_reported_on_the_next_line() {
    let src = "2024-01-01 open Assets:A USD USD\n2024-01-02 open Assets:B\n2024-01-03 open Assets:C ,\n2024-01-04 open Assets:D\n";
    let (e, err) = run(src);
    assert_eq!(e, [("Open", 2), ("Open", 4)]);
    assert_eq!(err, [("ParserSyntaxError", 1), ("ParserSyntaxError", 4)]);
}

#[test]
fn too_many_strings_drops_the_transaction() {
    let (e, err) =
        run("2024-01-01 * \"a\" \"b\" \"c\"\n  Assets:A 1 USD\n2024-01-02 open Assets:B\n");
    assert_eq!(e, [("Open", 3)]);
    assert_eq!(err, [("ParserError", 1)]);
}

#[test]
fn duplicate_meta_is_judged_by_python_object_identity() {
    // "a" is one shared object in CPython, "ab" is two.
    let (e, err) =
        run("2024-01-01 * \"x\"\n  kk: \"a\"\n  kk: \"a\"\n  mm: \"ab\"\n  mm: \"ab\"\n");
    assert_eq!(e, [("Transaction", 1)]);
    assert_eq!(err, [("ParserError", 1)]);
}

#[test]
fn indented_include_still_counts() {
    let p = parse(FileId(0), "/l/main.bean", "  include \"x.bean\"\n");
    assert_eq!(p.options.includes(), ["x.bean"]);
    assert_eq!(
        p.errors
            .iter()
            .map(|e| (e.kind.name(), e.line))
            .collect::<Vec<_>>(),
        [("ParserSyntaxError", 1)]
    );
}

/// Deviation 4 in docs/deviations.md: Python crashes, adzuki raises a
/// `ParserSyntaxError` and recovers as from any failing action.
#[test]
fn division_by_zero_is_an_error_not_a_crash() {
    let (e, err) = run("2024-01-01 price USD 1/0 CNY\n2024-01-02 open Assets:B\n");
    assert_eq!(e, [("Open", 2)]);
    assert_eq!(err, [("ParserSyntaxError", 1)]);
}

/// Deviation 3: Python takes any length; adzuki stops at 38 digits and
/// recovers as from any invalid token.
#[test]
fn overlong_number_is_a_lexer_error() {
    let src = format!(
        "2024-01-01 price USD {} CNY\n2024-01-02 open Assets:B\n",
        "9".repeat(39)
    );
    let (e, err) = run(&src);
    assert_eq!(e, [("Open", 2)]);
    assert_eq!(err, [("LexerError", 1)]);
}

/// Deviation 6: Python's `finalize` raises `TypeError` joining a non-string.
#[test]
fn unbalanced_pushmeta_with_a_number_is_reported() {
    let (e, err) = run("pushmeta kk: 1\n2024-01-01 open Assets:A\n");
    assert_eq!(e, [("Open", 2)]);
    assert_eq!(err, [("ParserError", 0)]);
}

/// Deviation 5: the user's `filename` shows in the entry's meta, but errors
/// keep the real location (Python moves them to the user's value).
#[test]
fn user_filename_meta_does_not_move_errors() {
    let src = "2024-01-01 * \"x\"\n  filename: \"other.bean\"\n  kk: \"ab\"\n  kk: \"ab\"\n";
    let p = parse(FileId(0), "/l/main.bean", src);
    let meta = &p.directives[0].meta;
    assert_eq!(
        meta.get("filename"),
        Some(&adzuki_core::data::MetaValue::Str("other.bean".into()))
    );
    let errors: Vec<_> = p.errors.iter().map(|e| (e.file.as_str(), e.line)).collect();
    assert_eq!(errors, [("/l/main.bean", 1)]);
}

proptest::proptest! {
    /// The parser runs inside the iOS app: no input may panic it.
    #[test]
    fn never_panics(src in "\\PC*") {
        let _ = parse(FileId(0), "/l/main.bean", &src);
    }

    #[test]
    fn never_panics_on_ledger_like_text(
        src in "(2024-01-0[1-3] |open |\\* |txn |\"x\" |Assets:A |USD |1 |-2 |/ |0 |\\{|\\}|\\{\\{|\\}\\}|@ |@@ |# |, |~ |\\( |\\) |#t |\\^l |kk: |TRUE |NULL |pushtag |poptag |pushmeta |popmeta |option |plugin |include |custom |balance |price |note |document |pad |close |event |query |commodity |Hello |\n|\n  |\n    ){0,60}"
    ) {
        let _ = parse(FileId(0), "/l/main.bean", &src);
    }
}
