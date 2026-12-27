//! Small edits to one transaction: tags and links on its head, a posting's metadata, a posting's account. Everything
//! else in it stays as it is written.

use std::ops::Range;

use adzuki_core::FileId;
use adzuki_syntax::{Token, TokenKind as K, lex};

use crate::format::Style;
use crate::intent::{lines_of, quoted, rename_account};
use crate::text::{TextEdit, in_endings_of};

/// The lines of an entry, a string's breaks not counted as ends, each with its tokens; places are in `src`.
struct Lines<'a> {
    src: &'a str,
    at: usize,
    text: &'a str,
    lines: Vec<Vec<Token>>,
}

impl<'a> Lines<'a> {
    fn of(src: &'a str, span: Range<usize>) -> Self {
        let r = lines_of(src, span.start, span.end);
        let text = &src[r.clone()];
        let mut lines = vec![Vec::new()];
        for t in lex(FileId(0), text) {
            let end = t.kind == K::Eol;
            lines.last_mut().expect("there is one").push(t);
            if end {
                lines.push(Vec::new());
            }
        }
        lines.retain(|l| !l.is_empty());
        Self {
            src,
            at: r.start,
            text,
            lines,
        }
    }

    fn range(&self, t: &Token) -> Range<usize> {
        let r = t.span.range();
        self.at + r.start..self.at + r.end
    }

    /// The whole of a line, its end included.
    fn whole(&self, line: &[Token]) -> Range<usize> {
        self.range(&line[0]).start..self.range(&line[line.len() - 1]).end
    }

    /// What a line starts with, the indent aside.
    fn first(line: &[Token]) -> Option<&Token> {
        (line.iter()).find(|t| !matches!(t.kind, K::Indent | K::Whitespace))
    }

    /// The account of a line that is a posting.
    fn posting(&self, line: &[Token]) -> Option<&'a str> {
        let mut said = line.iter().filter(|t| t.kind != K::Whitespace);
        if said.next()?.kind != K::Indent {
            return None;
        }
        let first = said.next()?;
        let account = match first.kind {
            K::Account => first,
            K::Flag | K::Asterisk | K::Capital | K::Hash => said.next()?,
            _ => return None,
        };
        (account.kind == K::Account).then(|| account.text(self.text))
    }
}

/// The entry's postings as they are written: each account, and what follows it but for a comment.
pub fn postings(src: &str, span: Range<usize>) -> Vec<(String, String)> {
    let e = Lines::of(src, span);
    let trivia = |t: &&Token| !matches!(t.kind, K::Whitespace | K::Comment | K::Eol);
    let mut out = Vec::new();
    for line in &e.lines {
        let Some(account) = e.posting(line) else {
            continue;
        };
        let at = line.iter().find(|t| t.kind == K::Account);
        let last = line.iter().rfind(trivia);
        let amount = at
            .zip(last)
            .map_or("", |(a, z)| src[e.range(a).end..e.range(z).end].trim());
        out.push((account.to_owned(), amount.to_owned()));
    }
    out
}

/// The tags and links written on the entry, with their signs.
pub fn marks(src: &str, span: Range<usize>) -> Vec<String> {
    let e = Lines::of(src, span);
    let marked = |t: &&Token| matches!(t.kind, K::Tag | K::Link);
    (e.lines.iter().flatten().filter(marked))
        .map(|t| t.text(e.text).to_owned())
        .collect()
}

/// `marks` (`#tag`, `^link`) that the entry doesn't have yet, added at the end of its head, before a comment.
pub fn mark(src: &str, span: Range<usize>, marks: &[&str]) -> Option<TextEdit> {
    let e = Lines::of(src, span);
    let marked = |t: &&Token| matches!(t.kind, K::Tag | K::Link);
    let has: Vec<&str> = (e.lines.iter().flatten().filter(marked))
        .map(|t| t.text(e.text))
        .collect();
    let new: String = (marks.iter().filter(|m| !has.contains(m)))
        .map(|m| format!(" {m}"))
        .collect();
    if new.is_empty() {
        return None;
    }
    let trivia = |t: &&Token| !matches!(t.kind, K::Whitespace | K::Comment | K::Eol);
    let last = e.lines.first()?.iter().rfind(trivia)?;
    Some(TextEdit::insert(e.range(last).end, new))
}

/// `mark` taken off the entry, with the space before it; a line that said nothing else goes with it.
pub fn unmark(src: &str, span: Range<usize>, mark: &str) -> Vec<TextEdit> {
    let e = Lines::of(src, span);
    let mut out = Vec::new();
    for line in &e.lines {
        let is = |t: &Token| matches!(t.kind, K::Tag | K::Link) && t.text(e.text) == mark;
        let blank = |t: &Token| matches!(t.kind, K::Indent | K::Whitespace | K::Eol);
        if line.iter().any(is) && line.iter().all(|t| is(t) || blank(t)) {
            out.push(TextEdit::replace(e.whole(line), ""));
            continue;
        }
        for (i, t) in line.iter().enumerate().filter(|(_, t)| is(t)) {
            let r = e.range(t);
            let before = i.checked_sub(1).map(|i| &line[i]);
            let from = match before.filter(|b| b.kind == K::Whitespace) {
                Some(b) => e.range(b).start,
                None => r.start,
            };
            out.push(TextEdit::replace(from..r.end, ""));
        }
    }
    out
}

