//! An OFX statement's entries: OFX 1 (SGML, end tags optional after a value) and OFX 2 (XML), read as ofxtools 0.9.5
//! reads them, which `oracle/import_diff.py` checks.
//!
//! Each bank statement (`STMTRS`) and card statement (`CCSTMTRS`) in the file gives:
//! - for each transaction (`STMTTRN`), a one-posting transaction: the date `DTPOSTED` was written with (its first
//!   eight digits, whatever time and zone follow), the payee `NAME` (or the `PAYEE` aggregate's `NAME`; none if
//!   neither), the narration `MEMO` (empty if none), the number `TRNAMT`, in the transaction's `CURRENCY` if it names
//!   one, else the statement's `CURDEF`, posted to the account the importer gives the statement's `ACCTID` (its
//!   `accounts`, else `account`);
//! - for the ledger balance (`LEDGERBAL`), a balance assertion the day after `DTASOF`'s date, since the balance is
//!   the one that day ended with and Beancount checks an assertion at the start of its date (as `reconcile` dates
//!   one, M6c).
//!
//! Investment statements (`INVSTMTRS`) are not read yet.

use std::sync::Arc;

use adzuki_core::data::{Amount, Directive, Kind, Meta, Posting};
use adzuki_core::{Date, Decimal, FileId, Span};

use crate::config::Importer;

fn nowhere() -> Span {
    Span::new(FileId(u32::MAX), 0, 0)
}

/// An element: a value (a leaf) or children (an aggregate), with the line it starts on.
#[derive(Debug)]
pub struct Node {
    pub tag: String,
    pub text: Option<String>,
    pub children: Vec<Node>,
    pub line: u32,
}

impl Node {
    fn child(&self, tag: &str) -> Option<&Node> {
        self.children.iter().find(|c| c.tag == tag)
    }

    fn value(&self, tag: &str) -> Option<&str> {
        self.child(tag).and_then(|c| c.text.as_deref())
    }

    /// Every element under this one with the tag, depth first, in document order.
    fn all<'a>(&'a self, tag: &str, out: &mut Vec<&'a Node>) {
        for c in &self.children {
            if c.tag == tag {
                out.push(c);
            }
            c.all(tag, out);
        }
    }
}

/// The header's codec (ofxtools' `OFXHeaderV1.codec`): `CHARSET` 1252 is cp1252, ISO-8859-1 latin-1, NONE (or none
/// given) UTF-8; an OFX 2 file, which starts with the XML declaration, is UTF-8. Returns the codec and the body
/// after the header.
fn header(bytes: &[u8]) -> Result<(&'static str, &[u8]), String> {
    let start = bytes
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(bytes.len());
    let rest = &bytes[start..];
    // OFX 2 opens with the XML declaration (ofxtools refuses a file without it)
    if rest.starts_with(b"<?xml") {
        return Ok(("utf-8", rest));
    }
    if !rest.starts_with(b"OFXHEADER") {
        return Err("not an OFX file: neither an OFX 1 header nor an XML declaration".into());
    }
    let body = rest
        .iter()
        .position(|&b| b == b'<')
        .ok_or("not an OFX file: no <OFX>")?;
    let head = std::str::from_utf8(&rest[..body]).map_err(|_| "an OFX header that isn't text")?;
    let charset = head
        .lines()
        .find_map(|l| l.trim().strip_prefix("CHARSET:"))
        .map(str::trim)
        .unwrap_or("NONE");
    let codec = match charset {
        "1252" => "cp1252",
        "ISO-8859-1" => "latin-1",
        "NONE" => "utf-8",
        other => {
            return Err(format!(
                "an OFX character set ofxtools doesn't read: {other}"
            ));
        }
    };
    Ok((codec, &rest[body..]))
}

/// ofxtools' `String` conversion: the entities OFX and XML define, `&nbsp;` as a space.
fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ")
        .replace("&apos;", "'")
        .replace("&quot;", "\"")
        .replace("&amp;", "&")
}

