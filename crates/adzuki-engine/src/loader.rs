use std::collections::{HashSet, VecDeque};
use std::sync::Arc;

use adzuki_core::FileId;
use adzuki_core::data::{Directive, Error, ErrorKind};
use adzuki_syntax::options::{OptValue, Options};
use adzuki_syntax::{Token, parse};

use crate::{FileSource, SourceError, path};

/// One source file as it was read.
#[derive(Clone, Debug)]
pub struct SourceFile {
    pub id: FileId,
    /// Absolute, normalized.
    pub path: String,
    /// Shared with the parse it came from, so a cached file costs nothing to load again.
    pub text: Arc<str>,
    /// Every token, trivia included.
    pub tokens: Arc<[Token]>,
}

/// A ledger parsed but not yet booked: what `loader._parse_recursive`
/// returns, with the entries sorted as `loader._load` sorts them.
#[derive(Debug, Default)]
pub struct Parsed {
    /// In the order Python's loader parses them: breadth-first from the root.
    pub files: Vec<SourceFile>,
    /// All files' entries, in `entry_sortkey` order.
    pub directives: Vec<Directive>,
    /// Parse errors, and `LoadError`s at `<load>:0`, in the order Python reports them.
    pub errors: Vec<Error>,
    /// The root file's options, with `operating_currency` gathered from all files.
    pub options: Options,
}

impl Parsed {
    /// All parsed paths, sorted, as Python stores them in `options["include"]`.
    pub fn sorted_paths(&self) -> Vec<&str> {
        let mut v: Vec<&str> = self.files.iter().map(|f| f.path.as_str()).collect();
        v.sort_unstable();
        v
    }
}

/// `beancount.utils.encryption.is_encrypted_file`.
fn is_encrypted(file: &str, text: &str) -> bool {
    let ext = file
        .rsplit('/')
        .next()
        .and_then(|name| name.rsplit_once('.'))
        .map(|(_, e)| e);
    match ext {
        Some("gpg") => true,
        Some("asc") => text
            .get(..1024)
            .unwrap_or(text)
            .contains("--BEGIN PGP MESSAGE--"),
        _ => false,
    }
}

fn load_error(message: String) -> Error {
    Error {
        kind: ErrorKind::LoadError,
        file: "<load>".into(),
        line: 0,
        message,
    }
}

/// Parse `root` and every file it includes, the way `beancount.loader` does:
/// a FIFO queue, duplicates skipped with an error, missing files reported.
/// Includes come from each file's parsed options, so `option "include"`
/// counts too, and a file's includes are queued after it is parsed.
/// How far [`load`] goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// Parsed and sorted, as the loader has entries before booking.
    Parse,
    /// Then booked.
    Book,
    /// Everything `loader.load_file` does: then plugins and validation.
    Full,
}

/// Load `root` as `beancount.loader.load_file` does, up to `stage`.
pub fn load(root: &str, src: &dyn FileSource, stage: Stage) -> Parsed {
    let root = path::normalize(root);
    finish(&root, src, load_parsed(&root, src), stage)
}

/// Booking, then plugins and validation, of a parsed ledger, up to `stage`.
pub(crate) fn finish(root: &str, src: &dyn FileSource, mut out: Parsed, stage: Stage) -> Parsed {
    if stage == Stage::Parse {
        return out;
    }
    let (entries, errors) = crate::booking::book(std::mem::take(&mut out.directives), &out.options);
    out.errors.extend(errors);
    out.directives = entries;
    if stage == Stage::Full {
        let ctx = crate::ops::Context {
            options: &out.options,
            filename: root,
            fs: src,
        };
        let (entries, errors) = crate::ops::finish(
            std::mem::take(&mut out.directives),
            std::mem::take(&mut out.errors),
            &ctx,
        );
        out.directives = entries;
        out.errors = errors;
    }
    out
}

pub fn load_parsed(root: &str, src: &dyn FileSource) -> Parsed {
    let found = discover(root, src, &mut |id, file, text| {
        (id, Arc::new(FileParse::new(id, file, text)))
    });
    assemble(found)
}

/// One file read and parsed: what a cache can keep while its text is the same.
#[derive(Debug)]
pub(crate) struct FileParse {
    pub text: Arc<str>,
    pub tokens: Arc<[Token]>,
    /// In file order.
    pub directives: Vec<Directive>,
    pub errors: Vec<Error>,
    pub options: Options,
}

impl FileParse {
    pub fn new(id: FileId, file: &str, text: String) -> Self {
        let p = parse(id, file, &text);
        Self {
            text: text.into(),
            tokens: p.tokens.into(),
            directives: p.directives,
            errors: p.errors,
            options: p.options,
        }
    }
}

/// Parses one file for [`discover`]: `(next id, path, text)` to `(id, parse)`.
pub(crate) type ParseFile<'a> = dyn FnMut(FileId, &str, String) -> (FileId, Arc<FileParse>) + 'a;

/// The files of a ledger, found by following includes, with their parses; nothing sorted yet.
pub(crate) struct Discovered {
    pub files: Vec<SourceFile>,
    /// Aligned with `files`.
    pub parses: Vec<Arc<FileParse>>,
    /// Parse errors and load errors, in the order Python reports them.
    pub errors: Vec<Error>,
    pub options: Options,
}

