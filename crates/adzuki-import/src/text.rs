//! Reading a statement as Python reads a text file and its `csv` module splits it: the bytes decoded with a codec
//! named as Python names it, newlines made `\n`, and rows as the `excel` dialect (with a chosen delimiter and quote)
//! makes them.

/// `bytes` decoded as Python's `open(path, encoding=name)` reads them, with universal newlines; an error where
/// Python raises (an unknown codec, bytes the codec can't decode).
pub fn decode(bytes: &[u8], name: &str) -> Result<String, String> {
    let norm = name.to_ascii_lowercase().replace('_', "-");
    let text = match norm.as_str() {
        "utf-8" | "utf8" | "u8" => std::str::from_utf8(bytes)
            .map_err(|e| format!("not {name}: {e}"))?
            .to_owned(),
        "utf-8-sig" | "utf8-sig" => {
            let b = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
            std::str::from_utf8(b)
                .map_err(|e| format!("not {name}: {e}"))?
                .to_owned()
        }
        // Python's latin-1 is every byte as the code point of its value
        "latin-1" | "latin1" | "iso-8859-1" | "iso8859-1" => {
            bytes.iter().map(|&b| b as char).collect()
        }
        "cp1252" | "windows-1252" | "1252" => {
            // encoding_rs gives the five bytes cp1252 leaves undefined a C1 control; Python's codec refuses them
            if let Some(b) = bytes
                .iter()
                .find(|b| matches!(b, 0x81 | 0x8d | 0x8f | 0x90 | 0x9d))
            {
                return Err(format!("not {name}: byte 0x{b:02x}"));
            }
            encoding_rs::WINDOWS_1252
                .decode_without_bom_handling(bytes)
                .0
                .into_owned()
        }
        "gb18030" | "gb18030-2000" => gb(bytes, false).map_err(|e| format!("not {name}: {e}"))?,
        "gbk" | "cp936" | "ms936" | "936" => {
            gb(bytes, true).map_err(|e| format!("not {name}: {e}"))?
        }
        _ => return Err(format!("unknown encoding: {name}")),
    };
    Ok(text.replace("\r\n", "\n").replace('\r', "\n"))
}

/// The codes GB18030-2022 (encoding_rs) maps elsewhere than GB18030-2005 (Python's codec), with 2005's character.
const GB2005: [(u32, char); 21] = [
    (0xa3a0, '\u{e5e5}'),
    (0xa6d9, '\u{e78d}'),
    (0xa6da, '\u{e78e}'),
    (0xa6db, '\u{e78f}'),
    (0xa6dc, '\u{e790}'),
    (0xa6dd, '\u{e791}'),
    (0xa6de, '\u{e792}'),
    (0xa6df, '\u{e793}'),
    (0xa6ec, '\u{e794}'),
    (0xa6ed, '\u{e795}'),
    (0xa6f3, '\u{e796}'),
    (0xa8bc, '\u{e7c7}'),
    (0xfe59, '\u{e81e}'),
    (0xfe61, '\u{e826}'),
    (0xfe66, '\u{e82b}'),
    (0xfe67, '\u{e82c}'),
    (0xfe6d, '\u{e832}'),
    (0xfe7e, '\u{e843}'),
    (0xfe90, '\u{e854}'),
    (0xfea0, '\u{e864}'),
    (0x8135_f437, '\u{1e3f}'),
];

/// Two-byte codes Python's `gbk` refuses though GB18030-2005 gives them a character outside the private use area:
/// the euro, and characters GB18030 added to GBK's code space.
fn not_gbk(code: u32) -> bool {
    matches!(code, 0xa2e3 | 0xa8bf | 0xa989..=0xa995 | 0xfe50..=0xfe9f)
}

/// `bytes` as Python's `gb18030` codec (GB18030-2005) decodes them, or with `gbk` as its `gbk` codec: one- and
/// two-byte codes only, none that maps to the private use area. An error at the first sequence Python refuses.
fn gb(bytes: &[u8], gbk: bool) -> Result<String, String> {
    let mut out = String::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b < 0x80 {
            out.push(char::from(b));
            i += 1;
            continue;
        }
        let at = |k: usize| bytes.get(i + k).copied();
        let len = match (b, at(1), at(2), at(3)) {
            (0x81..=0xfe, Some(0x40..=0x7e | 0x80..=0xfe), _, _) => 2,
            (0x81..=0xfe, Some(0x30..=0x39), Some(0x81..=0xfe), Some(0x30..=0x39)) if !gbk => 4,
            _ => return Err(format!("byte {b:#04x} at {i}")),
        };
        let seq = &bytes[i..i + len];
        let code = seq.iter().fold(0u32, |c, &x| c << 8 | u32::from(x));
        let c = match GB2005.iter().find(|(k, _)| *k == code) {
            Some(&(_, c)) => c,
            None => {
                let (text, bad) = encoding_rs::GB18030.decode_without_bom_handling(seq);
                let mut cs = text.chars();
                match (bad, cs.next(), cs.next()) {
                    (false, Some(c), None) => c,
                    _ => return Err(format!("code {code:#x} at {i}")),
                }
            }
        };
        if gbk && (('\u{e000}'..='\u{f8ff}').contains(&c) || not_gbk(code)) {
            return Err(format!("code {code:#x} at {i}"));
        }
        out.push(c);
        i += len;
    }
    Ok(out)
}

