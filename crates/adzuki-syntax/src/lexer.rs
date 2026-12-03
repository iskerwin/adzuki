//! A lossless lexer that produces Beancount's own token stream.
//!
//! The rules follow Beancount 3.2.3's flex lexer: at each position the
//! longest match wins, ties go to the earlier rule, and trailing context
//! (`/` in flex) counts toward the length. Trivia (whitespace, comments,
//! ignored lines) is kept as tokens too, so the tokens cover the input
//! exactly. `oracle/lex.py` dumps Python's tokens for comparison.

use adzuki_core::{FileId, Span};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TokenKind {
    // Trivia: Beancount discards these.
    /// Spaces, tabs and `\r` that are not an indent.
    Whitespace,
    /// `;` to the end of the line.
    Comment,
    /// A line Beancount ignores: `*`, `:`, `#` or a flag first, then more
    /// text, such as an org-mode heading.
    IgnoredLine,

    // Structure.
    /// `\n`.
    Eol,
    /// Spaces or tabs at the start of a line, followed by something.
    Indent,

    // Values.
    Date,
    Number,
    String,
    Account,
    Currency,
    /// A single capital letter followed by a space, tab or newline: a flag or a currency.
    Capital,
    /// A metadata key; the `:` after it is a separate `Colon`.
    Key,
    /// `TRUE` or `FALSE`.
    Bool,
    /// `NULL`.
    Null,
    Tag,
    Link,

    // Keywords.
    Txn,
    Balance,
    Open,
    Close,
    Commodity,
    Pad,
    Event,
    Query,
    Custom,
    Price,
    Note,
    Document,
    Pushtag,
    Poptag,
    Pushmeta,
    Popmeta,
    Option,
    Plugin,
    Include,

    // Punctuation.
    Pipe,
    AtAt,
    At,
    LCurlCurl,
    RCurlCurl,
    LCurl,
    RCurl,
    Comma,
    Tilde,
    Plus,
    Minus,
    Slash,
    LParen,
    RParen,
    Hash,
    Asterisk,
    Colon,
    /// One of `! & ? %`.
    Flag,

    /// Invalid input up to the next whitespace, or a token whose value is
    /// invalid (a bad date, badly grouped digits).
    Error,
}

impl TokenKind {
    pub fn is_trivia(self) -> bool {
        matches!(self, Self::Whitespace | Self::Comment | Self::IgnoredLine)
    }

    /// Beancount's name for the token, as `lex_iter` reports it.
    pub fn python_name(self) -> &'static str {
        use TokenKind::*;
        match self {
            Whitespace | Comment | IgnoredLine => "",
            Eol => "EOL",
            Indent => "INDENT",
            Date => "DATE",
            Number => "NUMBER",
            String => "STRING",
            Account => "ACCOUNT",
            Currency => "CURRENCY",
            Capital => "CAPITAL",
            Key => "KEY",
            Bool => "BOOL",
            Null => "NONE",
            Tag => "TAG",
            Link => "LINK",
            Txn => "TXN",
            Balance => "BALANCE",
            Open => "OPEN",
            Close => "CLOSE",
            Commodity => "COMMODITY",
            Pad => "PAD",
            Event => "EVENT",
            Query => "QUERY",
            Custom => "CUSTOM",
            Price => "PRICE",
            Note => "NOTE",
            Document => "DOCUMENT",
            Pushtag => "PUSHTAG",
            Poptag => "POPTAG",
            Pushmeta => "PUSHMETA",
            Popmeta => "POPMETA",
            Option => "OPTION",
            Plugin => "PLUGIN",
            Include => "INCLUDE",
            Pipe => "PIPE",
            AtAt => "ATAT",
            At => "AT",
            LCurlCurl => "LCURLCURL",
            RCurlCurl => "RCURLCURL",
            LCurl => "LCURL",
            RCurl => "RCURL",
            Comma => "COMMA",
            Tilde => "TILDE",
            Plus => "PLUS",
            Minus => "MINUS",
            Slash => "SLASH",
            LParen => "LPAREN",
            RParen => "RPAREN",
            Hash => "HASH",
            Asterisk => "ASTERISK",
            Colon => "COLON",
            Flag => "FLAG",
            Error => "error",
        }
    }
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

