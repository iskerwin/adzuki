//! adzuki's formatter. It changes whitespace only, so the ledger reads the same before and after:
//! - posting lines are indented 2 spaces, a posting's metadata 4, an entry's metadata 2;
//! - a plain amount (`-12.50 USD`) is right-aligned so its last digit is at `amount_column`, at least 2 spaces
//!   after the account (1 after a `balance` or `price` directive's head), with one space before the currency and
//!   one before what follows it (cost, price, comment);
//! - trailing spaces and tabs go, and the file ends with exactly one newline.
//!
//! Lines, their order and every other byte stay as they are. Columns count UTF-16 code units, as Ledger X does.

use adzuki_core::FileId;
use adzuki_syntax::{Token, TokenKind as K, lex};

use crate::text::{TextEdit, apply};

#[derive(Clone, Copy, Debug)]
pub struct Style {
    /// The column (1-based) of an amount's last digit.
    pub amount_column: usize,
}

impl Default for Style {
    fn default() -> Self {
        Self { amount_column: 59 }
    }
}

/// `src` formatted.
pub fn format(src: &str, style: Style) -> String {
    apply(src, &format_edits(src, style))
}

/// The edits that format `src`; none when it is already formatted.
pub fn format_edits(src: &str, style: Style) -> Vec<TextEdit> {
    let tokens = lex(FileId(0), src);
    let mut out = Vec::new();
    let mut in_posting = false;
    let mut start = 0;
    while start < tokens.len() {
        let end = tokens[start..]
            .iter()
            .position(|t| t.kind == K::Eol)
            .map_or(tokens.len(), |i| start + i);
        let line = Line {
            src,
            tokens: &tokens[start..end],
        };
        line.format(style, &mut in_posting, &mut out);
        start = end + 1;
    }
    end_of_file(src, &mut out);
    out.retain(|e| src[e.range.clone()] != e.text);
    out
}

struct Line<'a> {
    src: &'a str,
    tokens: &'a [Token],
}