/// `key: "value"` on the posting at `posting`, in place of the one it has; none or an empty value takes it off.
pub fn set_posting_meta(
    src: &str,
    entry: Range<usize>,
    posting: Range<usize>,
    key: &str,
    value: Option<&str>,
) -> Option<TextEdit> {
    let e = Lines::of(src, entry);
    let at = (e.lines.iter()).position(|l| e.whole(l).contains(&posting.start))?;
    e.posting(&e.lines[at])?;
    let below = &e.lines[at + 1..];
    let meta = |l: &&Vec<Token>| {
        Lines::first(l).is_none_or(|t| matches!(t.kind, K::Key | K::Comment | K::Eol))
    };
    let own = below.iter().take_while(meta);
    let own: Vec<&Vec<Token>> = own
        .filter(|l| Lines::first(l).is_some_and(|t| t.kind == K::Key))
        .collect();
    let named = |l: &&&Vec<Token>| {
        let t = Lines::first(l).expect("a key");
        t.text(e.text).trim_end_matches(':') == key
    };
    let old = own.iter().find(named).map(|l| e.whole(l));
    let value = value.map(str::trim).filter(|v| !v.is_empty());
    match (old, value) {
        (None, None) => None,
        (Some(r), None) => Some(TextEdit::replace(r, "")),
        (Some(r), Some(v)) => {
            let line = &src[r.clone()];
            let said = own.iter().find(named).expect("it is there");
            let first = e.range(Lines::first(said)?).start - r.start;
            let end = &line[line.trim_end_matches(['\n', '\r']).len()..];
            let now = format!("{}{key}: {}{end}", &line[..first], quoted(v));
            (now != line).then(|| TextEdit::replace(r, now))
        }
        (None, Some(v)) => {
            let line = e.whole(&e.lines[at]);
            let text = &src[line.clone()];
            let indent = &text[..text.len() - text.trim_start_matches([' ', '\t']).len()];
            let lead = if text.ends_with('\n') { "" } else { "\n" };
            let new = format!("{lead}{indent}  {key}: {}\n", quoted(v));
            Some(TextEdit::insert(line.end, in_endings_of(src, &new)))
        }
    }
}

/// `key: value` on the entry itself, `value` as it is to stand there, in place of the one it has; `None` takes it off.
/// A new one goes under the entry's last own.
pub fn set_meta(
    src: &str,
    entry: Range<usize>,
    key: &str,
    value: Option<&str>,
) -> Option<TextEdit> {
    let e = Lines::of(src, entry);
    let head = e.whole(e.lines.first()?);
    let own = (e.lines[1..].iter())
        .take_while(|l| {
            Lines::first(l).is_none_or(|t| matches!(t.kind, K::Key | K::Comment | K::Eol))
        })
        .filter(|l| Lines::first(l).is_some_and(|t| t.kind == K::Key));
    let own: Vec<&Vec<Token>> = own.collect();
    let named = |l: &&&Vec<Token>| {
        let t = Lines::first(l).expect("a key");
        t.text(e.text).trim_end_matches(':') == key
    };
    let new = |v: &str| in_endings_of(src, &format!("  {key}: {v}\n"));
    match (own.iter().find(named), value) {
        (None, None) => None,
        (Some(l), None) => Some(TextEdit::replace(e.whole(l), "")),
        (Some(l), Some(v)) => {
            let first = e.range(Lines::first(l)?);
            let rest = l.iter().filter(|t| {
                let r = e.range(t);
                r.start >= first.end && !matches!(t.kind, K::Whitespace | K::Eol | K::Comment)
            });
            let ends = rest.map(|t| e.range(t).end).max().unwrap_or(first.end);
            let now = format!("{key}: {v}");
            (src[first.start..ends] != now).then(|| TextEdit::replace(first.start..ends, now))
        }
        (None, Some(v)) => {
            let at = own.last().map_or(head.end, |l| e.whole(l).end);
            let lead = if src[..at].ends_with('\n') { "" } else { "\n" };
            Some(TextEdit::insert(at, format!("{lead}{}", new(v))))
        }
    }
}

/// The comment after an entry's head.
pub fn head_comment(src: &str, entry: Range<usize>) -> Option<&str> {
    let e = Lines::of(src, entry);
    let t = e.lines.first()?.iter().find(|t| t.kind == K::Comment)?;
    Some(src[e.range(t)].trim_end())
}