const KEYWORDS: [(&str, TokenKind); 19] = [
    ("txn", TokenKind::Txn),
    ("balance", TokenKind::Balance),
    ("open", TokenKind::Open),
    ("close", TokenKind::Close),
    ("commodity", TokenKind::Commodity),
    ("pad", TokenKind::Pad),
    ("event", TokenKind::Event),
    ("query", TokenKind::Query),
    ("custom", TokenKind::Custom),
    ("price", TokenKind::Price),
    ("note", TokenKind::Note),
    ("document", TokenKind::Document),
    ("pushtag", TokenKind::Pushtag),
    ("poptag", TokenKind::Poptag),
    ("pushmeta", TokenKind::Pushmeta),
    ("popmeta", TokenKind::Popmeta),
    ("option", TokenKind::Option),
    ("plugin", TokenKind::Plugin),
    ("include", TokenKind::Include),
];

/// Split `src` into tokens that cover it exactly.
pub fn lex(file: FileId, src: &str) -> Vec<Token> {
    let mut out = Vec::with_capacity(src.len() / 4);
    let mut i = 0;
    while i < src.len() {
        let (kind, end) = next(src, i);
        debug_assert!(
            end > i && src.is_char_boundary(end),
            "{kind:?} at {i}..{end}"
        );
        out.push(Token {
            kind,
            span: Span::new(file, i, end),
        });
        i = end;
    }
    out
}

/// One candidate match: the token, how far it reaches, and how far flex
/// considers it to reach (including trailing context) for longest-match.
struct Cand {
    kind: TokenKind,
    end: usize,
    reach: usize,
}

