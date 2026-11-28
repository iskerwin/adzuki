use adzuki_core::FileId;
use adzuki_syntax::{TokenKind, lex};

use crate::{FileSource, SourceError, path};

/// One source file as it was read.
#[derive(Clone, Debug)]
pub struct SourceFile {
    pub id: FileId,
    /// Absolute, normalized.
    pub path: String,
    pub text: String,
}

/// A load-level error. Python reports these as `LoadError` at `<load>:0`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadError {
    pub message: String,
}

#[derive(Debug, Default)]
pub struct Discovery {
    /// In the order Python's loader parses them: breadth-first from the root.
    pub files: Vec<SourceFile>,
    pub errors: Vec<LoadError>,
}

impl Discovery {
    /// All parsed paths, sorted, as Python stores them in `options["include"]`.
    pub fn sorted_paths(&self) -> Vec<&str> {
        let mut v: Vec<&str> = self.files.iter().map(|f| f.path.as_str()).collect();
        v.sort_unstable();
        v
    }
}

/// Read `root` and every file it includes, the way `beancount.loader` does:
/// a FIFO queue, duplicates skipped with an error, missing files reported.
pub fn discover(root: &str, src: &dyn FileSource) -> Discovery {
    let mut out = Discovery::default();
    let mut queue = std::collections::VecDeque::from([path::normalize(root)]);
    let mut seen = std::collections::HashSet::new();

    while let Some(file) = queue.pop_front() {
        if seen.contains(&file) {
            out.errors.push(LoadError {
                message: format!("Duplicate filename parsed: \"{file}\""),
            });
            continue;
        }
        let text = match src.read(&file) {
            Ok(t) => t,
            Err(SourceError::NotFound) => {
                out.errors.push(LoadError {
                    message: format!("File \"{file}\" does not exist"),
                });
                continue;
            }
            Err(e) => {
                out.errors.push(LoadError {
                    message: format!("File \"{file}\" could not be read: {e}"),
                });
                continue;
            }
        };
        seen.insert(file.clone());
        let id = FileId(u32::try_from(out.files.len()).expect("fewer than 4 billion files"));
        let cwd = path::dirname(&file).to_owned();

        // Like Python, every include goes through glob, literal paths too, so
        // a missing include is "does not match", not "does not exist".
        for inc in includes(&text) {
            match src.glob(&path::join(&cwd, &inc)) {
                Ok(m) if !m.is_empty() => queue.extend(m.into_iter().map(|p| path::normalize(&p))),
                Ok(_) => out.errors.push(LoadError {
                    message: format!("File glob \"{inc}\" does not match any files"),
                }),
                Err(e) => out.errors.push(LoadError {
                    message: format!("File glob \"{inc}\" failed: {e}"),
                }),
            }
        }
        out.files.push(SourceFile {
            id,
            path: file,
            text,
        });
    }
    out
}

/// `include "..."` directives: the keyword first on its line (indented or
/// not), then a string, then nothing but whitespace or a comment. Matches
/// Python 3.2.3, checked with the oracle. The M1a parser will replace this scan.
fn includes(text: &str) -> Vec<String> {
    let toks = lex(FileId(0), text);
    let mut out = Vec::new();
    let mut line_start = true;
    let mut i = 0;
    while i < toks.len() {
        let t = toks[i];
        if line_start && t.kind == TokenKind::Word && t.text(text) == "include" {
            let mut j = i + 1;
            let skip_ws = |j: &mut usize| {
                while toks
                    .get(*j)
                    .is_some_and(|t| t.kind == TokenKind::Whitespace)
                {
                    *j += 1;
                }
            };
            skip_ws(&mut j);
            if let Some(s) = toks.get(j).filter(|t| t.kind == TokenKind::String) {
                let mut k = j + 1;
                skip_ws(&mut k);
                if toks.get(k).is_some_and(|t| t.kind == TokenKind::Comment) {
                    k += 1;
                }
                if toks.get(k).is_none_or(|t| t.kind == TokenKind::Newline) {
                    out.push(unquote(s.text(text)));
                }
            }
        }
        // Python still loads an indented include (and reports the indent as a
        // syntax error), so leading whitespace keeps us at the line start.
        line_start =
            t.kind == TokenKind::Newline || (line_start && t.kind == TokenKind::Whitespace);
        i += 1;
    }
    out
}

/// Strip quotes and resolve `\"` and `\\`.
fn unquote(s: &str) -> String {
    let inner = &s[1..s.len() - 1];
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(n) = chars.next() {
                out.push(n);
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    struct Mem(HashMap<&'static str, &'static str>);

    impl FileSource for Mem {
        fn read(&self, p: &str) -> Result<String, SourceError> {
            self.0
                .get(p)
                .map(|s| (*s).to_owned())
                .ok_or(SourceError::NotFound)
        }
        fn glob(&self, pattern: &str) -> Result<Vec<String>, SourceError> {
            let prefix = pattern.trim_end_matches("*.bean");
            let mut v: Vec<String> = self
                .0
                .keys()
                .filter(|k| k.starts_with(prefix) && k.ends_with(".bean"))
                .map(|k| (*k).to_owned())
                .collect();
            v.sort();
            Ok(v)
        }
    }

    #[test]
    fn breadth_first_with_duplicates_missing_and_globs() {
        let src = Mem(HashMap::from([
            (
                "/l/main.bean",
                "include \"a.bean\" ; first\ninclude \"j/*.bean\"\n  include \"indented.bean\"\ninclude \"gone.bean\"\n",
            ),
            ("/l/a.bean", "include \"./j/2024.bean\"\n"),
            ("/l/j/2023.bean", ""),
            ("/l/j/2024.bean", "include \"../a.bean\"\n"),
            ("/l/indented.bean", ""),
        ]));
        let d = discover("/l/main.bean", &src);
        let order: Vec<&str> = d.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(
            order,
            [
                "/l/main.bean",
                "/l/a.bean",
                "/l/j/2023.bean",
                "/l/j/2024.bean",
                "/l/indented.bean"
            ]
        );
        let msgs: Vec<&str> = d.errors.iter().map(|e| e.message.as_str()).collect();
        assert_eq!(
            msgs,
            [
                "File glob \"gone.bean\" does not match any files",
                "Duplicate filename parsed: \"/l/j/2024.bean\"",
                "Duplicate filename parsed: \"/l/a.bean\"",
            ]
        );
    }

    #[test]
    fn only_a_missing_root_does_not_exist() {
        let d = discover("/l/nope.bean", &Mem(HashMap::new()));
        assert!(d.files.is_empty());
        assert_eq!(
            d.errors,
            [LoadError {
                message: "File \"/l/nope.bean\" does not exist".to_owned()
            }]
        );
    }

    #[test]
    fn include_must_be_first_on_its_line_with_a_clean_tail() {
        assert_eq!(
            includes(
                "include \"x\" ; c\n  include \"y\"\ninclude \"z\" 1\ninclude\t\"w\"\nfoo include \"v\"\ninclude \"a\\\"b\""
            ),
            ["x", "y", "w", "a\"b"]
        );
    }
}
