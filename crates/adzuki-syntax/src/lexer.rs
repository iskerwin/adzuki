use adzuki_core::{FileId, Span};

/// What a token is. The lexer does not decide grammar: a single capital
/// letter is a `Currency` here even where the parser will read it as a flag,
/// and a lowercase word covers keywords and metadata keys alike.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TokenKind {
    /// Spaces and tabs.
    Whitespace,
    /// `\n` or `\r\n`.
    Newline,
    /// `;` to the end of the line.
    Comment,
    /// A whole line Beancount ignores: one starting with `*`, `:`, `#` or a
    /// flag (`! & ? %`) and something after it, such as an org-mode heading.
    IgnoredLine,
    /// `2024-01-31` or `2024/1/31`.
    Date,
    /// `1,234.56`, `.5`, `10.`.
    Number,
    /// A double-quoted string, which may span lines.
    String,
    /// `Assets:Bank:中国银行`.
    Account,
    /// `USD`, `VACHR`, `/NQH21`, `P`.
    Currency,
    /// `txn`, `open`, `include`, `true`, a metadata key.
    Word,
    /// `#tag`.
    Tag,
    /// `^link`.
    Link,
    /// `{{` and `}}`.
    DoubleBrace,
    /// `@@`.
    AtAt,
    /// Any other single character: `{ } @ , ~ * ! : ( ) + - /` and flags.
    Punct,
    /// Text that is not a token: an unterminated string, a stray word.
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}

impl Token {
    pub fn text(self, src: &str) -> &str {
        &src[self.span.range()]
    }
}

/// Split `src` into tokens that cover it exactly.
pub fn lex(file: FileId, src: &str) -> Vec<Token> {
    let b = src.as_bytes();
    let mut out = Vec::with_capacity(src.len() / 4);
    let mut i = 0;
    while i < b.len() {
        let (kind, end) = next(src, i);
        debug_assert!(end > i && src.is_char_boundary(end));
        out.push(Token {
            kind,
            span: Span::new(file, i, end),
        });
        i = end;
    }
    out
}

fn next(src: &str, i: usize) -> (TokenKind, usize) {
    use TokenKind::*;
    let b = src.as_bytes();
    let c = b[i];
    let line_start = i == 0 || b[i - 1] == b'\n';
    if line_start && matches!(c, b'*' | b':' | b'#' | b'!' | b'&' | b'?' | b'%') {
        let tag = c == b'#' && b.get(i + 1).copied().is_some_and(is_tag_char);
        if !tag && b.get(i + 1).is_some_and(|&n| n != b'\n') {
            return (IgnoredLine, run(b, i, |c| c != b'\n'));
        }
    }
    match c {
        b' ' | b'\t' => (Whitespace, run(b, i, |c| c == b' ' || c == b'\t')),
        b'\n' => (Newline, i + 1),
        b'\r' if b.get(i + 1) == Some(&b'\n') => (Newline, i + 2),
        b';' => (Comment, run(b, i, |c| c != b'\n' && c != b'\r')),
        b'"' => string(b, i),
        b'0'..=b'9' => date(b, i).map_or_else(|| (Number, number(b, i)), |e| (Date, e)),
        b'.' if b.get(i + 1).is_some_and(u8::is_ascii_digit) => (Number, number(b, i)),
        b'#' | b'^' if b.get(i + 1).copied().is_some_and(is_tag_char) => (
            if c == b'#' { Tag } else { Link },
            run(b, i + 1, is_tag_char),
        ),
        b'{' if b.get(i + 1) == Some(&b'{') => (DoubleBrace, i + 2),
        b'}' if b.get(i + 1) == Some(&b'}') => (DoubleBrace, i + 2),
        b'@' if b.get(i + 1) == Some(&b'@') => (AtAt, i + 2),
        b'/' if b.get(i + 1).is_some_and(u8::is_ascii_uppercase) => {
            let end = run(b, i + 1, is_currency_char);
            if is_currency(&src[i + 1..end]) {
                (Currency, end)
            } else {
                (Punct, i + 1)
            }
        }
        b'a'..=b'z' => (
            Word,
            run(b, i, |c| {
                c.is_ascii_alphanumeric() || c == b'-' || c == b'_'
            }),
        ),
        b'A'..=b'Z' => name(src, i),
        _ if c >= 0x80 => {
            let ch = src[i..].chars().next().expect("index is a char boundary");
            if ch.is_alphabetic() || is_symbol(ch) {
                name(src, i)
            } else {
                (Error, i + ch.len_utf8())
            }
        }
        _ => (Punct, i + 1),
    }
}