/// Follows the includes from `root`, with `parse_file(next_id, path, text)` parsing each file: it may reuse an
/// earlier parse, under the file id that parse has (ids need not follow the order files are read in).
pub(crate) fn discover(
    root: &str,
    src: &dyn FileSource,
    parse_file: &mut ParseFile<'_>,
) -> Discovered {
    let mut out = Discovered {
        files: Vec::new(),
        parses: Vec::new(),
        errors: Vec::new(),
        options: Options::default(),
    };
    let mut queue = VecDeque::from([path::normalize(root)]);
    let mut seen = HashSet::new();
    let mut top: Option<Options> = None;
    let mut currencies: Vec<String> = Vec::new();

    while let Some(file) = queue.pop_front() {
        if seen.contains(&file) {
            out.errors
                .push(load_error(format!("Duplicate filename parsed: \"{file}\"")));
            continue;
        }
        let text = match src.read(&file) {
            Ok(t) => t,
            Err(SourceError::NotFound) => {
                out.errors
                    .push(load_error(format!("File \"{file}\" does not exist")));
                continue;
            }
            Err(e) => {
                out.errors.push(load_error(format!(
                    "File \"{file}\" could not be read: {e}"
                )));
                continue;
            }
        };
        // Python decrypts these with gpg; adzuki cannot run gpg (iOS), so it
        // refuses them rather than parse ciphertext (deviation 2).
        if is_encrypted(&file, &text) {
            out.errors.push(load_error(format!(
                "File \"{file}\" is encrypted, which adzuki does not support"
            )));
            continue;
        }
        seen.insert(file.clone());
        let next = FileId(u32::try_from(out.files.len()).expect("fewer than 4 billion files"));
        let (id, parsed) = parse_file(next, &file, text);
        out.errors.extend(parsed.errors.iter().cloned());

        // Like Python, every include goes through glob, literal paths too, so
        // a missing include is "does not match", not "does not exist".
        let cwd = path::dirname(&file).to_owned();
        for inc in parsed.options.includes() {
            match src.glob(&path::join(&cwd, inc)) {
                Ok(m) if !m.is_empty() => queue.extend(m.into_iter().map(|p| path::normalize(&p))),
                Ok(_) => out.errors.push(load_error(format!(
                    "File glob \"{inc}\" does not match any files"
                ))),
                Err(e) => out
                    .errors
                    .push(load_error(format!("File glob \"{inc}\" failed: {e}"))),
            }
        }
        if let Some(OptValue::List(list)) = parsed.options.get("operating_currency") {
            currencies.extend(list.iter().filter_map(|v| match v {
                OptValue::Str(s) => Some(s.clone()),
                _ => None,
            }));
        }
        if top.is_none() {
            top = Some(parsed.options.clone());
        }
        out.files.push(SourceFile {
            id,
            path: file,
            text: parsed.text.clone(),
            tokens: parsed.tokens.clone(),
        });
        out.parses.push(parsed);
    }

    let mut options = top.unwrap_or_default();
    let mut unique: Vec<String> = Vec::new();
    for c in currencies {
        if !unique.contains(&c) {
            unique.push(c);
        }
    }
    options.set_list(
        "operating_currency",
        unique.into_iter().map(OptValue::Str).collect(),
    );
    out.options = options;
    out
}

/// The discovered files' entries in one list, sorted as `loader._load` sorts them.
pub(crate) fn assemble(found: Discovered) -> Parsed {
    let mut directives = Vec::new();
    for p in found.parses {
        match Arc::try_unwrap(p) {
            Ok(p) => directives.extend(p.directives),
            Err(p) => directives.extend(p.directives.iter().cloned()),
        }
    }
    // `entries.sort(key=entry_sortkey)`: stable, and the key has no file name.
    directives.sort_by_key(Directive::sort_key);
    Parsed {
        files: found.files,
        directives,
        errors: found.errors,
        options: found.options,
    }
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
            if !pattern.contains('*') {
                return Ok(self
                    .0
                    .get_key_value(pattern)
                    .map(|(k, _)| (*k).to_owned())
                    .into_iter()
                    .collect());
            }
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
        fn exists(&self, p: &str) -> bool {
            self.0.contains_key(p)
        }
        fn walk(&self, _: &str) -> Result<Vec<crate::WalkDir>, SourceError> {
            Ok(Vec::new())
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
        let d = load_parsed("/l/main.bean", &src);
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
                "syntax error, unexpected INDENT",
                "File glob \"gone.bean\" does not match any files",
                "Duplicate filename parsed: \"/l/j/2024.bean\"",
                "Duplicate filename parsed: \"/l/a.bean\"",
            ]
        );
    }

    #[test]
    fn only_a_missing_root_does_not_exist() {
        let d = load_parsed("/l/nope.bean", &Mem(HashMap::new()));
        assert!(d.files.is_empty());
        assert_eq!(
            d.errors
                .iter()
                .map(|e| e.message.as_str())
                .collect::<Vec<_>>(),
            ["File \"/l/nope.bean\" does not exist"]
        );
    }

    #[test]
    fn encrypted_includes_are_refused() {
        let src = Mem(HashMap::from([
            (
                "/l/main.bean",
                "include \"s.gpg\"\ninclude \"t.asc\"\ninclude \"u.asc\"\n",
            ),
            ("/l/s.gpg", "binary"),
            ("/l/t.asc", "-----BEGIN PGP MESSAGE-----\n"),
            ("/l/u.asc", "2024-01-01 open Assets:A\n"),
        ]));
        let d = load_parsed("/l/main.bean", &src);
        let order: Vec<&str> = d.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(order, ["/l/main.bean", "/l/u.asc"]);
        assert_eq!(d.errors.len(), 2);
    }

    #[test]
    fn include_option_and_directive_both_load() {
        let src = Mem(HashMap::from([
            (
                "/l/main.bean",
                "option \"include\" \"a.bean\"\ninclude \"b.bean\" 1\n  include \"c.bean\"\n",
            ),
            ("/l/a.bean", ""),
            ("/l/c.bean", ""),
        ]));
        let d = load_parsed("/l/main.bean", &src);
        let order: Vec<&str> = d.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(order, ["/l/main.bean", "/l/a.bean", "/l/c.bean"]);
    }
}
