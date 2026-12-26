//! Positions: adzuki's spans are byte offsets; a client counts a line's characters in UTF-8 bytes or UTF-16 code
//! units, whichever the two agreed on (`positionEncoding`).

use lsp_types::{Position, Range};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    Utf16,
}

/// A text's lines, to turn byte offsets into positions and back.
pub struct Lines<'a> {
    text: &'a str,
    /// The byte offset each line starts at.
    starts: std::borrow::Cow<'a, [usize]>,
}

/// The byte offset each line of `text` starts at.
pub fn line_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0];
    starts.extend(text.match_indices('\n').map(|(i, _)| i + 1));
    starts
}

/// `starts` (a text's [`line_starts`]) after the text's `bytes` are replaced with `new`: the starts before them stay,
/// those inside go, `new`'s own come in, and those after move by the change in length.
pub fn splice_starts(starts: &mut Vec<usize>, bytes: std::ops::Range<usize>, new: &str) {
    let first = starts.partition_point(|&s| s <= bytes.start);
    let last = starts.partition_point(|&s| s <= bytes.end);
    let grown = new.len() as isize - bytes.len() as isize;
    let inserted = new.match_indices('\n').map(|(i, _)| bytes.start + i + 1);
    let after: Vec<usize> = starts[last..]
        .iter()
        .map(|&s| (s as isize + grown) as usize)
        .collect();
    starts.truncate(first);
    starts.extend(inserted);
    starts.extend(after);
}

impl<'a> Lines<'a> {
    pub fn new(text: &'a str) -> Self {
        Self {
            text,
            starts: line_starts(text).into(),
        }
    }

    /// With the line starts already counted ([`line_starts`] of `text`).
    pub fn with_starts(text: &'a str, starts: &'a [usize]) -> Self {
        Self {
            text,
            starts: starts.into(),
        }
    }

    /// The position of byte `offset` (clamped to the text, and back to a character's start).
    pub fn position(&self, offset: usize, e: Encoding) -> Position {
        let mut offset = offset.min(self.text.len());
        while !self.text.is_char_boundary(offset) {
            offset -= 1;
        }
        let line = self.starts.partition_point(|&s| s <= offset) - 1;
        let before = &self.text[self.starts[line]..offset];
        let character = match e {
            Encoding::Utf8 => before.len(),
            Encoding::Utf16 => before.encode_utf16().count(),
        };
        Position::new(line as u32, character as u32)
    }

    pub fn range(&self, bytes: std::ops::Range<usize>, e: Encoding) -> Range {
        Range::new(self.position(bytes.start, e), self.position(bytes.end, e))
    }

    /// The byte offset of `p`: past a line's end, its end (before the newline); past the last line, the text's end.
    pub fn offset(&self, p: Position, e: Encoding) -> usize {
        let Some(&start) = self.starts.get(p.line as usize) else {
            return self.text.len();
        };
        let end = self
            .starts
            .get(p.line as usize + 1)
            .map_or(self.text.len(), |&n| n - 1);
        let line = &self.text[start..end];
        let mut units = 0usize;
        for (i, c) in line.char_indices() {
            if units >= p.character as usize {
                return start + i;
            }
            units += match e {
                Encoding::Utf8 => c.len_utf8(),
                Encoding::Utf16 => c.len_utf16(),
            };
        }
        end
    }

    /// The bytes of line `n`, without its newline.
    pub fn line(&self, n: usize) -> std::ops::Range<usize> {
        let start = self.starts.get(n).copied().unwrap_or(self.text.len());
        let end = self.starts.get(n + 1).map_or(self.text.len(), |&s| s - 1);
        start..end.max(start)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spliced_starts_equal_counted_ones() {
        let text = "a\nbb\n午饭\n\nccc";
        for (from, to, new) in [
            (0, 0, "x\n"),
            (2, 5, ""),
            (1, 11, "\n\n"),
            (8, 8, "y"),
            (text.len(), text.len(), "\nz"),
        ] {
            let mut starts = line_starts(text);
            splice_starts(&mut starts, from..to, new);
            let mut edited = text.to_owned();
            edited.replace_range(from..to, new);
            assert_eq!(starts, line_starts(&edited), "{from}..{to} {new:?}");
        }
    }

    #[test]
    fn chinese_and_an_emoji_in_both_encodings() {
        // "支出" is 3 bytes a character, 1 UTF-16 unit; "💰" 4 bytes, 2 units (a surrogate pair)
        let text = "2024-01-01 open Assets:Cash\n; 支出 💰 x\n";
        let l = Lines::new(text);
        let x = text.find('x').unwrap();
        assert_eq!(
            l.position(x, Encoding::Utf8),
            Position::new(1, 2 + 6 + 1 + 4 + 1)
        );
        assert_eq!(
            l.position(x, Encoding::Utf16),
            Position::new(1, 2 + 2 + 1 + 2 + 1)
        );
        for e in [Encoding::Utf8, Encoding::Utf16] {
            for (i, _) in text.char_indices() {
                assert_eq!(l.offset(l.position(i, e), e), i, "{e:?} at {i}");
            }
        }
        // inside a character: back to its start
        let money = text.find('💰').unwrap();
        assert_eq!(
            l.position(money + 2, Encoding::Utf16),
            l.position(money, Encoding::Utf16)
        );
        // past the line, its end; past the text, the end
        assert_eq!(
            l.offset(Position::new(0, 999), Encoding::Utf16),
            text.find('\n').unwrap()
        );
        assert_eq!(l.offset(Position::new(9, 0), Encoding::Utf8), text.len());
    }
}