/// The currencies and the booking method of an `open`, whose comment stays.
pub fn set_open(
    src: &str,
    entry: Range<usize>,
    currencies: &[String],
    booking: Option<&str>,
) -> Option<TextEdit> {
    let e = Lines::of(src, entry);
    let head = e.lines.first()?;
    let account = head.iter().find(|t| t.kind == K::Account)?;
    let from = e.range(account).end;
    let said = head.iter().filter(|t| {
        e.range(t).start >= from && !matches!(t.kind, K::Whitespace | K::Eol | K::Comment)
    });
    let to = said.map(|t| e.range(t).end).max().unwrap_or(from);
    let mut now = String::new();
    if !currencies.is_empty() {
        let column = from - e.at;
        now.push_str(&" ".repeat(56_usize.saturating_sub(column).max(1)));
        now.push_str(&currencies.join(","));
    }
    if let Some(b) = booking {
        now.push(' ');
        now.push_str(&quoted(b));
    }
    (src[from..to] != now).then(|| TextEdit::replace(from..to, now))
}

/// The entry's postings on `old` moved to `new`, their amounts lined up as they are written.
pub fn move_postings(
    src: &str,
    span: Range<usize>,
    old: &str,
    new: &str,
    style: Style,
) -> Vec<TextEdit> {
    let e = Lines::of(src, span);
    let mut out = Vec::new();
    for line in e.lines.iter().filter(|l| e.posting(l) == Some(old)) {
        let r = e.whole(line);
        for x in rename_account(&e.src[r.clone()], old, new, style) {
            let at = r.start + x.range.start..r.start + x.range.end;
            out.push(TextEdit::replace(at, x.text));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::apply;

    const SRC: &str = "2024-01-01 * \"A\" \"b\r\n; c\" #x ; note\r\n  ^only\r\n  ! Assets:Due  5 USD ; owed\r\n    ; why\r\n    voucher: \"无\"\r\n  Assets:Due  1 USD\r\n  Assets:Cash\r\n\r\n2024-01-02 * \"n\"\r\n";

    fn first() -> Range<usize> {
        0..SRC.find("\r\n\r\n").unwrap()
    }

    #[test]
    fn marks_come_and_go() {
        let e = mark(SRC, first(), &["#x", "#reimbursed", "^r-1", "^only"]).unwrap();
        let out = apply(SRC, &[e]);
        assert!(out.starts_with("2024-01-01 * \"A\" \"b\r\n; c\" #x #reimbursed ^r-1 ; note\r\n"));
        assert!(mark(SRC, first(), &["#x"]).is_none());
        let back = apply(&out, &unmark(&out, 0..60, "^r-1"));
        assert_eq!(apply(&back, &unmark(&back, 0..60, "#reimbursed")), SRC);
        assert_eq!(
            apply(SRC, &unmark(SRC, first(), "^only")),
            SRC.replace("  ^only\r\n", "")
        );
        assert!(unmark(SRC, first(), "^on").is_empty());
    }

    #[test]
    fn a_postings_metadata() {
        let p = |what: &str| {
            let at = SRC.find(what).unwrap();
            at..at + what.len()
        };
        let set = |post: Range<usize>, k: &str, v: Option<&str>| {
            set_posting_meta(SRC, first(), post, k, v).map(|e| apply(SRC, &[e]))
        };
        let a = p("! Assets:Due  5 USD");
        assert_eq!(
            set(a.clone(), "voucher", Some("发票")).unwrap(),
            SRC.replace("无", "发票")
        );
        assert_eq!(set(a.clone(), "voucher", Some("无")), None);
        assert_eq!(
            set(a.clone(), "voucher", None).unwrap(),
            SRC.replace("    voucher: \"无\"\r\n", "")
        );
        assert_eq!(set(a.clone(), "category", Some(" ")), None);
        assert_eq!(
            set(a, "category", Some("Expenses:Food")).unwrap(),
            SRC.replace(
                "; owed\r\n",
                "; owed\r\n    category: \"Expenses:Food\"\r\n"
            )
        );
        assert_eq!(
            set(p("Assets:Due  1 USD"), "voucher", Some("x")).unwrap(),
            SRC.replace("  1 USD\r\n", "  1 USD\r\n    voucher: \"x\"\r\n")
        );
    }

    #[test]
    fn postings_move() {
        let style = Style::default();
        let out = apply(
            SRC,
            &move_postings(SRC, first(), "Assets:Due", "Assets:Owed:Me", style),
        );
        assert_eq!(out.matches("Assets:Owed:Me").count(), 2);
        assert!(out.contains("  ! Assets:Owed:Me ") && out.contains("5 USD ; owed\r\n"));
        assert!(!out.contains("Assets:Due"));
        assert!(move_postings(SRC, first(), "Assets", "Assets:X", style).is_empty());
    }
}