fn next(src: &str, i: usize) -> (TokenKind, usize) {
    use TokenKind::*;
    let b = src.as_bytes();
    let c = b[i];
    let line_start = i == 0 || b[i - 1] == b'\n';

    // Rules are tried in flex's order; a later rule wins only if it reaches further.
    let mut best: std::option::Option<Cand> = None;
    let mut offer = |kind: TokenKind, end: usize, reach: usize| {
        if best.as_ref().is_none_or(|b| reach > b.reach) {
            best = Some(Cand { kind, end, reach });
        }
    };

    if c == b'\n' {
        return (Eol, i + 1);
    }
    if line_start && (c == b' ' || c == b'\t') {
        let e = run(b, i, |c| c == b' ' || c == b'\t');
        if e < b.len() && !matches!(b[e], b' ' | b'\t' | b'\r' | b'\n') {
            offer(Indent, e, e + 1);
        }
    }
    if matches!(c, b' ' | b'\t' | b'\r') {
        let e = run(b, i, |c| matches!(c, b' ' | b'\t' | b'\r'));
        // Only `Indent` competes with whitespace, and only at a line start.
        if !line_start {
            return (Whitespace, e);
        }
        offer(Whitespace, e, e);
    }
    if c == b';' {
        let e = run(b, i, |c| c != b'\n');
        offer(Comment, e, e);
    }
    if matches!(c, b'T' | b'F' | b'N') {
        for (word, kind) in [("TRUE", Bool), ("FALSE", Bool), ("NULL", Null)] {
            if b[i..].starts_with(word.as_bytes()) {
                offer(kind, i + word.len(), i + word.len());
            }
        }
    }
    if let Some(e) = currency(b, i) {
        offer(Currency, e, e);
    }
    if let Some(e) = slash_currency(b, i) {
        offer(Currency, e, e);
    }
    let punct = match c {
        b'|' => Some((Pipe, 1)),
        b'@' if b.get(i + 1) == Some(&b'@') => Some((AtAt, 2)),
        b'@' => Some((At, 1)),
        b'{' if b.get(i + 1) == Some(&b'{') => Some((LCurlCurl, 2)),
        b'}' if b.get(i + 1) == Some(&b'}') => Some((RCurlCurl, 2)),
        b'{' => Some((LCurl, 1)),
        b'}' => Some((RCurl, 1)),
        b',' => Some((Comma, 1)),
        b'~' => Some((Tilde, 1)),
        b'+' => Some((Plus, 1)),
        b'-' => Some((Minus, 1)),
        b'/' => Some((Slash, 1)),
        b'(' => Some((LParen, 1)),
        b')' => Some((RParen, 1)),
        b'#' => Some((Hash, 1)),
        b'*' => Some((Asterisk, 1)),
        b':' => Some((Colon, 1)),
        b'!' | b'&' | b'?' | b'%' => Some((Flag, 1)),
        _ => None,
    };
    if let Some((kind, n)) = punct {
        offer(kind, i + n, i + n);
    }
    if c.is_ascii_uppercase() && matches!(b.get(i + 1), Some(b' ' | b'\t' | b'\n')) {
        offer(Capital, i + 1, i + 2);
    }
    if c.is_ascii_lowercase() {
        for (word, kind) in KEYWORDS {
            if b[i..].starts_with(word.as_bytes()) {
                offer(kind, i + word.len(), i + word.len());
            }
        }
    }
    if let Some(e) = date(b, i) {
        offer(Date, e, e);
    }
    if let Some(e) = account(src, i) {
        offer(Account, e, e);
    }
    if c == b'"'
        && let Some(e) = string(b, i)
    {
        offer(String, e, e);
    }
    if c.is_ascii_digit() {
        let e = number(b, i);
        offer(Number, e, e);
    }
    if (c == b'#' || c == b'^') && b.get(i + 1).copied().is_some_and(is_tag_char) {
        let e = run(b, i + 1, is_tag_char);
        offer(if c == b'#' { Tag } else { Link }, e, e);
    }
    if c.is_ascii_lowercase() {
        let e = run(b, i + 1, |c| {
            c.is_ascii_alphanumeric() || c == b'-' || c == b'_'
        });
        if e > i + 1 && b.get(e) == Some(&b':') {
            offer(Key, e, e + 1);
        }
    }
    if line_start
        && matches!(c, b'*' | b':' | b'#' | b'!' | b'&' | b'?' | b'%')
        && b.get(i + 1).is_some_and(|&n| n != b'\n')
    {
        offer(IgnoredLine, run(b, i, |c| c != b'\n'), i + 2);
    }

    match best {
        Some(Cand { kind, end, .. }) => (validate(src, kind, i, end), end),
        // Flex's default rule: invalid input up to the next whitespace.
        None => (
            Error,
            run(b, i, |c| !matches!(c, b' ' | b'\t' | b'\n' | b'\r')),
        ),
    }
}

/// Tokens whose text matches but whose value Beancount rejects become errors.
fn validate(src: &str, kind: TokenKind, i: usize, end: usize) -> TokenKind {
    let text = &src[i..end];
    match kind {
        TokenKind::Number if !valid_grouping(text) => TokenKind::Error,
        TokenKind::Date if parse_date(text).is_none() => TokenKind::Error,
        _ => kind,
    }
}

/// `[A-Z][A-Z0-9'._-]*[A-Z0-9]`
fn currency(b: &[u8], i: usize) -> Option<usize> {
    if !b[i].is_ascii_uppercase() {
        return None;
    }
    let e = run(b, i + 1, is_currency_char);
    (i + 1..e)
        .rev()
        .find(|&j| b[j].is_ascii_uppercase() || b[j].is_ascii_digit())
        .map(|j| j + 1)
}

