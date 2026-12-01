//! Parsing a changed file again from its last parse: only the entries around the change are parsed, and the rest is
//! moved into place. It gives up (`None`) wherever that might differ from parsing the whole file.

use adzuki_core::data::{Directive, Error, Kind, Meta};
use adzuki_core::display::DisplayPrecision;
use adzuki_core::{FileId, Span};

use super::{Parsed, parse};
use crate::lexer::{Token, TokenKind};

/// A file's last parse.
pub struct Prior<'a> {
    pub src: &'a str,
    pub tokens: &'a [Token],
    /// The span of each of its directives, in any order: [`Splice`] refers to them by index.
    pub spans: &'a [Span],
    pub errors: &'a [Error],
}

/// How a file's new parse is made from its last one.
pub struct Splice {
    pub tokens: Vec<Token>,
    /// The prior directives before the change, unchanged (indices into [`Prior::spans`]).
    pub kept: Vec<usize>,
    /// The prior directives after the change, to move with [`shift`]`(d, delta, line_delta)`.
    pub moved: Vec<usize>,
    pub delta: i64,
    pub line_delta: i64,
    /// The directives of the changed region, in place.
    pub new: Vec<Directive>,
    /// The amounts' fractional digits of the region as it was, and as it is.
    pub display: (DisplayPrecision, DisplayPrecision),
}

impl Splice {
    /// The new parse's [`Parsed::display`] from the prior one's.
    pub fn display(&self, prior: &DisplayPrecision) -> DisplayPrecision {
        let mut d = prior.clone();
        d.unmerge(&self.display.0);
        d.merge(&self.display.1);
        d
    }
}

/// Lines that change how the rest of the file parses (options, pushed tags and metadata) or what the file includes.
fn carries_state(kind: TokenKind) -> bool {
    use TokenKind as K;
    matches!(
        kind,
        K::Option | K::Pushtag | K::Poptag | K::Pushmeta | K::Popmeta | K::Include | K::Plugin
    )
}

/// `parse(file, filename, src)` from `old`, the parse of `old_src`, the same file before it changed.
pub fn reparse(
    file: FileId,
    filename: &str,
    old_src: &str,
    old: &Parsed,
    src: &str,
) -> Option<Parsed> {
    let spans: Vec<Span> = old.directives.iter().map(|d| d.span).collect();
    let prior = Prior {
        src: old_src,
        tokens: &old.tokens,
        spans: &spans,
        errors: &old.errors,
    };
    let s = splice(file, filename, &prior, src)?;
    let mut directives: Vec<Directive> =
        s.kept.iter().map(|&i| old.directives[i].clone()).collect();
    for &i in &s.moved {
        let mut d = old.directives[i].clone();
        shift(&mut d, s.delta, s.line_delta);
        directives.push(d);
    }
    let display = s.display(&old.display);
    directives.extend(s.new);
    directives.sort_by_key(Directive::sort_key);
    Some(Parsed {
        directives,
        errors: Vec::new(),
        options: old.options.clone(),
        display,
        tokens: s.tokens,
    })
}

