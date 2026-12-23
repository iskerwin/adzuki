//! Text edits: the one way anything changes a ledger file.

use std::ops::Range;

/// Replace the bytes `range` of one file with `text`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextEdit {
    pub range: Range<usize>,
    pub text: String,
}

impl TextEdit {
    pub fn replace(range: Range<usize>, text: impl Into<String>) -> Self {
        Self {
            range,
            text: text.into(),
        }
    }

    pub fn insert(at: usize, text: impl Into<String>) -> Self {
        Self::replace(at..at, text)
    }

    /// How much longer the file gets.
    fn growth(&self) -> isize {
        self.text.len() as isize - (self.range.end - self.range.start) as isize
    }
}

/// `src` with `edits` applied. The edits must not overlap; their order doesn't matter.
///
/// # Panics
/// When two edits overlap, or one is outside `src` or not on a character boundary.
pub fn apply(src: &str, edits: &[TextEdit]) -> String {
    let mut sorted: Vec<&TextEdit> = edits.iter().collect();
    sorted.sort_by_key(|e| (e.range.start, e.range.end));
    for w in sorted.windows(2) {
        assert!(
            w[0].range.end <= w[1].range.start,
            "overlapping edits {:?} and {:?}",
            w[0].range,
            w[1].range
        );
    }
    let mut out = String::with_capacity(src.len());
    let mut at = 0;
    for e in sorted {
        out.push_str(&src[at..e.range.start]);
        out.push_str(&e.text);
        at = e.range.end;
    }
    out.push_str(&src[at..]);
    out
}

/// Where `span` is after `edits`: kept when no edit touches it, moved by the growth of the edits before it, `None`
/// when an edit changes any byte of it (an insertion exactly at either end does not).
pub fn shift(span: Range<usize>, edits: &[TextEdit]) -> Option<Range<usize>> {
    let mut by: isize = 0;
    for e in edits {
        let r = &e.range;
        let touches = if r.start == r.end {
            r.start > span.start && r.start < span.end
        } else {
            r.start < span.end && r.end > span.start
        };
        if touches {
            return None;
        }
        if r.end <= span.start {
            by += e.growth();
        }
    }
    let move_by = |x: usize| (x as isize + by) as usize;
    Some(move_by(span.start)..move_by(span.end))
}

/// `text` with the line endings `src` has: those of its first line, `\n` without one.
pub fn in_endings_of(src: &str, text: &str) -> String {
    let text = text.replace("\r\n", "\n");
    match src.find('\n') {
        Some(i) if src[..i].ends_with('\r') => text.replace('\n', "\r\n"),
        _ => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn applies_in_any_order() {
        let edits = [
            TextEdit::replace(6..11, "there"),
            TextEdit::insert(0, ">> "),
        ];
        assert_eq!(apply("hello world", &edits), ">> hello there");
    }

    #[test]
    #[should_panic(expected = "overlapping")]
    fn refuses_overlaps() {
        apply(
            "abcdef",
            &[TextEdit::replace(0..3, "x"), TextEdit::replace(2..4, "y")],
        );
    }

    #[test]
    fn shifts_spans_the_edits_leave_alone() {
        let edits = [TextEdit::insert(0, "123"), TextEdit::replace(20..22, "")];
        assert_eq!(shift(5..10, &edits), Some(8..13));
        assert_eq!(shift(30..35, &edits), Some(31..36));
        assert_eq!(shift(18..21, &edits), None);
        // an insertion at an end leaves the span's own bytes as they were
        assert_eq!(shift(0..4, &[TextEdit::insert(4, "x")]), Some(0..4));
        assert_eq!(shift(4..8, &[TextEdit::insert(4, "x")]), Some(5..9));
        assert_eq!(shift(4..8, &[TextEdit::insert(6, "x")]), None);
    }
}