/// Account, currency, or an error for a capitalized word that is neither.
fn name(src: &str, i: usize) -> (TokenKind, usize) {
    let end = name_end(src, i);
    let text = &src[i..end];
    if text.contains(':') && !text.ends_with(':') && !text.contains("::") {
        (TokenKind::Account, end)
    } else if is_currency(text) {
        (TokenKind::Currency, end)
    } else {
        // Keep the token as long as possible so the error points at one word.
        (TokenKind::Error, end)
    }
}

/// Characters an account or currency can contain, in any position.
fn name_end(src: &str, i: usize) -> usize {
    let mut end = i;
    for (off, ch) in src[i..].char_indices() {
        let ok = ch.is_alphanumeric()
            || matches!(ch, '-' | ':' | '\'' | '.' | '_')
            || (!ch.is_ascii() && is_symbol(ch));
        if !ok {
            break;
        }
        end = i + off + ch.len_utf8();
    }
    // A trailing `.` or `'` ends a sentence, not a name (`... in USD.`).
    while end > i + 1 && matches!(src.as_bytes()[end - 1], b'.' | b'\'' | b'_' | b'-') {
        end -= 1;
    }
    end
}

/// Non-ASCII symbols Beancount accepts in account names (emoji and the like).
fn is_symbol(ch: char) -> bool {
    !ch.is_whitespace()
        && !ch.is_control()
        && !matches!(ch, '\u{3000}'..='\u{303F}' | '\u{FF00}'..='\u{FF0F}' | '\u{FF1A}'..='\u{FF20}')
}

/// `[A-Z][A-Z0-9'._-]{0,22}[A-Z0-9]` or a single capital.
fn is_currency(t: &str) -> bool {
    let b = t.as_bytes();
    !b.is_empty()
        && b.len() <= 24
        && b[0].is_ascii_uppercase()
        && b.iter().all(|&c| is_currency_char(c))
        && (b.len() == 1 || b[b.len() - 1].is_ascii_uppercase() || b[b.len() - 1].is_ascii_digit())
}

fn is_currency_char(c: u8) -> bool {
    c.is_ascii_uppercase() || c.is_ascii_digit() || matches!(c, b'\'' | b'.' | b'_' | b'-')
}

fn is_tag_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'/' | b'.')
}

fn run(b: &[u8], i: usize, f: impl Fn(u8) -> bool) -> usize {
    i + b[i..].iter().take_while(|&&c| f(c)).count()
}

fn string(b: &[u8], i: usize) -> (TokenKind, usize) {
    let mut j = i + 1;
    while j < b.len() {
        match b[j] {
            b'\\' => j += 2,
            b'"' => return (TokenKind::String, j + 1),
            _ => j += 1,
        }
    }
    (TokenKind::Error, b.len())
}

/// `\d{4,}[-/]\d+[-/]\d+`, as Beancount lexes it. Whether the value is a
/// real date is the parser's job.
fn date(b: &[u8], i: usize) -> Option<usize> {
    let digits = |from: usize, min: usize| {
        let n = b[from..].iter().take_while(|c| c.is_ascii_digit()).count();
        (n >= min).then_some(from + n)
    };
    let sep_then_digits = |j: usize| {
        if matches!(b.get(j), Some(b'-' | b'/')) {
            digits(j + 1, 1)
        } else {
            None
        }
    };
    let year = digits(i, 4)?;
    let month = sep_then_digits(year)?;
    sep_then_digits(month)
}

/// Digits with `,` separators and an optional fraction.
fn number(b: &[u8], i: usize) -> usize {
    let mut j = run(b, i, |c| c.is_ascii_digit());
    while b.get(j) == Some(&b',') && b.get(j + 1).is_some_and(u8::is_ascii_digit) {
        j = run(b, j + 1, |c| c.is_ascii_digit());
    }
    if b.get(j) == Some(&b'.') {
        j = run(b, j + 1, |c| c.is_ascii_digit());
    }
    j
}