/// How to parse `src`, the new text of `prior`'s file, by parsing only the entries around the change; `None` where
/// that might differ from parsing the whole file. The file's options stay as they were.
pub fn splice(file: FileId, filename: &str, prior: &Prior<'_>, src: &str) -> Option<Splice> {
    // after an error, recovery may reach past any boundary
    if !prior.errors.is_empty() || prior.tokens.iter().any(|t| carries_state(t.kind)) {
        return None;
    }
    let (old, new) = (prior.src.as_bytes(), src.as_bytes());
    let prefix = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let room = old.len().min(new.len()) - prefix;
    let suffix = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take(room)
        .take_while(|(a, b)| a == b)
        .count();
    let delta = new.len() as i64 - old.len() as i64;

    // Boundaries are dated lines: a date token at the start of a line always begins an entry. The region starts at
    // the last one before the change (text inserted right at a boundary may continue the entry before it) and ends at
    // the first one in the unchanged tail that is also a line start in the new text.
    let dated = |t: &Token| {
        t.kind == TokenKind::Date && (t.span.start == 0 || old[t.span.start as usize - 1] == b'\n')
    };
    let at = prior
        .tokens
        .partition_point(|t| (t.span.start as usize) < prefix);
    let start = prior.tokens[..at]
        .iter()
        .rev()
        .find(|t| dated(t))
        .map_or(0, |t| t.span.start as usize);
    let tail = old.len() - suffix;
    let end = prior.tokens[prior
        .tokens
        .partition_point(|t| (t.span.start as usize) < tail)..]
        .iter()
        .filter(|t| dated(t))
        .map(|t| t.span.start as usize)
        .find(|&e| {
            let n = (e as i64 + delta) as usize;
            n > start && new[n - 1] == b'\n'
        })
        .unwrap_or(old.len());
    let new_end = (end as i64 + delta) as usize;

    let region = parse(file, filename, &src[start..new_end]);
    if !region.errors.is_empty() || region.tokens.iter().any(|t| carries_state(t.kind)) {
        return None;
    }
    let lines_before = count_lines(&old[..start]);
    let line_delta =
        count_lines(&new[start..new_end]) as i64 - count_lines(&old[start..end]) as i64;

    let (mut kept, mut moved) = (Vec::new(), Vec::new());
    for (i, span) in prior.spans.iter().enumerate() {
        let r = span.range();
        if r.end <= start {
            kept.push(i);
        } else if r.start >= end {
            moved.push(i);
        } else if r.start < start || r.end > end {
            return None;
        }
    }
    let display = (
        parse(file, filename, &prior.src[start..end]).display,
        region.display,
    );
    let mut new_directives = region.directives;
    for d in &mut new_directives {
        shift(d, start as i64, i64::from(lines_before));
    }

    let mut tokens = Vec::with_capacity(prior.tokens.len() + region.tokens.len());
    tokens.extend(
        prior
            .tokens
            .iter()
            .take_while(|t| (t.span.end as usize) <= start),
    );
    tokens.extend(region.tokens.iter().map(|t| Token {
        kind: t.kind,
        span: moved_span(t.span, start as i64),
    }));
    let rest = prior
        .tokens
        .partition_point(|t| (t.span.start as usize) < end);
    tokens.extend(prior.tokens[rest..].iter().map(|t| Token {
        kind: t.kind,
        span: moved_span(t.span, delta),
    }));

    Some(Splice {
        tokens,
        kept,
        moved,
        delta,
        line_delta,
        new: new_directives,
        display,
    })
}

fn count_lines(b: &[u8]) -> u32 {
    b.iter().filter(|&&c| c == b'\n').count() as u32
}

fn moved_span(s: Span, by: i64) -> Span {
    Span {
        file: s.file,
        start: (i64::from(s.start) + by) as u32,
        end: (i64::from(s.end) + by) as u32,
    }
}

fn relined(m: &mut Meta, by: i64) {
    m.line = (i64::from(m.line) + by) as u32;
}