/// Python's `str.isspace` for one character: Unicode's white space and the four separators `\x1c`–`\x1f`.
pub fn is_space(c: char) -> bool {
    c.is_whitespace() || ('\x1c'..='\x1f').contains(&c)
}

/// Python's `str.strip()`.
pub fn strip(s: &str) -> &str {
    s.trim_matches(is_space)
}

/// The rows Python's `csv.reader(lines, delimiter=…, quotechar=…)` gives for these lines (each ending in `\n` but
/// perhaps the last): a quoted field may hold newlines and doubled quotes, a quote inside an unquoted field is kept,
/// text after a closing quote joins the field, an empty line is an empty row.
pub fn rows<'a>(
    lines: impl IntoIterator<Item = &'a str>,
    delimiter: char,
    quote: char,
) -> Vec<Vec<String>> {
    #[derive(PartialEq)]
    enum State {
        StartRecord,
        StartField,
        InField,
        InQuoted,
        QuoteInQuoted,
    }
    let mut out = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut state = State::StartRecord;
    for line in lines {
        for c in line.chars() {
            match state {
                State::StartRecord | State::StartField => {
                    if c == '\n' {
                        if state == State::StartField {
                            row.push(std::mem::take(&mut field));
                        }
                        out.push(std::mem::take(&mut row));
                        state = State::StartRecord;
                    } else if c == quote {
                        state = State::InQuoted;
                    } else if c == delimiter {
                        row.push(std::mem::take(&mut field));
                        state = State::StartField;
                    } else {
                        field.push(c);
                        state = State::InField;
                    }
                }
                State::InField => {
                    if c == '\n' {
                        row.push(std::mem::take(&mut field));
                        out.push(std::mem::take(&mut row));
                        state = State::StartRecord;
                    } else if c == delimiter {
                        row.push(std::mem::take(&mut field));
                        state = State::StartField;
                    } else {
                        field.push(c);
                    }
                }
                State::InQuoted => {
                    if c == quote {
                        state = State::QuoteInQuoted;
                    } else {
                        field.push(c);
                    }
                }
                State::QuoteInQuoted => {
                    if c == quote {
                        field.push(c);
                        state = State::InQuoted;
                    } else if c == delimiter {
                        row.push(std::mem::take(&mut field));
                        state = State::StartField;
                    } else if c == '\n' {
                        row.push(std::mem::take(&mut field));
                        out.push(std::mem::take(&mut row));
                        state = State::StartRecord;
                    } else {
                        field.push(c);
                        state = State::InField;
                    }
                }
            }
        }
    }
    // the end of the text: an unfinished record ends here (Python's non-strict reader)
    if state != State::StartRecord {
        row.push(field);
        out.push(row);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Vec<Vec<String>> {
        rows(text.split_inclusive('\n'), ',', '"')
    }

    #[test]
    fn rows_as_python_reads_them() {
        // each expectation is `list(csv.reader(io.StringIO(text)))` in Python
        assert_eq!(read("a,b\n\nc,\n"), [vec!["a", "b"], vec![], vec!["c", ""]]);
        assert_eq!(read("\"x, \"\"y\"\"\",2\n"), [vec!["x, \"y\"", "2"]]);
        assert_eq!(read("\"two\nlines\",z\n"), [vec!["two\nlines", "z"]]);
        assert_eq!(read("a\"b,\"c\"d\n"), [vec!["a\"b", "cd"]]);
        assert_eq!(read("last,row"), [vec!["last", "row"]]);
        assert_eq!(read(",\n"), [vec!["", ""]]);
        assert_eq!(read("\"open"), [vec!["open"]]);
    }

    #[test]
    fn decoding() {
        assert_eq!(
            decode(b"\xef\xbb\xbfa\r\nb\rc", "utf-8-sig").unwrap(),
            "a\nb\nc"
        );
        assert_eq!(decode(b"\xef\xbb\xbfa", "utf8").unwrap(), "\u{feff}a");
        assert_eq!(decode(b"\xd6\xd0\xce\xc4", "gb18030").unwrap(), "中文");
        assert!(decode(b"\xff", "utf-8").is_err());
        // each as Python's codecs answer (`oracle/import_diff.py` checks every code)
        assert_eq!(decode(b"\xa6\xd9", "gb18030").unwrap(), "\u{e78d}");
        assert_eq!(decode(b"\x81\x35\xf4\x37", "gb18030").unwrap(), "\u{1e3f}");
        assert_eq!(decode(b"\x90\x30\x81\x30", "gb18030").unwrap(), "\u{10000}");
        assert!(decode(b"\x80", "gb18030").is_err());
        assert!(decode(b"\xa2\xe3", "gbk").is_err());
        assert!(decode(b"\xa1\x40", "gbk").is_err());
        assert!(decode(b"\x81\x30\x81\x30", "gbk").is_err());
        assert_eq!(decode(b"\xd6\xd0", "gbk").unwrap(), "中");
    }
}