impl Line<'_> {
    fn text(&self, i: usize) -> &str {
        self.tokens[i].text(self.src)
    }

    fn kind(&self, i: usize) -> Option<K> {
        self.tokens.get(i).map(|t| t.kind)
    }

    /// The first token at or after `i` that isn't whitespace.
    fn skip_ws(&self, i: usize) -> usize {
        (i..self.tokens.len())
            .find(|&j| self.tokens[j].kind != K::Whitespace)
            .unwrap_or(self.tokens.len())
    }

    fn set(&self, i: usize, text: impl Into<String>, out: &mut Vec<TextEdit>) {
        out.push(TextEdit::replace(self.tokens[i].span.range(), text));
    }

    fn format(&self, style: Style, in_posting: &mut bool, out: &mut Vec<TextEdit>) {
        let Some(first) = self.kind(0) else { return };
        let last_content = self.trailing(out);
        // a line of only spaces is about to be empty: it changes nothing, as an empty line doesn't
        if last_content == 0 {
            return;
        }
        match first {
            K::Indent => {
                let i = 1;
                let mut j = i;
                let flag = matches!(
                    self.kind(j),
                    Some(K::Flag | K::Asterisk | K::Capital | K::Hash)
                ) && self.kind(j + 1) == Some(K::Whitespace)
                    && self.kind(j + 2) == Some(K::Account);
                if flag {
                    j += 2;
                }
                match self.kind(j) {
                    Some(K::Account) => {
                        *in_posting = true;
                        self.set(0, "  ", out);
                        let mut left = String::from("  ");
                        if flag {
                            self.set(i + 1, " ", out);
                            left.push_str(self.text(i));
                            left.push(' ');
                        }
                        left.push_str(self.text(j));
                        self.amount(j + 1, width(&left), 2, style, last_content, out);
                    }
                    Some(K::Key) => self.set(0, if *in_posting { "    " } else { "  " }, out),
                    _ => {}
                }
            }
            K::Date => {
                *in_posting = false;
                let kw = self.skip_ws(1);
                let target = self.skip_ws(kw + 1);
                let head = matches!(
                    (self.kind(kw), self.kind(target)),
                    (Some(K::Balance), Some(K::Account)) | (Some(K::Price), Some(K::Currency))
                );
                if head && kw == 2 && target == kw + 2 {
                    self.set(1, " ", out);
                    self.set(kw + 1, " ", out);
                    let left = width(self.text(0))
                        + 1
                        + width(self.text(kw))
                        + 1
                        + width(self.text(target));
                    self.amount(target + 1, left, 1, style, last_content, out);
                }
            }
            _ => *in_posting = false,
        }
    }

    /// Aligns a plain amount starting with the whitespace token `ws`, after `left` columns of text.
    fn amount(
        &self,
        ws: usize,
        left: usize,
        min_pad: usize,
        style: Style,
        last_content: usize,
        out: &mut Vec<TextEdit>,
    ) {
        if self.kind(ws) != Some(K::Whitespace) {
            return;
        }
        let mut n = ws + 1;
        let mut num = String::new();
        if self.kind(n) == Some(K::Minus) {
            num.push('-');
            n += 1;
        }
        if self.kind(n) != Some(K::Number) {
            return;
        }
        num.push_str(self.text(n));
        // a plain number: the currency comes next, after whitespace (anything else is an expression or a tolerance)
        if self.kind(n + 1) != Some(K::Whitespace)
            || !matches!(self.kind(n + 2), Some(K::Currency | K::Capital))
        {
            return;
        }
        let pad = style
            .amount_column
            .saturating_sub(left + width(&num))
            .max(min_pad);
        self.set(ws, " ".repeat(pad), out);
        self.set(n + 1, " ", out);
        let after = n + 3;
        if after < last_content && self.kind(after) == Some(K::Whitespace) {
            self.set(after, " ", out);
        }
    }

    /// Drops the trailing spaces and tabs of the line (keeping a `\r`); the index past its last content token.
    fn trailing(&self, out: &mut Vec<TextEdit>) -> usize {
        let mut last = self.tokens.len();
        while last > 0
            && self.tokens[last - 1].kind == K::Whitespace
            && !self.text(last - 1).contains('\r')
        {
            out.push(TextEdit::replace(self.tokens[last - 1].span.range(), ""));
            last -= 1;
        }
        if last > 0 {
            let t = self.tokens[last - 1];
            let text = t.text(self.src);
            let (body, cr) = text.strip_suffix('\r').map_or((text, ""), |b| (b, "\r"));
            let kept = if t.kind == K::Whitespace {
                ""
            } else {
                body.trim_end_matches([' ', '\t'])
            };
            if kept.len() != body.len() && (t.kind.is_trivia() || t.kind == K::Whitespace) {
                out.push(TextEdit::replace(t.span.range(), format!("{kept}{cr}")));
            }
        }
        last
    }
}

/// Exactly one newline at the end of a file that has any content.
fn end_of_file(src: &str, out: &mut Vec<TextEdit>) {
    let body = src.trim_end_matches(['\n', '\r', ' ', '\t']);
    if body.is_empty() {
        return;
    }
    let nl = if src.contains("\r\n") { "\r\n" } else { "\n" };
    // edits of the last line's trailing whitespace are folded into this one
    let start = out
        .iter()
        .filter(|e| e.range.end > body.len())
        .map(|e| e.range.start)
        .min()
        .unwrap_or(body.len())
        .min(body.len());
    out.retain(|e| e.range.end <= start);
    out.push(TextEdit::replace(
        start..src.len(),
        format!("{}{nl}", &src[start..body.len()]),
    ));
}