/// The element tree, as ofxtools' `TreeBuilder` builds it: a start tag followed by text is a value, ended there
/// whether or not its end tag follows; a start tag followed by another tag opens an aggregate, which its end tag
/// closes. Processing instructions and comments are skipped.
pub fn parse(bytes: &[u8]) -> Result<Node, String> {
    let (codec, body) = header(bytes)?;
    let text = crate::text::decode(body, codec)?;
    let mut root = Node {
        tag: String::new(),
        text: None,
        children: Vec::new(),
        line: 0,
    };
    // the open aggregates, innermost last
    let mut stack: Vec<Node> = Vec::new();
    let mut rest = text.as_str();
    let mut line = 1u32;
    let advance = |rest: &mut &str, n: usize, line: &mut u32| {
        *line += rest[..n].matches('\n').count() as u32;
        *rest = &rest[n..];
    };
    loop {
        let Some(lt) = rest.find('<') else {
            if !rest.trim().is_empty() {
                return Err(format!("line {line}: text after the last tag"));
            }
            break;
        };
        if !rest[..lt].trim().is_empty() {
            return Err(format!(
                "line {line}: text outside a value: {:?}",
                rest[..lt].trim()
            ));
        }
        advance(&mut rest, lt, &mut line);
        if rest.starts_with("<?") || rest.starts_with("<!--") {
            let end = if rest.starts_with("<?") { "?>" } else { "-->" };
            let n = rest
                .find(end)
                .ok_or_else(|| format!("line {line}: unclosed {}", &rest[..2]))?;
            advance(&mut rest, n + end.len(), &mut line);
            continue;
        }
        let gt = rest
            .find('>')
            .ok_or_else(|| format!("line {line}: unclosed tag"))?;
        let tag = rest[1..gt].to_owned();
        let at = line;
        advance(&mut rest, gt + 1, &mut line);
        if let Some(name) = tag.strip_prefix('/') {
            // an end tag closes its aggregate; a value's end tag right after it was taken with the value
            let pos = stack
                .iter()
                .rposition(|n| n.tag == name)
                .ok_or_else(|| format!("line {at}: </{name}> closes nothing"))?;
            if pos != stack.len() - 1 {
                return Err(format!(
                    "line {at}: </{name}> before </{}>",
                    stack[stack.len() - 1].tag
                ));
            }
            let done = stack.pop().expect("an open aggregate");
            stack.last_mut().unwrap_or(&mut root).children.push(done);
            continue;
        }
        if tag.is_empty()
            || !tag
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || "./_ ".contains(c))
        {
            return Err(format!("line {at}: not an OFX tag: <{tag}>"));
        }
        // the value: CDATA, or the text up to the next tag
        let (value, n) = if let Some(cdata) = rest.strip_prefix("<![CDATA[") {
            let end = cdata
                .find("]]>")
                .ok_or_else(|| format!("line {at}: unclosed CDATA"))?;
            (Some(cdata[..end].to_owned()), "<![CDATA[".len() + end + 3)
        } else {
            let end = rest.find('<').unwrap_or(rest.len());
            let t = rest[..end].trim();
            (
                (!t.is_empty()).then(|| unescape(t)),
                if t.is_empty() { 0 } else { end },
            )
        };
        advance(&mut rest, n, &mut line);
        let close = format!("</{tag}>");
        let closed = rest.starts_with(&close);
        let node = Node {
            tag: tag.clone(),
            text: value.clone(),
            children: Vec::new(),
            line: at,
        };
        if value.is_some() || closed {
            if closed {
                advance(&mut rest, close.len(), &mut line);
            }
            stack.last_mut().unwrap_or(&mut root).children.push(node);
        } else {
            stack.push(node);
        }
    }
    if let Some(open) = stack.last() {
        return Err(format!("<{}> is never closed", open.tag));
    }
    Ok(root)
}

/// ofxtools' `Decimal`: Python's `Decimal(text)`, or with a comma read as the decimal point.
fn number(s: &str) -> Option<Decimal> {
    Decimal::from_python_str(s).or_else(|| Decimal::from_python_str(&s.replace(',', ".")))
}

