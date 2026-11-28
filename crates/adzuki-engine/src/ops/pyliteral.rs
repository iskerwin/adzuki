//! The Python literals plugin configurations are written in.
//!
//! Beancount `eval`s a plugin's configuration string. adzuki reads the
//! literal forms only (docs/deviations.md): strings, numbers, `None`,
//! `True`/`False`, and lists, tuples, sets and dicts of them. Anything else
//! is an error, reported as Python reports the exception.

#[derive(Clone, Debug, PartialEq)]
pub enum Py {
    None,
    Bool(bool),
    Int(i128),
    Float(f64),
    Str(String),
    /// A list, tuple or set.
    Seq(Vec<Py>),
    Dict(Vec<(Py, Py)>),
}

pub fn parse(text: &str) -> Result<Py, String> {
    let mut p = Lit {
        s: text.as_bytes(),
        i: 0,
    };
    let v = p.value()?;
    p.ws();
    if p.i != p.s.len() {
        return Err(format!("adzuki reads only literal configurations: {text}"));
    }
    Ok(v)
}

struct Lit<'a> {
    s: &'a [u8],
    i: usize,
}

impl Lit<'_> {
    fn ws(&mut self) {
        while self.s.get(self.i).is_some_and(u8::is_ascii_whitespace) {
            self.i += 1;
        }
    }

    fn eat(&mut self, c: u8) -> bool {
        self.ws();
        if self.s.get(self.i) == Some(&c) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    /// Items up to `close`, with an optional trailing comma.
    fn items(
        &mut self,
        close: u8,
        mut item: impl FnMut(&mut Self) -> Result<(), String>,
    ) -> Result<(), String> {
        loop {
            if self.eat(close) {
                return Ok(());
            }
            item(self)?;
            if !self.eat(b',') {
                return if self.eat(close) {
                    Ok(())
                } else {
                    Err("invalid literal".into())
                };
            }
        }
    }

    fn value(&mut self) -> Result<Py, String> {
        self.ws();
        let Some(&c) = self.s.get(self.i) else {
            return Err("empty configuration".into());
        };
        match c {
            b'{' => {
                self.i += 1;
                let (mut pairs, mut set, mut is_set) = (Vec::new(), Vec::new(), false);
                self.items(b'}', |p| {
                    let k = p.value()?;
                    if p.eat(b':') {
                        pairs.push((k, p.value()?));
                    } else {
                        is_set = true;
                        set.push(k);
                    }
                    Ok(())
                })?;
                match (is_set, pairs.is_empty()) {
                    (false, _) => Ok(Py::Dict(pairs)),
                    (true, true) => Ok(Py::Seq(set)),
                    (true, false) => Err("invalid literal".into()),
                }
            }
            b'[' | b'(' => {
                self.i += 1;
                let mut out = Vec::new();
                self.items(if c == b'[' { b']' } else { b')' }, |p| {
                    out.push(p.value()?);
                    Ok(())
                })?;
                Ok(Py::Seq(out))
            }
            b'\'' | b'"' => {
                // Adjacent literals concatenate, as in Python.
                let mut s = self.string()?;
                while matches!(self.peek(), Some(b'\'' | b'"')) {
                    s.push_str(&self.string()?);
                }
                Ok(Py::Str(s))
            }
            b'-' | b'+' | b'.' | b'0'..=b'9' => self.number(),
            _ => {
                let start = self.i;
                while self
                    .s
                    .get(self.i)
                    .is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_')
                {
                    self.i += 1;
                }
                match &self.s[start..self.i] {
                    b"None" => Ok(Py::None),
                    b"True" => Ok(Py::Bool(true)),
                    b"False" => Ok(Py::Bool(false)),
                    _ => Err("adzuki reads only literal configurations".into()),
                }
            }
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.ws();
        self.s.get(self.i).copied()
    }

    fn number(&mut self) -> Result<Py, String> {
        let start = self.i;
        if matches!(self.s.get(self.i), Some(b'-' | b'+')) {
            self.i += 1;
        }
        while self.s.get(self.i).is_some_and(|c| {
            c.is_ascii_digit()
                || matches!(c, b'.' | b'e' | b'E' | b'_')
                || (matches!(c, b'+' | b'-') && matches!(self.s[self.i - 1], b'e' | b'E'))
        }) {
            self.i += 1;
        }
        let text: String = std::str::from_utf8(&self.s[start..self.i])
            .map_err(|e| e.to_string())?
            .replace('_', "");
        if text.contains(['.', 'e', 'E']) {
            text.parse::<f64>()
                .map(Py::Float)
                .map_err(|e| e.to_string())
        } else {
            text.parse::<i128>().map(Py::Int).map_err(|e| e.to_string())
        }
    }

    /// A quoted string with the common escapes.
    fn string(&mut self) -> Result<String, String> {
        self.ws();
        let Some(&q) = self.s.get(self.i).filter(|c| **c == b'\'' || **c == b'"') else {
            return Err("expected a string".into());
        };
        self.i += 1;
        let mut out = Vec::new();
        loop {
            match self.s.get(self.i) {
                None | Some(b'\n') => return Err("unterminated string".into()),
                Some(&c) if c == q => {
                    self.i += 1;
                    return String::from_utf8(out).map_err(|e| e.to_string());
                }
                Some(b'\\') => {
                    let c = *self.s.get(self.i + 1).ok_or("unterminated string")?;
                    match c {
                        b'n' => out.push(b'\n'),
                        b't' => out.push(b'\t'),
                        b'\\' | b'\'' | b'"' => out.push(c),
                        // Python keeps unknown escapes, backslash included (`\.` in a regex).
                        _ => out.extend([b'\\', c]),
                    }
                    self.i += 2;
                }
                Some(&c) => {
                    out.push(c);
                    self.i += 1;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literals() {
        let s = |x: &str| Py::Str(x.into());
        assert_eq!(
            parse(r#"{'Assets:.*': 'USD', "Income\.x": "E.*",}"#),
            Ok(Py::Dict(vec![
                (s("Assets:.*"), s("USD")),
                (s(r"Income\.x"), s("E.*"))
            ]))
        );
        assert_eq!(
            parse("{'name': None, 'kind': ['a', 'b'], 'x': ('c',)}"),
            Ok(Py::Dict(vec![
                (s("name"), Py::None),
                (s("kind"), Py::Seq(vec![s("a"), s("b")])),
                (s("x"), Py::Seq(vec![s("c")])),
            ]))
        );
        assert_eq!(parse("0.05"), Ok(Py::Float(0.05)));
        assert_eq!(parse("1"), Ok(Py::Int(1)));
        assert_eq!(parse("'a' 'b'"), Ok(s("ab")));
        assert!(parse("dict(a='b')").is_err());
        assert!(parse("{'a': 1").is_err());
    }
}