/// `/[A-Z0-9'._-]*[A-Z]([A-Z0-9'._-]*[A-Z0-9])?`: ends at the last letter or
/// digit that has a letter at or before it.
fn slash_currency(b: &[u8], i: usize) -> Option<usize> {
    if b[i] != b'/' {
        return None;
    }
    let e = run(b, i + 1, is_currency_char);
    let first_letter = (i + 1..e).find(|&j| b[j].is_ascii_uppercase())?;
    (first_letter..e)
        .rev()
        .find(|&j| b[j].is_ascii_uppercase() || b[j].is_ascii_digit())
        .map(|j| j + 1)
}

fn is_currency_char(c: u8) -> bool {
    c.is_ascii_uppercase() || c.is_ascii_digit() || matches!(c, b'\'' | b'.' | b'_' | b'-')
}

fn is_tag_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'/' | b'.')
}

/// `{ACCOUNTTYPE}(:{ACCOUNTNAME})+`, where both parts allow any non-ASCII character.
fn account(src: &str, i: usize) -> Option<usize> {
    let b = src.as_bytes();
    let name_rest = |mut j: usize| {
        while j < b.len() {
            if b[j].is_ascii_alphanumeric() || b[j] == b'-' {
                j += 1;
            } else if b[j] >= 0x80 {
                j += utf8_len(b[j]);
            } else {
                break;
            }
        }
        j
    };
    let first = b[i];
    if !(first.is_ascii_uppercase() || first >= 0x80) {
        return None;
    }
    let mut end = name_rest(i + utf8_len(first));
    let mut components = 0;
    while b.get(end) == Some(&b':') {
        let s = end + 1;
        let Some(&c) = b.get(s) else { break };
        if !(c.is_ascii_uppercase() || c.is_ascii_digit() || c >= 0x80) {
            break;
        }
        end = name_rest(s + utf8_len(c));
        components += 1;
    }
    (components > 0).then_some(end)
}

fn utf8_len(lead: u8) -> usize {
    match lead {
        0x00..=0x7f => 1,
        0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        _ => 4,
    }
}

/// `"([^\\"]|\\.)*"`, where `.` is anything but a newline.
fn string(b: &[u8], i: usize) -> Option<usize> {
    let mut j = i + 1;
    while j < b.len() {
        match b[j] {
            b'"' => return Some(j + 1),
            b'\\' if b.get(j + 1).is_some_and(|&n| n != b'\n') => j += 2,
            b'\\' => return None,
            _ => j += 1,
        }
    }
    None
}

