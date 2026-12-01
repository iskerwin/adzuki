//! BQL's tokens. Words are not split into keywords here: `open` is a column of `#accounts` and a keyword of `FROM`,
//! so the parser decides.

use super::ParseError;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Tok {
    Word(String),
    Int(String),
    Decimal(String),
    Date(String),
    Str(String),
    /// Punctuation and operators: `( ) , . * [ ] + - / % = != < <= > >= ~ !~ ?~ #`
    Sym(&'static str),
    End,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Token {
    pub tok: Tok,
    pub start: usize,
    pub end: usize,
}

const SYMS: &[&str] = &[
    "!=", "<=", ">=", "!~", "?~", "(", ")", ",", ".", "*", "[", "]", "+", "-", "/", "%", "=", "<",
    ">", "~", "#",
];

pub(super) fn lex(src: &str) -> Result<Vec<Token>, ParseError> {
    let b = src.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    let digits = |from: usize| {
        (from..b.len())
            .take_while(|&j| b[j].is_ascii_digit())
            .count()
    };
    while i < b.len() {
        let c = b[i];
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if src[i..].starts_with("/*") {
            let end = src[i + 2..].find("*/").ok_or(ParseError {
                at: i,
                message: "unterminated comment".into(),
            })?;
            i += 2 + end + 2;
            continue;
        }
        let start = i;
        let tok =
            if c.is_ascii_digit() || (c == b'.' && i + 1 < b.len() && b[i + 1].is_ascii_digit()) {
                // a date is four digits, a dash, two, a dash, two
                let is_date = digits(i) == 4
                    && b.get(i + 4) == Some(&b'-')
                    && digits(i + 5) == 2
                    && b.get(i + 7) == Some(&b'-')
                    && digits(i + 8) == 2
                    && !b.get(i + 10).is_some_and(|x| x.is_ascii_digit());
                if is_date {
                    i += 10;
                    Tok::Date(src[start..i].to_owned())
                } else {
                    i += digits(i);
                    if b.get(i) == Some(&b'.') {
                        i += 1;
                        i += digits(i);
                        Tok::Decimal(src[start..i].to_owned())
                    } else {
                        Tok::Int(src[start..i].to_owned())
                    }
                }
            } else if c.is_ascii_alphabetic() || c == b'_' {
                while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                    i += 1;
                }
                Tok::Word(src[start..i].to_owned())
            } else if c == b'"' || c == b'\'' {
                let end = src[i + 1..].find(c as char).ok_or(ParseError {
                    at: i,
                    message: "unterminated string".into(),
                })?;
                let s = src[i + 1..i + 1 + end].to_owned();
                i += end + 2;
                Tok::Str(s)
            } else if let Some(s) = SYMS.iter().find(|s| src[i..].starts_with(**s)) {
                i += s.len();
                Tok::Sym(s)
            } else {
                return Err(ParseError {
                    at: i,
                    message: format!("unexpected {:?}", src[i..].chars().next().unwrap_or(' ')),
                });
            };
        out.push(Token { tok, start, end: i });
    }
    out.push(Token {
        tok: Tok::End,
        start: b.len(),
        end: b.len(),
    });
    Ok(out)
}
