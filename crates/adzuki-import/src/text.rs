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
        "gb18030" | "gbk" | "cp936" => {
            let enc = if norm == "gb18030" {
                encoding_rs::GB18030
            } else {
                encoding_rs::GBK
            };
            let (text, had_errors) = enc.decode_without_bom_handling(bytes);
            if had_errors {
                return Err(format!("not {name}"));
            }
            text.into_owned()
        }
        _ => return Err(format!("unknown encoding: {name}")),
    };
    Ok(text.replace("\r\n", "\n").replace('\r', "\n"))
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
    }
}