#[cfg(test)]
mod tests {
    use super::*;
    use TokenKind::*;

    fn kinds(src: &str) -> Vec<(TokenKind, &str)> {
        lex(FileId(0), src)
            .into_iter()
            .filter(|t| t.kind != Whitespace)
            .map(|t| (t.kind, t.text(src)))
            .collect()
    }

    #[test]
    fn transaction() {
        let src = "2024-01-31 * \"Cafe\" \"Latte\" #food ^r1\n  Expenses:Food   4.50 USD ; note\n  Assets:Cash\n";
        assert_eq!(
            kinds(src),
            vec![
                (Date, "2024-01-31"),
                (Punct, "*"),
                (String, "\"Cafe\""),
                (String, "\"Latte\""),
                (Tag, "#food"),
                (Link, "^r1"),
                (Newline, "\n"),
                (Account, "Expenses:Food"),
                (Number, "4.50"),
                (Currency, "USD"),
                (Comment, "; note"),
                (Newline, "\n"),
                (Account, "Assets:Cash"),
                (Newline, "\n"),
            ]
        );
    }

    #[test]
    fn costs_prices_and_metadata() {
        assert_eq!(
            kinds("10 HOOL {{1,000.00 USD, 2024-01-01, \"lot\"}} @@ 1.5 CAD\n  key: TRUE\n"),
            vec![
                (Number, "10"),
                (Currency, "HOOL"),
                (DoubleBrace, "{{"),
                (Number, "1,000.00"),
                (Currency, "USD"),
                (Punct, ","),
                (Date, "2024-01-01"),
                (Punct, ","),
                (String, "\"lot\""),
                (DoubleBrace, "}}"),
                (AtAt, "@@"),
                (Number, "1.5"),
                (Currency, "CAD"),
                (Newline, "\n"),
                (Word, "key"),
                (Punct, ":"),
                (Currency, "TRUE"),
                (Newline, "\n"),
            ]
        );
    }

    #[test]
    fn names() {
        assert_eq!(kinds("Assets:CORP✨")[0], (Account, "Assets:CORP✨"));
        assert_eq!(
            kinds("Assets:Bank:中国银行")[0],
            (Account, "Assets:Bank:中国银行")
        );
        assert_eq!(kinds("/NQH21")[0], (Currency, "/NQH21"));
        assert_eq!(kinds("Hello")[0], (Error, "Hello"));
        assert_eq!(kinds("2024-1-5x")[0], (Date, "2024-1-5"));
        assert_eq!(kinds("20240105")[0], (Number, "20240105"));
    }

    #[test]
    fn ignored_lines() {
        assert_eq!(
            kinds("* Expenses:*\n#tag x\n# note\n!x\n*\nx * y\n"),
            vec![
                (IgnoredLine, "* Expenses:*"),
                (Newline, "\n"),
                (Tag, "#tag"),
                (Word, "x"),
                (Newline, "\n"),
                (IgnoredLine, "# note"),
                (Newline, "\n"),
                (IgnoredLine, "!x"),
                (Newline, "\n"),
                (Punct, "*"),
                (Newline, "\n"),
                (Word, "x"),
                (Punct, "*"),
                (Word, "y"),
                (Newline, "\n"),
            ]
        );
    }

    #[test]
    fn dates_lex_loosely() {
        assert_eq!(kinds("20240-1/05")[0], (Date, "20240-1/05"));
        assert_eq!(kinds("2024-01")[0], (Number, "2024"));
    }

    #[test]
    fn unterminated_string_is_an_error_to_end_of_input() {
        assert_eq!(kinds("\"open\nnext"), vec![(Error, "\"open\nnext")]);
    }

    proptest::proptest! {
        #[test]
        fn lossless(src in "\\PC*") {
            let toks = lex(FileId(0), &src);
            let joined: std::string::String = toks.iter().map(|t| t.text(&src)).collect();
            proptest::prop_assert_eq!(joined, src);
        }

        #[test]
        fn lossless_on_ledger_like_text(src in "[0-9A-Za-z :;\"#^{}@,.\\-/\n\t*!✨中]{0,200}") {
            let toks = lex(FileId(0), &src);
            let joined: std::string::String = toks.iter().map(|t| t.text(&src)).collect();
            proptest::prop_assert_eq!(joined, src);
        }
    }
}
