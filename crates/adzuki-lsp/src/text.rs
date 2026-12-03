//! What the server reads from a file's text: the token under the cursor, folding ranges, the outline, and the edits
//! of an account rename.

use std::ops::Range;

use adzuki_core::FileId;
use adzuki_syntax::{TokenKind, lex};

/// The token whose bytes hold `offset`, else the one that ends at it (the cursor just after a word): its kind and
/// bytes. Whitespace, indents and comments are no token here.
pub fn token_at(text: &str, offset: usize) -> Option<(TokenKind, Range<usize>)> {
    let start = text[..offset.min(text.len())]
        .rfind('\n')
        .map_or(0, |i| i + 1);
    let end = text[start..].find('\n').map_or(text.len(), |i| start + i);
    let line = &text[start..end];
    let tokens: Vec<(TokenKind, Range<usize>)> = lex(FileId(0), line)
        .into_iter()
        .filter(|t| !t.kind.is_trivia() && !matches!(t.kind, TokenKind::Indent | TokenKind::Eol))
        .map(|t| {
            (
                t.kind,
                start + t.span.start as usize..start + t.span.end as usize,
            )
        })
        .collect();
    let holding = tokens
        .iter()
        .find(|(_, r)| r.start <= offset && offset < r.end);
    holding
        .or_else(|| tokens.iter().find(|(_, r)| r.end == offset))
        .cloned()
}

/// An org-style heading (`* Title`, `** Sub`): its level, title, and the lines its section spans (to the line
/// before the next heading of its level or above).
#[derive(Debug, PartialEq, Eq)]
pub struct Heading {
    pub level: usize,
    pub title: String,
    pub lines: Range<usize>,
}

pub fn headings(text: &str) -> Vec<Heading> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out: Vec<Heading> = Vec::new();
    for (n, l) in lines.iter().enumerate() {
        let level = l.chars().take_while(|&c| c == '*').count();
        if level == 0 || !l[level..].starts_with(' ') {
            continue;
        }
        for h in out
            .iter_mut()
            .filter(|h| h.lines.end == usize::MAX && h.level >= level)
        {
            h.lines.end = n.saturating_sub(1).max(h.lines.start);
        }
        out.push(Heading {
            level,
            title: l[level..].trim().to_owned(),
            lines: n..usize::MAX,
        });
    }
    let last = lines.len().saturating_sub(1);
    for h in &mut out {
        if h.lines.end == usize::MAX {
            h.lines.end = last;
        }
        // a section ends at its last line with text
        while h.lines.end > h.lines.start && lines[h.lines.end].trim().is_empty() {
            h.lines.end -= 1;
        }
    }
    out
}

/// The edits that rename `old`, and every account under it, to `new` in `text`: each account token's bytes, and
/// no other byte.
pub fn rename_account(text: &str, old: &str, new: &str) -> Vec<(Range<usize>, String)> {
    lex(FileId(0), text)
        .into_iter()
        .filter(|t| t.kind == TokenKind::Account)
        .filter_map(|t| {
            let a = t.text(text);
            let rest = a.strip_prefix(old)?;
            (rest.is_empty() || rest.starts_with(':'))
                .then(|| (t.span.range(), format!("{new}{rest}")))
        })
        .collect()
}

/// Whether `name` is one account token.
pub fn is_account(name: &str) -> bool {
    let tokens = lex(FileId(0), name);
    tokens.len() == 1
        && tokens[0].kind == TokenKind::Account
        && tokens[0].span.range() == (0..name.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sections() {
        let text = "* 2024\n\n** 一月\n2024-01-01 open Assets:Cash\n\n** 二月\nx\n* 2025\ny\n\n";
        let h = headings(text);
        let got: Vec<(usize, &str, Range<usize>)> = h
            .iter()
            .map(|h| (h.level, h.title.as_str(), h.lines.clone()))
            .collect();
        assert_eq!(
            got,
            [
                (1, "2024", 0..6),
                (2, "一月", 2..3),
                (2, "二月", 5..6),
                (1, "2025", 7..8)
            ]
        );
    }

    #[test]
    fn rename_touches_only_the_accounts() {
        let text = "2024-01-01 open Assets:Cash\n2024-01-02 * \"Assets:Cash\"\n  Assets:Cash  1 CNY\n  Assets:Cashbox\n  Assets:Cash:Coins  -1 CNY ; Assets:Cash\n";
        let edits = rename_account(text, "Assets:Cash", "Assets:Wallet");
        let mut out = text.to_owned();
        for (r, t) in edits.iter().rev() {
            out.replace_range(r.clone(), t);
        }
        assert_eq!(
            out,
            "2024-01-01 open Assets:Wallet\n2024-01-02 * \"Assets:Cash\"\n  Assets:Wallet  1 CNY\n  Assets:Cashbox\n  Assets:Wallet:Coins  -1 CNY ; Assets:Cash\n"
        );
        assert!(is_account("Assets:Wallet"));
        assert!(!is_account("Assets:Wallet x"));
        assert!(!is_account("wallet"));
    }

    #[test]
    fn the_token_under_the_cursor() {
        let text = "2024-01-01 open Assets:Cash\n  Expenses:Food  1 CNY\n";
        let at = text.find("Food").unwrap();
        let (k, r) = token_at(text, at).unwrap();
        assert_eq!((k, &text[r]), (TokenKind::Account, "Expenses:Food"));
        let end = text.find("Cash").unwrap() + 4;
        assert_eq!(
            token_at(text, end).map(|(k, _)| k),
            Some(TokenKind::Account)
        );
    }
}