/// Moves a directive `by` bytes and `lines` lines.
pub fn shift(d: &mut Directive, by: i64, lines: i64) {
    d.span = moved_span(d.span, by);
    relined(&mut d.meta, lines);
    if let Kind::Transaction { postings, .. } = &mut d.kind {
        for p in postings {
            p.span = moved_span(p.span, by);
            if let Some(m) = &mut p.meta {
                relined(m, lines);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(old: &str, new: &str) -> bool {
        let p = parse(FileId(0), "/f.bean", old);
        let Some(r) = reparse(FileId(0), "/f.bean", old, &p, new) else {
            return false;
        };
        let full = parse(FileId(0), "/f.bean", new);
        assert_eq!(
            format!("{:?}", r.directives),
            format!("{:?}", full.directives),
            "{new}"
        );
        assert_eq!(r.tokens, full.tokens, "{new}");
        assert_eq!(format!("{:?}", r.options), format!("{:?}", full.options));
        assert_eq!(r.display, full.display);
        true
    }

    const L: &str = "2024-01-01 open Assets:Cash\n\n2024-01-02 * \"a\"\n  Assets:Cash 1 CNY\n    kk: \"v\"\n  Equity:X\n\n2024-01-03 * \"b\"\n  Assets:Cash 2 CNY\n  Equity:X\n2024-01-04 price A 1 CNY\n";

    #[test]
    fn splices_edits() {
        for (from, to) in [
            ("2 CNY", "20 CNY"),
            ("\"a\"", "\"aa\"\n  Assets:Y 1 CNY"),
            ("\n\n2024-01-03", "\n2024-01-03"),
            (
                "Equity:X\n2024-01-04",
                "Equity:X\n  Assets:Z 0 CNY\n2024-01-04",
            ),
            ("2024-01-01 open Assets:Cash\n", ""),
            (
                "price A 1 CNY\n",
                "price A 1 CNY\n2024-02-01 note Assets:Cash \"n\"\n",
            ),
        ] {
            assert!(check(L, &L.replacen(from, to, 1)), "{from:?} -> {to:?}");
        }
    }

    #[test]
    fn gives_up_where_a_splice_could_differ() {
        assert!(!check(L, &L.replacen("\"b\"", "\"b", 1)), "an open string");
        assert!(
            !check(L, &L.replacen("2 CNY", "2 CNY CNY", 1)),
            "a syntax error"
        );
        assert!(
            !check(
                &format!("pushtag #t\n{L}poptag #t\n"),
                &format!("pushtag #t\n{}poptag #t\n", L.replacen("2 CNY", "3 CNY", 1))
            ),
            "pushed tags"
        );
    }

    use proptest::prelude::*;

    fn piece() -> impl Strategy<Value = &'static str> {
        prop::sample::select(vec![
            "2024-01-05 * \"x\"\n  Assets:Cash 5 CNY\n  Equity:X\n",
            "2023-12-31 balance Assets:Cash 0 CNY\n",
            "\n",
            "  Assets:Q 1 CNY\n",
            "    kk: \"v\"\n",
            "\"",
            "; c\n",
            "2024-01-0",
            "* heading\n",
            "2024-01-06 note Assets:Cash \"multi\nline\"\n",
            " ",
            "pushtag #t\n",
            "option \"title\" \"t\"\n",
        ])
    }

    /// Pieces that keep a file well formed.
    fn clean() -> impl Strategy<Value = &'static str> {
        prop::sample::select(vec![
            "2024-01-05 * \"x\"\n  Assets:Cash 5 CNY\n  Equity:X\n",
            "2023-12-31 balance Assets:Cash 0 CNY\n",
            "\n",
            "; c\n",
            "* heading\n",
            "2024-01-06 note Assets:Cash \"multi\nline\"\n",
            "2024-01-07 * \"y\"\n  kk: 1\n  Assets:Cash 1 CNY\n    kk: \"v\"\n  Equity:X\n",
        ])
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 2000, ..ProptestConfig::default() })]
        #[test]
        fn a_splice_equals_a_full_parse(
            base in prop::collection::vec(clean(), 0..12),
            at in any::<prop::sample::Index>(),
            cut in 0usize..30,
            put in prop::collection::vec(piece(), 0..3),
            whole_lines in any::<bool>(),
        ) {
            let old = format!("{L}{}", base.concat());
            let a = at.index(old.len() + 1);
            let a = (0..=a).rev().find(|&i| old.is_char_boundary(i)).unwrap();
            let mut b = (a + cut).min(old.len());
            // half the edits replace whole lines, the way editors mostly change a ledger
            let (a, put) = if whole_lines {
                let a = old[..a].rfind('\n').map_or(0, |i| i + 1);
                b = old[b..].find('\n').map_or(old.len(), |i| b + i + 1);
                (a, put.into_iter().filter(|p| p.ends_with('\n')).collect())
            } else {
                (a, put)
            };
            let new = format!("{}{}{}", &old[..a], put.concat(), &old[b..]);
            let p = parse(FileId(0), "/f.bean", &old);
            if let Some(r) = reparse(FileId(0), "/f.bean", &old, &p, &new) {
                let full = parse(FileId(0), "/f.bean", &new);
                prop_assert_eq!(format!("{:?}", r.errors), format!("{:?}", full.errors));
                prop_assert_eq!(format!("{:?}", r.directives), format!("{:?}", full.directives));
                prop_assert_eq!(r.tokens, full.tokens);
                prop_assert_eq!(format!("{:?}", r.options), format!("{:?}", full.options));
                prop_assert_eq!(&r.display, &full.display);
            }
        }
    }
}