/// The date an OFX date-time was written with: its first eight digits.
fn date(s: &str) -> Option<Date> {
    let d = s.get(..8)?;
    if !d.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Date::new(
        d[..4].parse().ok()?,
        d[4..6].parse().ok()?,
        d[6..].parse().ok()?,
    )
}

/// The entries of the OFX file at `path` (`bytes` its content). An error stops the file, as an exception does in
/// beangulp.
pub fn extract(i: &Importer, path: &str, bytes: &[u8]) -> Result<Vec<Directive>, String> {
    let root = parse(bytes)?;
    let file: Arc<str> = Arc::from(path);
    let mut statements = Vec::new();
    root.all("STMTRS", &mut statements);
    root.all("CCSTMTRS", &mut statements);
    statements.sort_by_key(|s| s.line);
    let mut entries = Vec::new();
    for s in statements {
        let curdef = s
            .value("CURDEF")
            .ok_or_else(|| format!("line {}: a statement without CURDEF", s.line))?;
        let from = s
            .child("BANKACCTFROM")
            .or_else(|| s.child("CCACCTFROM"))
            .ok_or_else(|| format!("line {}: a statement without its account", s.line))?;
        let acctid = from
            .value("ACCTID")
            .ok_or_else(|| format!("line {}: an account without ACCTID", from.line))?;
        let account = i.accounts.get(acctid).unwrap_or(&i.account).clone();
        let mut transactions = Vec::new();
        if let Some(list) = s.child("BANKTRANLIST") {
            list.all("STMTTRN", &mut transactions);
        }
        for t in transactions {
            let at = |what: &str| format!("line {}: {what}", t.line);
            let posted = t.value("DTPOSTED").ok_or_else(|| at("no DTPOSTED"))?;
            let day = date(posted).ok_or_else(|| at(&format!("not a date: {posted:?}")))?;
            let amount = t.value("TRNAMT").ok_or_else(|| at("no TRNAMT"))?;
            let n = number(amount).ok_or_else(|| at(&format!("not a number: {amount:?}")))?;
            let currency = t
                .child("CURRENCY")
                .and_then(|c| c.value("CURSYM"))
                .unwrap_or(curdef);
            let payee = t
                .value("NAME")
                .or_else(|| t.child("PAYEE").and_then(|p| p.value("NAME")))
                .map(str::to_owned);
            let narration = t.value("MEMO").unwrap_or("").to_owned();
            entries.push(crate::csv::readable(Directive {
                date: day,
                meta: Meta::new(file.clone(), t.line),
                kind: Kind::Transaction {
                    flag: i.flag.chars().next().unwrap_or('*'),
                    payee,
                    narration,
                    tags: Default::default(),
                    links: Default::default(),
                    postings: vec![Posting {
                        account: account.clone(),
                        units: Some(Amount::new(n, currency)),
                        cost: None,
                        price: None,
                        flag: None,
                        meta: None,
                        span: nowhere(),
                    }],
                },
                span: nowhere(),
            })?);
        }
        if let Some(b) = s.child("LEDGERBAL") {
            let at = |what: &str| format!("line {}: {what}", b.line);
            let amount = b.value("BALAMT").ok_or_else(|| at("no BALAMT"))?;
            let n = number(amount).ok_or_else(|| at(&format!("not a number: {amount:?}")))?;
            let asof = b.value("DTASOF").ok_or_else(|| at("no DTASOF"))?;
            let day = date(asof)
                .and_then(|d| d.next_day())
                .ok_or_else(|| at(&format!("not a date: {asof:?}")))?;
            entries.push(crate::csv::readable(Directive {
                date: day,
                meta: Meta::new(file.clone(), b.line),
                kind: Kind::Balance {
                    account: account.clone(),
                    amount: Amount::new(n, curdef),
                    tolerance: None,
                    diff_amount: None,
                },
                span: nowhere(),
            })?);
        }
    }
    entries.sort_by_key(Directive::sort_key);
    Ok(entries)
}