/// `[0-9]{4,}[-/][0-9]+[-/][0-9]+`
fn date(b: &[u8], i: usize) -> Option<usize> {
    let digits = |from: usize, min: usize| {
        let n = b
            .get(from..)?
            .iter()
            .take_while(|c| c.is_ascii_digit())
            .count();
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

/// `([0-9]+|[0-9][0-9,]+[0-9])(\.[0-9]*)?`
fn number(b: &[u8], i: usize) -> usize {
    let e = run(b, i, |c| c.is_ascii_digit() || c == b',');
    let mut j = (i..e)
        .rev()
        .find(|&j| b[j].is_ascii_digit())
        .expect("starts with a digit")
        + 1;
    if b.get(j) == Some(&b'.') {
        j = run(b, j + 1, |c| c.is_ascii_digit());
    }
    j
}

/// Beancount's thousands-separator rule: groups of three after the first,
/// which may be one to three digits.
fn valid_grouping(text: &str) -> bool {
    let int = text.split('.').next().unwrap_or(text);
    let mut groups = int.split(',');
    let first = groups.next().unwrap_or("");
    if !int.contains(',') {
        return true;
    }
    (1..=3).contains(&first.len()) && groups.all(|g| g.len() == 3)
}

/// The date `text` starts with, as Beancount reads one (`2024-8-1` too), if it starts with one.
pub fn leading_date(text: &str) -> Option<(i32, u32, u32)> {
    // a date token is at most 10 bytes; lex a little more to see where it ends
    let end = (0..=text.len().min(16))
        .rev()
        .find(|&i| text.is_char_boundary(i))
        .unwrap_or(0);
    let head = &text[..end];
    let first = lex(FileId(0), head).into_iter().next()?;
    (first.kind == TokenKind::Date && first.span.start == 0)
        .then(|| parse_date(first.text(head)))?
}

/// Year, month and day of a date token, if it is a real date in 1..=9999.
pub fn parse_date(text: &str) -> Option<(i32, u32, u32)> {
    let mut parts = text.split(['-', '/']);
    let y: i32 = parts.next()?.parse().ok()?;
    let m: u32 = parts.next()?.parse().ok()?;
    let d: u32 = parts.next()?.parse().ok()?;
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let days = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return None,
    };
    ((1..=9999).contains(&y) && (1..=days).contains(&d)).then_some((y, m, d))
}

/// A token's value as Python's `lex_iter` reports it, as a string: the
/// date in ISO form, the number as `str(Decimal)`, the unescaped string,
/// tags and links without their sigil. `None` for tokens without a value.
pub fn python_value(kind: TokenKind, text: &str) -> Option<std::string::String> {
    use TokenKind::*;
    match kind {
        Date => parse_date(text).map(|(y, m, d)| format!("{y:04}-{m:02}-{d:02}")),
        Number => adzuki_core::Decimal::from_literal(text).map(|d| d.to_string()),
        String => Some(unescape(text)),
        Account | Currency | Key => Some(text.to_owned()),
        Tag | Link => Some(text[1..].to_owned()),
        _ => None,
    }
}

/// The value of a string token: quotes removed, `\" \n \t \r \f \b`
/// resolved, any other escaped character kept as itself.
pub fn unescape(text: &str) -> std::string::String {
    let inner = &text[1..text.len() - 1];
    let mut out = std::string::String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('f') => out.push('\u{c}'),
            Some('b') => out.push('\u{8}'),
            Some(o) => out.push(o),
            None => {}
        }
    }
    out
}

fn run(b: &[u8], i: usize, f: impl Fn(u8) -> bool) -> usize {
    i + b[i..].iter().take_while(|&&c| f(c)).count()
}

/// Whether a transaction's flag can be `c`: one of `*!&#?%` or a capital letter, as the lexer reads them.
pub fn is_flag(c: char) -> bool {
    matches!(c, '*' | '!' | '&' | '#' | '?' | '%') || c.is_ascii_uppercase()
}

#[cfg(test)]
mod tests {
    use super::*;
    use TokenKind::*;

    fn kinds(src: &str) -> Vec<(TokenKind, &str)> {
        lex(FileId(0), src)
            .into_iter()
            .filter(|t| !t.kind.is_trivia())
            .map(|t| (t.kind, t.text(src)))
            .collect()
    }

    #[test]
    fn transaction() {
        let src = "2024-01-31 * \"Cafe\" \"Latte\" #food ^r1\n  Expenses:Food   4.50 USD ; note\n  key: TRUE\n";
        assert_eq!(
            kinds(src),
            vec![
                (Date, "2024-01-31"),
                (Asterisk, "*"),
                (String, "\"Cafe\""),
                (String, "\"Latte\""),
                (Tag, "#food"),
                (Link, "^r1"),
                (Eol, "\n"),
                (Indent, "  "),
                (Account, "Expenses:Food"),
                (Number, "4.50"),
                (Currency, "USD"),
                (Eol, "\n"),
                (Indent, "  "),
                (Key, "key"),
                (Colon, ":"),
                (Bool, "TRUE"),
                (Eol, "\n"),
            ]
        );
    }