fn width(s: &str) -> usize {
    s.encode_utf16().count()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fmt(s: &str) -> String {
        format(s, Style::default())
    }

    #[test]
    fn aligns_amounts_at_column_59() {
        let src = "2024-01-02 * \"Shop\" \"Lunch\"\n    Expenses:Food   12.50   CNY\n\tAssets:Cash -12.50 CNY ; paid\n";
        let want = format!(
            "2024-01-02 * \"Shop\" \"Lunch\"\n  Expenses:Food{}12.50 CNY\n  Assets:Cash{}-12.50 CNY ; paid\n",
            " ".repeat(39),
            " ".repeat(40)
        );
        assert_eq!(fmt(src), want);
        for line in want.lines().skip(1) {
            assert_eq!(line.find(" CNY").unwrap(), 59);
        }
    }

    #[test]
    fn leaves_expressions_and_missing_amounts_alone() {
        let src = "2024-01-02 *\n  Expenses:Food     (10 + 2.5) CNY\n  Assets:Cash\n";
        assert_eq!(fmt(src), src);
    }

    #[test]
    fn indents_metadata_by_owner() {
        let src = "2024-01-02 *\n    id: \"1\"\n  Expenses:Food 1 CNY\n      note: \"x\"\n  Assets:Cash\n";
        let out = fmt(src);
        assert!(out.contains("\n  id: \"1\"\n"));
        assert!(out.contains("\n    note: \"x\"\n"));
    }

    #[test]
    fn a_line_of_spaces_is_an_empty_line() {
        let src = "2024-01-02 *\n  Expenses:Food 1 CNY\n   \n      id: \"x\"\n";
        let once = fmt(src);
        assert!(once.contains("\n\n    id: \"x\"\n"), "{once}");
        assert_eq!(fmt(&once), once);
    }

    #[test]
    fn aligns_balance_and_price() {
        let out =
            fmt("2024-01-02  balance   Assets:Cash  -1.00 CNY\n2024-01-02 price USD 7.1 CNY\n");
        for l in out.lines() {
            assert_eq!(l.find(" CNY").unwrap(), 59, "{l}");
        }
    }

    #[test]
    fn flags_and_long_accounts() {
        let long = "Assets:Bank:Checking:AVeryLongAccountNameThatPassesTheColumn";
        let out = fmt(&format!(
            "2024-01-02 *\n  !   {long} 1 CNY\n  Assets:Cash\n"
        ));
        assert!(out.contains(&format!("\n  ! {long}  1 CNY\n")), "{out}");
    }

    #[test]
    fn trailing_whitespace_and_the_last_newline() {
        assert_eq!(
            fmt("option \"title\" \"x\"   \n; note  \t\n\n\n"),
            "option \"title\" \"x\"\n; note\n"
        );
        assert_eq!(fmt("option \"title\" \"x\""), "option \"title\" \"x\"\n");
        assert_eq!(fmt("a\r\nb  \r\n"), "a\r\nb\r\n");
        assert_eq!(fmt(""), "");
    }

    #[test]
    fn wide_characters_count_as_ledger_x_counts_them() {
        let out = fmt("2024-01-02 *\n  Expenses:餐饮 12 CNY\n  Assets:Cash\n");
        let l = out.lines().nth(1).unwrap();
        assert_eq!(l.split(" CNY").next().unwrap().encode_utf16().count(), 59);
    }
}

#[cfg(test)]
mod props {
    use adzuki_syntax::TokenKind as K;
    use proptest::prelude::*;

    use super::*;

    /// The tokens that carry meaning, with their text: formatting must keep them exactly.
    fn meaning(src: &str) -> Vec<(K, String)> {
        lex(FileId(0), src)
            .into_iter()
            .filter(|t| !matches!(t.kind, K::Whitespace | K::Indent) && !t.kind.is_trivia())
            .map(|t| (t.kind, t.text(src).to_owned()))
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .skip_while(|(k, _)| *k == K::Eol)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect()
    }

    fn ws() -> impl Strategy<Value = String> {
        prop::sample::select(vec!["", " ", "  ", "\t", "    ", " \t "]).prop_map(str::to_owned)
    }

    fn line() -> impl Strategy<Value = String> {
        let body = prop::sample::select(vec![
            "2024-01-02 * \"A\" \"B\"",
            "2024-01-02 balance Assets:Cash -1.50 CNY",
            "2024-01-02 price USD 7.1 CNY",
            "2024-01-02 open Assets:Cash",
            "Expenses:Food 12.50 CNY",
            "! Assets:Cash -12.50 CNY ; c",
            "Assets:Stock 2 AAPL {100 USD} @ 101 USD",
            "Assets:Cash (1 + 2) CNY",
            "Assets:Cash",
            "Assets:费用:餐饮 3 CNY",
            "id: \"x\"",
            "; comment",
            "",
        ]);
        (ws(), body, ws(), ws())
            .prop_map(|(a, b, c, d)| format!("{a}{}{c}{d}", b.replace(' ', &format!(" {c}"))))
    }

    proptest! {
        #[test]
        fn keeps_meaning_and_is_idempotent(lines in prop::collection::vec(line(), 0..30), end in ws()) {
            let src = lines.join("\n") + &end;
            let once = format(&src, Style::default());
            prop_assert_eq!(meaning(&src), meaning(&once));
            // lines stay where they are; only blank lines at the very end go
            prop_assert_eq!(src.trim_end().lines().count(), once.trim_end().lines().count());
            prop_assert_eq!(format(&once, Style::default()), once);
        }
    }
}
