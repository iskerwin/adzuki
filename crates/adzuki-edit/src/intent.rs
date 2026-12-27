//! Edit intents: what a person means (add this transaction, rename that account), turned into text edits written
//! in adzuki's format. An existing entry's text is only touched where the intent says.

use adzuki_core::{Date, Decimal, FileId};
use adzuki_syntax::{TokenKind as K, lex, parse};

use crate::format::{Style, format};
use crate::text::{TextEdit, in_endings_of};

/// A transaction to write.
#[derive(Clone, Debug)]
pub struct NewTxn {
    pub date: Date,
    /// `*` or `!`.
    pub flag: char,
    pub payee: Option<String>,
    pub narration: String,
    pub tags: Vec<String>,
    pub links: Vec<String>,
    /// Keys and their values as Beancount text (`"a string"`, `12.5`, `2024-01-02`).
    pub meta: Vec<(String, String)>,
    pub postings: Vec<NewPosting>,
}

impl NewTxn {
    pub fn new(date: Date, narration: impl Into<String>) -> Self {
        Self {
            date,
            flag: '*',
            payee: None,
            narration: narration.into(),
            tags: Vec::new(),
            links: Vec::new(),
            meta: Vec::new(),
            postings: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct NewPosting {
    pub account: String,
    /// `None` leaves the amount for Beancount to fill in.
    pub units: Option<(Decimal, String)>,
    /// Cost and price as written after the units, such as `{100 USD} @ 101 USD`.
    pub rest: String,
    pub meta: Vec<(String, String)>,
}

/// `s` as a Beancount string that reads back as `s`.
pub fn quoted(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Where a posting goes in a new transaction: expenses, income and equity first, then money in, then money out.
/// A posting without an amount takes the sign Beancount will give it, when that's plain (one such posting, one
/// currency); otherwise it stays with the first group.
fn rank(p: &NewPosting, filled: Option<bool>) -> u8 {
    let root = p.account.split(':').next().unwrap_or("");
    if matches!(root, "Expenses" | "Income" | "Equity") {
        return 0;
    }
    let negative = match &p.units {
        Some((n, _)) => Some(n.is_sign_negative() && !n.is_zero()),
        None => filled,
    };
    match negative {
        Some(false) => 1,
        Some(true) => 2,
        None => 0,
    }
}

/// The sign of the amount Beancount fills in for the one posting without one, when there's one currency.
fn filled_sign(postings: &[NewPosting]) -> Option<bool> {
    if postings.iter().filter(|p| p.units.is_none()).count() != 1
        || postings.iter().any(|p| !p.rest.trim().is_empty())
    {
        return None;
    }
    let mut sum: Option<Decimal> = None;
    let mut currency: Option<&str> = None;
    for (n, c) in postings.iter().filter_map(|p| p.units.as_ref()) {
        if currency.is_some_and(|x| x != c) {
            return None;
        }
        currency = Some(c);
        sum = Some(sum.map_or(*n, |s| s + *n));
    }
    // the filled amount is minus the sum
    sum.filter(|s| !s.is_zero()).map(|s| !s.is_sign_negative())
}

/// The transaction's text, formatted, ending with a newline.
pub fn render(t: &NewTxn, style: Style) -> String {
    let mut head = format!("{} {}", t.date, t.flag);
    if let Some(p) = &t.payee {
        head.push(' ');
        head.push_str(&quoted(p));
    }
    head.push(' ');
    head.push_str(&quoted(&t.narration));
    for tag in &t.tags {
        head.push_str(&format!(" #{tag}"));
    }
    for link in &t.links {
        head.push_str(&format!(" ^{link}"));
    }
    let mut out = head + "\n";
    for (k, v) in &t.meta {
        out.push_str(&format!("  {k}: {v}\n"));
    }
    let filled = filled_sign(&t.postings);
    let mut postings: Vec<&NewPosting> = t.postings.iter().collect();
    postings.sort_by_key(|p| rank(p, filled));
    for p in postings {
        out.push_str("  ");
        out.push_str(&p.account);
        if let Some((n, c)) = &p.units {
            out.push_str(&format!(" {n} {c}"));
        }
        if !p.rest.trim().is_empty() {
            out.push(' ');
            out.push_str(p.rest.trim());
        }
        out.push('\n');
        for (k, v) in &p.meta {
            out.push_str(&format!("    {k}: {v}\n"));
        }
    }
    format(&out, style)
}

/// The byte range of the whole lines `start..end` lies on, newline included.
pub(crate) fn lines_of(src: &str, start: usize, end: usize) -> std::ops::Range<usize> {
    let a = src[..start].rfind('\n').map_or(0, |i| i + 1);
    let last = end.saturating_sub(1).max(start);
    // in bytes: the last one may be within a letter
    let rest = src.as_bytes()[last..].iter();
    let b = rest.take_while(|b| **b != b'\n').count() + last;
    let b = (b + 1).min(src.len());
    a..b
}

/// Inserts `text` (a dated entry, ending with a newline) into `src` in date order: after the last entry of the file
/// dated on or before `date`, else before the first entry, else at the end; separated by a blank line.
pub fn insert_dated(src: &str, date: Date, text: &str) -> TextEdit {
    placed_dated(src, date, text).0
}

/// [`insert_dated`], and where `text` starts within the edit's text.
fn placed_dated(src: &str, date: Date, text: &str) -> (TextEdit, usize) {
    let (mut edit, lead) = placed(src, date, text);
    let start = in_endings_of(src, &edit.text[..lead]).len();
    edit.text = in_endings_of(src, &edit.text);
    (edit, start)
}

fn placed(src: &str, date: Date, text: &str) -> (TextEdit, usize) {
    let parsed = parse(FileId(0), "", src);
    let mut spans: Vec<(Date, usize, usize)> = parsed
        .directives
        .iter()
        .map(|d| (d.date, d.span.start as usize, d.span.end as usize))
        .collect();
    spans.sort_by_key(|s| s.1);
    if let Some(&(_, s, e)) = spans.iter().rev().find(|s| s.0 <= date) {
        let at = lines_of(src, s, e).end;
        let lead = if src[..at].ends_with('\n') {
            "\n"
        } else {
            "\n\n"
        };
        return (TextEdit::insert(at, format!("{lead}{text}")), lead.len());
    }
    if let Some(&(_, s, _)) = spans.first() {
        let at = lines_of(src, s, s).start;
        return (TextEdit::insert(at, format!("{text}\n")), 0);
    }
    let lead = match src.trim_end_matches([' ', '\t', '\n', '\r']) {
        "" => "",
        _ if src.ends_with("\n\n") || src.ends_with("\n\r\n") => "",
        _ if src.ends_with('\n') => "\n",
        _ => "\n\n",
    };
    (
        TextEdit::insert(src.len(), format!("{lead}{text}")),
        lead.len(),
    )
}

/// Edits that put an entry in place, and where it starts in the edited text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placed {
    pub edits: Vec<TextEdit>,
    pub start: usize,
}

/// The whole lines of the entry spanning `span`, ending with a newline.
pub fn entry_text(src: &str, span: std::ops::Range<usize>) -> String {
    let mut t = src[lines_of(src, span.start, span.end)].to_owned();
    if !t.ends_with('\n') {
        t.push('\n');
    }
    t
}

/// Inserts the entry `text`, dated `date`, into `src` in date order ([`insert_dated`]).
pub fn place_dated(src: &str, date: Date, text: &str) -> Placed {
    let (edit, offset) = placed_dated(src, date, text);
    let start = edit.range.start + offset;
    Placed {
        edits: vec![edit],
        start,
    }
}

/// Moves the entry spanning `span` to its place by `date` in the same file: removed as [`delete`] removes it, put
/// back as [`insert_dated`] places it.
pub fn move_to_date(src: &str, span: std::ops::Range<usize>, date: Date) -> Placed {
    let text = entry_text(src, span.clone());
    let del = delete(src, span);
    let rest = crate::text::apply(src, std::slice::from_ref(&del));
    let (ins, offset) = placed_dated(&rest, date, &text);
    let start = ins.range.start + offset;
    // back to `src`'s positions: after the removed lines, everything is further on by their length
    let (a, b) = (del.range.start, del.range.end);
    let at = if ins.range.start < a {
        ins.range.start
    } else {
        ins.range.start + (b - a)
    };
    Placed {
        edits: vec![del, TextEdit::insert(at, ins.text)],
        start,
    }
}

/// Removes the entry spanning `span` (its whole lines), and one blank line around it so no double gap is left.
pub fn delete(src: &str, span: std::ops::Range<usize>) -> TextEdit {
    let mut r = lines_of(src, span.start, span.end);
    let gap = |s: &str| s.ends_with("\n\n") || s.ends_with("\n\r\n");
    let blank_before = r.start == 0 || gap(&src[..r.start]);
    let after = &src[r.end..];
    let blank_after = after.starts_with('\n') || after.starts_with("\r\n");
    if blank_before && blank_after {
        r.end += if after.starts_with('\n') { 1 } else { 2 };
    } else if r.end == src.len() && gap(&src[..r.start]) {
        r.start -= if src[..r.start].ends_with("\r\n") {
            2
        } else {
            1
        };
    }
    TextEdit::replace(r, "")
}

/// Replaces the entry spanning `span` (its whole lines) with `text`, which ends with a newline.
pub fn change(src: &str, span: std::ops::Range<usize>, text: &str) -> TextEdit {
    TextEdit::replace(
        lines_of(src, span.start, span.end),
        in_endings_of(src, text),
    )
}

/// Adds the metadata `key: "value"` to the entry spanning `span`, first under its head; a key it has already gets a
/// number (`document-2`).
pub fn add_metadata(src: &str, span: std::ops::Range<usize>, key: &str, value: &str) -> TextEdit {
    let entry = &src[span.clone()];
    let tokens = lex(FileId(0), entry);
    let has = |k: &str| {
        let named =
            |t: &adzuki_syntax::Token| t.kind == K::Key && t.text(entry).trim_end_matches(':') == k;
        tokens.iter().any(named)
    };
    let free = (2..).map(|i| format!("{key}-{i}")).find(|k| !has(k));
    let key = if has(key) {
        free.expect("one of them is free")
    } else {
        key.to_owned()
    };
    // a string in the head may go over several lines
    let head = tokens.iter().find(|t| t.kind == K::Eol);
    let at = head.map_or(entry.trim_end().len(), |t| t.span.start as usize) + span.start;
    let at = lines_of(src, at, at).end;
    let lead = if src[..at].ends_with('\n') { "" } else { "\n" };
    let line = format!("{lead}  {key}: {}\n", quoted(value));
    TextEdit::insert(at, in_endings_of(src, &line))
}

/// Renames `old` and every account under it to `new` everywhere in `src`. Postings and directives it renames are
/// re-aligned; nothing else on their lines changes.
pub fn rename_account(src: &str, old: &str, new: &str, style: Style) -> Vec<TextEdit> {
    let tokens = lex(FileId(0), src);
    let mut lines: Vec<std::ops::Range<usize>> = Vec::new();
    for t in tokens.iter().filter(|t| t.kind == K::Account) {
        let a = t.text(src);
        if a == old || a.strip_prefix(old).is_some_and(|r| r.starts_with(':')) {
            let l = lines_of(src, t.span.start as usize, t.span.end as usize);
            if lines.last() != Some(&l) {
                lines.push(l);
            }
        }
    }
    lines
        .into_iter()
        .map(|l| {
            let line = &src[l.clone()];
            let mut renamed = String::with_capacity(line.len());
            let mut at = 0;
            for t in lex(FileId(0), line).iter().filter(|t| t.kind == K::Account) {
                let a = t.text(line);
                if a == old || a.strip_prefix(old).is_some_and(|r| r.starts_with(':')) {
                    renamed.push_str(&line[at..t.span.start as usize]);
                    renamed.push_str(new);
                    renamed.push_str(&a[old.len()..]);
                    at = t.span.end as usize;
                }
            }
            renamed.push_str(&line[at..]);
            // a posting or a directive line stands alone for formatting; a metadata line keeps its indent
            let first = lex(FileId(0), &renamed)
                .into_iter()
                .find(|t| !matches!(t.kind, K::Indent | K::Whitespace))
                .map(|t| t.kind);
            if matches!(first, Some(K::Account | K::Date | K::Flag | K::Asterisk)) {
                let formatted = format(&renamed, style);
                if !renamed.ends_with('\n') {
                    renamed = formatted.trim_end_matches('\n').to_owned();
                } else {
                    renamed = formatted;
                }
            }
            TextEdit::replace(l, renamed)
        })
        .collect()
}

/// Renames the payee `old` to `new` on every transaction in `src`.
pub fn rename_payee(src: &str, old: &str, new: &str) -> Vec<TextEdit> {
    let parsed = parse(FileId(0), "", src);
    let mut out = Vec::new();
    for d in &parsed.directives {
        let adzuki_core::data::Kind::Transaction { payee: Some(p), .. } = &d.kind else {
            continue;
        };
        if p != old {
            continue;
        }
        // the payee is the first of the header's two strings
        let head = lines_of(src, d.span.start as usize, d.span.start as usize);
        let line = &src[head.clone()];
        if let Some(t) = lex(FileId(0), line)
            .into_iter()
            .find(|t| t.kind == K::String)
        {
            let r = t.span.range();
            out.push(TextEdit::replace(
                head.start + r.start..head.start + r.end,
                quoted(new),
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::apply;

    fn date(s: &str) -> Date {
        let (y, m, d) = adzuki_syntax::parse_date(s).unwrap();
        Date {
            year: y as u16,
            month: m as u8,
            day: d as u8,
        }
    }

    fn n(s: &str) -> Decimal {
        Decimal::from_literal(s).unwrap()
    }

    fn lunch(day: &str) -> NewTxn {
        NewTxn {
            payee: Some("Café \"Le\" \\ Coin".into()),
            tags: vec!["trip".into()],
            postings: vec![
                NewPosting {
                    account: "Assets:Cash".into(),
                    ..Default::default()
                },
                NewPosting {
                    account: "Expenses:Food".into(),
                    units: Some((n("12.50"), "CNY".into())),
                    ..Default::default()
                },
            ],
            ..NewTxn::new(date(day), "Lunch")
        }
    }

    #[test]
    fn renders_in_order_escaped_and_aligned() {
        let text = render(&lunch("2024-01-02"), Style::default());
        let want = format!(
            "2024-01-02 * \"Café \\\"Le\\\" \\\\ Coin\" \"Lunch\" #trip\n  Expenses:Food{}12.50 CNY\n  Assets:Cash\n",
            " ".repeat(39)
        );
        assert_eq!(text, want);
        // reads back as written
        let p = parse(FileId(0), "", &text);
        assert!(p.errors.is_empty());
        let adzuki_core::data::Kind::Transaction { payee, .. } = &p.directives[0].kind else {
            panic!()
        };
        assert_eq!(payee.as_deref(), Some("Café \"Le\" \\ Coin"));
    }

    #[test]
    fn money_in_before_money_out() {
        let t = NewTxn {
            postings: vec![
                NewPosting {
                    account: "Assets:Bank".into(),
                    units: Some((-n("5"), "CNY".into())),
                    ..Default::default()
                },
                NewPosting {
                    account: "Expenses:Fee".into(),
                    units: Some((n("1"), "CNY".into())),
                    ..Default::default()
                },
                NewPosting {
                    account: "Assets:Cash".into(),
                    ..Default::default()
                },
            ],
            ..NewTxn::new(date("2024-01-02"), "Move")
        };
        let text = render(&t, Style::default());
        let accounts: Vec<&str> = text
            .lines()
            .skip(1)
            .map(|l| l.split_whitespace().next().unwrap())
            .collect();
        assert_eq!(accounts, ["Expenses:Fee", "Assets:Cash", "Assets:Bank"]);
    }

    #[test]
    fn inserts_in_date_order() {
        let src = "option \"title\" \"t\"\n\n2024-01-01 open Assets:Cash\n\n2024-01-05 * \"x\"\n  Assets:Cash 1 CNY\n  Equity:Opening\n";
        let text = render(&lunch("2024-01-02"), Style::default());
        let out = apply(src, &[insert_dated(src, date("2024-01-02"), &text)]);
        assert_eq!(
            out,
            format!(
                "option \"title\" \"t\"\n\n2024-01-01 open Assets:Cash\n\n{text}\n2024-01-05 * \"x\"\n  Assets:Cash 1 CNY\n  Equity:Opening\n"
            )
        );
        // later than everything: at the end; same day: after that day's entries
        let out = apply(
            src,
            &[insert_dated(
                src,
                date("2024-01-05"),
                "2024-01-05 note Assets:Cash \"n\"\n",
            )],
        );
        assert!(
            out.ends_with("  Equity:Opening\n\n2024-01-05 note Assets:Cash \"n\"\n"),
            "{out}"
        );
        // earlier than everything: before the first entry, options stay first
        let out = apply(
            src,
            &[insert_dated(
                src,
                date("2023-01-01"),
                "2023-01-01 open Assets:Bank\n",
            )],
        );
        assert!(
            out.starts_with("option \"title\" \"t\"\n\n2023-01-01 open Assets:Bank\n\n2024-01-01"),
            "{out}"
        );
        assert_eq!(
            apply("", &[insert_dated("", date("2024-01-01"), "x\n")]),
            "x\n"
        );
        assert_eq!(
            apply("; c", &[insert_dated("; c", date("2024-01-01"), "x\n")]),
            "; c\n\nx\n"
        );
    }

    #[test]
    fn deletes_without_leaving_a_double_gap() {
        let src = "2024-01-01 open A:B\n\n2024-01-02 open A:C\n\n2024-01-03 open A:D\n";
        let mid = src.find("2024-01-02").unwrap();
        assert_eq!(
            apply(src, &[delete(src, mid..mid + 19)]),
            "2024-01-01 open A:B\n\n2024-01-03 open A:D\n"
        );
        let last = src.find("2024-01-03").unwrap();
        assert_eq!(
            apply(src, &[delete(src, last..src.len() - 1)]),
            "2024-01-01 open A:B\n\n2024-01-02 open A:C\n"
        );
        assert_eq!(
            apply(src, &[delete(src, 0..19)]),
            "2024-01-02 open A:C\n\n2024-01-03 open A:D\n"
        );
    }

    #[test]
    fn renames_accounts_and_their_children_and_realigns() {
        let src = "2024-01-01 open Assets:Cash\n2024-01-01 open Assets:CashBox\n\n2024-01-02 *\n  Assets:Cash:Wallet                                 1.00 CNY\n  Equity:Opening\n    acct: Assets:Cash\n";
        let out = apply(
            src,
            &rename_account(src, "Assets:Cash", "Assets:Money", Style::default()),
        );
        assert!(out.contains("open Assets:Money\n2024-01-01 open Assets:CashBox\n"));
        assert!(out.contains("\n    acct: Assets:Money\n"));
        let posting = out.lines().find(|l| l.contains("Wallet")).unwrap();
        assert_eq!(posting.find(" CNY"), Some(59));
    }

    #[test]
    fn renames_an_account_in_chinese() {
        let src = "2024-01-01 open Assets:银行\n2024-01-02 close Assets:银行";
        let out = apply(
            src,
            &rename_account(src, "Assets:银行", "Assets:现金", Style::default()),
        );
        assert_eq!(
            out,
            "2024-01-01 open Assets:现金\n2024-01-02 close Assets:现金"
        );
    }

    #[test]
    fn renames_payees_only() {
        let src = "2024-01-02 * \"Shop\" \"Shop\"\n  A:B 1 CNY\n  A:C\n2024-01-03 * \"Shop\"\n  A:B 1 CNY\n  A:C\n";
        let out = apply(src, &rename_payee(src, "Shop", "Store \"1\""));
        assert!(out.starts_with("2024-01-02 * \"Store \\\"1\\\"\" \"Shop\"\n"));
        assert!(out.contains("2024-01-03 * \"Shop\"\n"));
    }

    fn span_of(src: &str, i: usize) -> std::ops::Range<usize> {
        parse(FileId(0), "", src).directives[i].span.range()
    }

    #[test]
    fn edits_keep_a_files_line_endings() {
        let lf = "2021-01-01 open Assets:A\n\n2021-01-02 * \"a\"\n  Assets:A  1 EUR\n  Assets:A\n\n2021-01-05 close Assets:A\n";
        let crlf = lf.replace('\n', "\r\n");
        let day = date("2021-01-03");
        let entry = "2021-01-03 note Assets:A \"x\"\n";
        type Edit = fn(&str, Date, &str) -> TextEdit;
        let all: [Edit; 5] = [
            |s, d, t| insert_dated(s, d, t),
            |s, _, _| delete(s, span_of(s, 1)),
            |s, _, _| delete(s, span_of(s, 2)),
            |s, _, t| change(s, span_of(s, 1), t),
            |s, _, _| add_metadata(s, span_of(s, 1), "document", "x.pdf"),
        ];
        for (i, f) in all.iter().enumerate() {
            let a = apply(lf, &[f(lf, day, entry)]);
            let b = apply(&crlf, &[f(&crlf, day, entry)]);
            assert_eq!(a.replace('\n', "\r\n"), b, "edit {i}");
        }
        let moved = move_to_date(&crlf, span_of(&crlf, 1), date("2021-02-01"));
        let out = apply(&crlf, &moved.edits);
        assert!(out[moved.start..].starts_with("2021-01-02 *"), "{out:?}");
        assert!(!out.replace("\r\n", "").contains(['\r', '\n']));
    }

    #[test]
    fn metadata_goes_under_the_head_with_a_key_of_its_own() {
        let src = "2021-01-02 * \"two\nlines\"\n  document: \"a\"\n  Assets:A  1 EUR\n  Assets:B";
        let once = apply(
            src,
            &[add_metadata(src, span_of(src, 0), "document", "b \"c\"")],
        );
        let head =
            "2021-01-02 * \"two\nlines\"\n  document-2: \"b \\\"c\\\"\"\n  document: \"a\"\n";
        assert!(once.starts_with(head), "{once}");
        let src = "2021-01-02 open Assets:A";
        let once = apply(src, &[add_metadata(src, span_of(src, 0), "document", "a")]);
        assert_eq!(once, "2021-01-02 open Assets:A\n  document: \"a\"\n");
    }
}

#[cfg(test)]
mod props {
    use proptest::prelude::*;

    use super::*;
    use crate::text::apply;

    fn txn() -> impl Strategy<Value = NewTxn> {
        (
            1u8..=28,
            "[a-zA-Z \"\\\\é]{0,8}",
            1u32..100_000,
            prop::bool::ANY,
        )
            .prop_map(|(day, narration, cents, payee)| NewTxn {
                payee: payee.then(|| narration.chars().rev().collect()),
                postings: vec![
                    NewPosting {
                        account: "Assets:Cash".into(),
                        ..Default::default()
                    },
                    NewPosting {
                        account: "Expenses:Food".into(),
                        units: Some((Decimal::new(false, u128::from(cents), -2), "CNY".into())),
                        ..Default::default()
                    },
                ],
                ..NewTxn::new(
                    Date {
                        year: 2024,
                        month: 1,
                        day,
                    },
                    narration,
                )
            })
    }

    /// Each entry's text, in file order.
    fn entries(src: &str) -> Vec<(Date, String)> {
        let p = parse(FileId(0), "", src);
        assert!(p.errors.is_empty(), "{:?}\n{src}", p.errors);
        let mut v: Vec<_> = p
            .directives
            .iter()
            .map(|d| {
                (
                    d.span.start,
                    d.date,
                    src[lines_of(src, d.span.start as usize, d.span.end as usize)].to_owned(),
                )
            })
            .collect();
        v.sort_by_key(|x| x.0);
        v.into_iter().map(|(_, d, t)| (d, t)).collect()
    }

    proptest! {
        #[test]
        fn adds_in_date_order_and_deletes_cleanly(txns in prop::collection::vec(txn(), 1..20), pick in any::<prop::sample::Index>()) {
            let mut src = String::from("option \"title\" \"t\"\n");
            let mut texts = Vec::new();
            for t in &txns {
                let text = render(t, Style::default());
                let before = entries(&src);
                src = apply(&src, &[insert_dated(&src, t.date, &text)]);
                let after = entries(&src);
                // the new entry is the only change, after every entry dated on or before it
                let i = after.iter().position(|e| e.1 == text).unwrap();
                prop_assert_eq!(after.len(), before.len() + 1);
                prop_assert!(after[..i].iter().all(|e| e.0 <= t.date) && after[i + 1..].iter().all(|e| e.0 > t.date));
                texts.push(text);
            }
            prop_assert_eq!(crate::format(&src, Style::default()), src.clone());
            prop_assert!(!src.contains("\n\n\n"));

            let all = entries(&src);
            let k = pick.index(all.len());
            let p = parse(FileId(0), "", &src);
            let mut spans: Vec<_> = p.directives.iter().map(|d| d.span).collect();
            spans.sort_by_key(|s| s.start);
            let gone = apply(&src, &[delete(&src, spans[k].range())]);
            let mut want = all.clone();
            want.remove(k);
            prop_assert_eq!(entries(&gone), want);
            prop_assert!(!gone.contains("\n\n\n") && !gone.starts_with('\n'), "{}", gone);
        }

        #[test]
        fn strings_read_back(s in "\\PC*") {
            prop_assert_eq!(adzuki_syntax::unescape(&quoted(&s)), s);
        }
    }

    proptest! {
        #[test]
        fn moves_keep_every_entry_and_land_in_date_order(txns in prop::collection::vec(txn(), 1..15), pick in any::<prop::sample::Index>(), day in 1u8..=28) {
            let mut src = String::new();
            for t in &txns {
                src = apply(&src, &[insert_dated(&src, t.date, &render(t, Style::default()))]);
            }
            let p = parse(FileId(0), "", &src);
            let mut spans: Vec<_> = p.directives.iter().map(|d| d.span.range()).collect();
            spans.sort_by_key(|s| s.start);
            let span = spans[pick.index(spans.len())].clone();
            let date = Date { year: 2024, month: 1, day };
            // the entry with its new date, moved to where that date goes
            let old = entry_text(&src, span.clone());
            let text = format!("{}{}", date, &old[10..]);
            let changed = apply(&src, &[change(&src, span.clone(), &text)]);
            let moved = move_to_date(&changed, span.start..span.start + text.len() - 1, date);
            let out = apply(&changed, &moved.edits);
            prop_assert!(out[moved.start..].starts_with(&text), "{out}");
            let mut want: Vec<String> = entries(&changed).into_iter().map(|e| e.1).collect();
            let got = entries(&out);
            let mut have: Vec<String> = got.iter().map(|e| e.1.clone()).collect();
            want.sort();
            have.sort();
            prop_assert_eq!(want, have);
            let i = got.iter().position(|e| e.1 == text).unwrap();
            prop_assert!(got[..i].iter().all(|e| e.0 <= date) && got[i + 1..].iter().all(|e| e.0 > date), "{out}");
            prop_assert!(!out.contains("\n\n\n"));
        }
    }
}