    /// Each case was checked against Python's `lex_iter`.
    #[test]
    fn flex_rules() {
        assert_eq!(kinds("opens"), vec![(Open, "open"), (Error, "s")]);
        assert_eq!(kinds("open:"), vec![(Key, "open"), (Colon, ":")]);
        assert_eq!(kinds("A\r\n"), vec![(Error, "A"), (Eol, "\n")]);
        assert_eq!(kinds("A "), vec![(Capital, "A")]);
        assert_eq!(
            kinds("AB_ A_B"),
            vec![(Currency, "AB"), (Error, "_"), (Currency, "A_B")]
        );
        assert_eq!(
            kinds("1,2 1,234.5"),
            vec![(Error, "1,2"), (Number, "1,234.5")]
        );
        assert_eq!(kinds("2024-13-45"), vec![(Error, "2024-13-45")]);
        assert_eq!(
            kinds("Hello Assets:invalid a:"),
            vec![(Error, "Hello"), (Error, "Assets:invalid"), (Error, "a:")]
        );
        assert_eq!(
            kinds("\"open\nx"),
            vec![(Error, "\"open"), (Eol, "\n"), (Error, "x")]
        );
        assert_eq!(
            kinds("Assets:CORP✨ Assets:中国"),
            vec![(Account, "Assets:CORP✨"), (Account, "Assets:中国")]
        );
        assert_eq!(
            kinds("/NQH21 /6.3"),
            vec![(Currency, "/NQH21"), (Slash, "/"), (Number, "6.3")]
        );
        assert_eq!(
            kinds("TRUEX NULL"),
            vec![(Currency, "TRUEX"), (Null, "NULL")]
        );
        assert_eq!(
            kinds("* heading\n#tag x\n# c\n:\n"),
            vec![
                (Eol, "\n"),
                (Tag, "#tag"),
                (Error, "x"),
                (Eol, "\n"),
                (Eol, "\n"),
                (Colon, ":"),
                (Eol, "\n")
            ]
        );
        assert_eq!(
            kinds("  ; c\n  \n"),
            vec![(Indent, "  "), (Eol, "\n"), (Eol, "\n")]
        );
    }

    #[test]
    fn values() {
        assert_eq!(unescape(r#""a\"b\n\q""#), "a\"b\nq");
        assert_eq!(parse_date("2024-02-29"), Some((2024, 2, 29)));
        assert_eq!(parse_date("2023-02-29"), None);
        assert_eq!(parse_date("2024/1/5"), Some((2024, 1, 5)));
    }

    proptest::proptest! {
        #[test]
        fn lossless(src in "\\PC*") {
            let toks = lex(FileId(0), &src);
            let joined: std::string::String = toks.iter().map(|t| t.text(&src)).collect();
            proptest::prop_assert_eq!(joined, src);
        }

        #[test]
        fn lossless_on_ledger_like_text(src in "[0-9A-Za-z :;\"#^{}@,.\\-/\n\r\t*!✨中\\\\]{0,200}") {
            let toks = lex(FileId(0), &src);
            let joined: std::string::String = toks.iter().map(|t| t.text(&src)).collect();
            proptest::prop_assert_eq!(joined, src);
        }
    }

    #[test]
    fn leading_dates() {
        assert_eq!(leading_date("2024-8-1 * \"x\""), Some((2024, 8, 1)));
        assert_eq!(leading_date("2024/12/31 open A"), Some((2024, 12, 31)));
        assert_eq!(leading_date("2024-08-01"), Some((2024, 8, 1)));
        assert_eq!(leading_date("2024-02-30 x"), None);
        assert_eq!(leading_date(" 2024-08-01"), None);
        assert_eq!(leading_date("pushtag #p"), None);
        assert_eq!(leading_date("2024-08-01日本"), Some((2024, 8, 1)));
        // byte 16, where the look-ahead ends, falls inside a character
        assert_eq!(leading_date("2024-01-02 * \"午饭\""), Some((2024, 1, 2)));
        for pad in 0..4 {
            let line = format!("2024-01-02 {}💰 x", "*".repeat(pad));
            assert_eq!(leading_date(&line), Some((2024, 1, 2)), "{line}");
        }
    }
}
