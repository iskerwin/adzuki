//! The ledger as a long-lived database: what an editor, Rava or an app holds while a person works.
//!
//! - Files can be replaced in memory (unsaved buffers, edits not yet written); everything else reads from the source.
//! - A file whose text hasn't changed isn't parsed again.
//! - Every entry has an [`EntryId`] that survives edits elsewhere in its file and reloads.
//!
//! The result of [`Db::load`] is exactly what [`crate::load`] gives for the same texts, file ids aside: the Db gives
//! each path one id for its lifetime, so a cached parse stays valid when the include order changes.

use std::collections::HashMap;
use std::ops::Range;

use adzuki_core::FileId;
use adzuki_syntax::parse;

use crate::loader::{finish, load_parsed_with};
use crate::{FileSource, Overlay, Parsed, Stage, path};

/// An entry's identity while the Db lives. Not written into files.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EntryId(pub u64);

/// A loaded ledger, with the id of each entry that comes from a file (`None` for one a plugin made).
pub struct Loaded {
    pub ledger: Parsed,
    pub ids: Vec<Option<EntryId>>,
}

struct Cached {
    text: String,
    parsed: adzuki_syntax::Parsed,
}

pub struct Db<S> {
    root: String,
    source: Overlay<S>,
    file_ids: HashMap<String, FileId>,
    cache: HashMap<String, Cached>,
    /// Per file: each entry's span (bytes) and id, sorted by start.
    spans: HashMap<String, Vec<(Range<usize>, EntryId)>>,
    next: u64,
}

impl<S: FileSource> Db<S> {
    pub fn new(root: &str, source: S) -> Self {
        Self {
            root: path::normalize(root),
            source: Overlay::new(source),
            file_ids: HashMap::new(),
            cache: HashMap::new(),
            spans: HashMap::new(),
            next: 0,
        }
    }

    pub fn root(&self) -> &str {
        &self.root
    }

    /// The text `path` reads as now.
    pub fn text(&self, path: &str) -> Option<String> {
        self.source.read(path).ok()
    }

    /// `path` reads as `text` from now on. Entries outside the part that changed keep their ids.
    pub fn set_file(&mut self, path: &str, text: impl Into<String>) {
        let text = text.into();
        if let Some(old) = self.text(path) {
            let pre = common_prefix(&old, &text);
            let suf = common_suffix(&old[pre..], &text[pre..]);
            self.shift(path, pre..old.len() - suf, text.len() - suf - pre);
        }
        self.source.set(path, text);
    }

    /// Applies `edits` to `path`. Entries the edits don't touch keep their ids.
    pub fn apply(&mut self, path: &str, edits: &[(Range<usize>, String)]) {
        let Some(old) = self.text(path) else { return };
        let mut sorted: Vec<_> = edits.iter().collect();
        sorted.sort_by_key(|e| std::cmp::Reverse(e.0.start));
        let mut text = old;
        for (r, t) in &sorted {
            text.replace_range(r.clone(), t);
            self.shift(path, r.clone(), t.len());
        }
        self.source.set(path, text);
    }

    /// Moves the spans of `path` through replacing `r` with `len` bytes: those after it move, those it touches lose
    /// their id.
    fn shift(&mut self, path: &str, r: Range<usize>, len: usize) {
        let Some(spans) = self.spans.get_mut(path) else {
            return;
        };
        let grow = len as isize - r.len() as isize;
        spans.retain_mut(|(s, _)| {
            let touches = if r.is_empty() {
                r.start > s.start && r.start < s.end
            } else {
                r.start < s.end && r.end > s.start
            };
            if touches {
                return false;
            }
            if r.end <= s.start {
                *s = (s.start as isize + grow) as usize..(s.end as isize + grow) as usize;
            }
            true
        });
    }

    /// Loads the ledger to `stage`, parsing only files whose text changed.
    pub fn load(&mut self, stage: Stage) -> Loaded {
        let Self {
            root,
            source,
            file_ids,
            cache,
            ..
        } = self;
        let mut parse_file = |_next: FileId, file: &str, text: &str| {
            let n = file_ids.len();
            let id = *file_ids
                .entry(file.to_owned())
                .or_insert_with(|| FileId(u32::try_from(n).expect("fewer than 4 billion files")));
            if let Some(c) = cache.get(file).filter(|c| c.text == text) {
                return (id, c.parsed.clone());
            }
            let parsed = parse(id, file, text);
            cache.insert(
                file.to_owned(),
                Cached {
                    text: text.to_owned(),
                    parsed: parsed.clone(),
                },
            );
            (id, parsed)
        };
        let parsed = load_parsed_with(root, &*source, &mut parse_file);
        let paths: HashMap<FileId, String> = parsed
            .files
            .iter()
            .map(|f| (f.id, f.path.clone()))
            .collect();
        self.assign_ids(&parsed, &paths);
        let ledger = finish(&self.root, &self.source, parsed, stage);
        let ids = ledger
            .directives
            .iter()
            .map(|d| {
                let path = paths.get(&d.span.file)?;
                let spans = self.spans.get(path)?;
                let r = d.span.range();
                spans
                    .binary_search_by_key(&r.start, |s| s.0.start)
                    .ok()
                    .filter(|&i| spans[i].0 == r)
                    .map(|i| spans[i].1)
            })
            .collect();
        Loaded { ledger, ids }
    }

    /// Gives every parsed entry an id: the one its span had, or a new one.
    fn assign_ids(&mut self, parsed: &Parsed, paths: &HashMap<FileId, String>) {
        let mut by_file: HashMap<&str, Vec<Range<usize>>> = HashMap::new();
        for d in &parsed.directives {
            if let Some(p) = paths.get(&d.span.file) {
                by_file.entry(p).or_default().push(d.span.range());
            }
        }
        let mut spans = HashMap::new();
        for (path, mut ranges) in by_file {
            ranges.sort_by_key(|r| r.start);
            let old: HashMap<(usize, usize), EntryId> = self
                .spans
                .remove(path)
                .unwrap_or_default()
                .into_iter()
                .map(|(r, id)| ((r.start, r.end), id))
                .collect();
            let v: Vec<_> = ranges
                .into_iter()
                .map(|r| {
                    let id = old.get(&(r.start, r.end)).copied().unwrap_or_else(|| {
                        self.next += 1;
                        EntryId(self.next)
                    });
                    (r, id)
                })
                .collect();
            spans.insert(path.to_owned(), v);
        }
        self.spans = spans;
    }

    /// The file and span of the entry `id`.
    pub fn locate(&self, id: EntryId) -> Option<(&str, Range<usize>)> {
        self.spans.iter().find_map(|(p, v)| {
            v.iter()
                .find(|s| s.1 == id)
                .map(|s| (p.as_str(), s.0.clone()))
        })
    }
}

fn common_prefix(a: &str, b: &str) -> usize {
    let n = a.bytes().zip(b.bytes()).take_while(|(x, y)| x == y).count();
    (0..=n).rev().find(|&i| a.is_char_boundary(i)).unwrap_or(0)
}

fn common_suffix(a: &str, b: &str) -> usize {
    let n = a
        .bytes()
        .rev()
        .zip(b.bytes().rev())
        .take_while(|(x, y)| x == y)
        .count();
    (0..=n)
        .rev()
        .find(|&i| a.is_char_boundary(a.len() - i) && b.is_char_boundary(b.len() - i))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Mem(HashMap<String, String>);

    impl FileSource for Mem {
        fn read(&self, p: &str) -> Result<String, crate::SourceError> {
            self.0.get(p).cloned().ok_or(crate::SourceError::NotFound)
        }
        fn glob(&self, p: &str) -> Result<Vec<String>, crate::SourceError> {
            Ok(self
                .0
                .contains_key(p)
                .then(|| p.to_owned())
                .into_iter()
                .collect())
        }
        fn exists(&self, p: &str) -> bool {
            self.0.contains_key(p)
        }
        fn walk(&self, _: &str) -> Result<Vec<crate::WalkDir>, crate::SourceError> {
            Ok(Vec::new())
        }
    }

    const MAIN: &str =
        "include \"j.bean\"\n2024-01-01 open Assets:Cash\n2024-01-01 open Expenses:Food\n";
    const J: &str = "2024-01-02 * \"a\"\n  Expenses:Food 1 CNY\n  Assets:Cash\n\n2024-01-03 * \"b\"\n  Expenses:Food 2 CNY\n  Assets:Cash\n";

    fn db() -> Db<Mem> {
        Db::new(
            "/l/main.bean",
            Mem(HashMap::from([
                ("/l/main.bean".into(), MAIN.into()),
                ("/l/j.bean".into(), J.into()),
            ])),
        )
    }

    fn id_of(l: &Loaded, narration: &str) -> EntryId {
        let i = l
            .ledger
            .directives
            .iter()
            .position(|d| matches!(&d.kind, adzuki_core::data::Kind::Transaction { narration: n, .. } if n == narration))
            .unwrap();
        l.ids[i].unwrap()
    }

    #[test]
    fn same_result_as_load() {
        let mut db = db();
        let a = db.load(Stage::Full).ledger;
        let b = crate::load("/l/main.bean", &db.source, Stage::Full);
        assert_eq!(a.directives.len(), b.directives.len());
        assert_eq!(format!("{:?}", a.errors), format!("{:?}", b.errors));
    }

    #[test]
    fn ids_survive_edits_around_them() {
        let mut db = db();
        let l = db.load(Stage::Full);
        let (a, b) = (id_of(&l, "a"), id_of(&l, "b"));
        // insert an entry before both
        db.apply(
            "/l/j.bean",
            &[(
                0..0,
                "2024-01-02 * \"z\"\n  Expenses:Food 3 CNY\n  Assets:Cash\n\n".into(),
            )],
        );
        let l = db.load(Stage::Full);
        assert_eq!((id_of(&l, "a"), id_of(&l, "b")), (a, b));
        // change "a" through the whole text, as an editor syncing its buffer would
        let text = db.text("/l/j.bean").unwrap().replace("\"a\"", "\"A\"");
        db.set_file("/l/j.bean", text);
        let l = db.load(Stage::Full);
        assert_ne!(id_of(&l, "A"), a);
        assert_eq!(id_of(&l, "b"), b);
        assert_eq!(db.locate(b).map(|(p, _)| p), Some("/l/j.bean"));
    }

    #[test]
    fn unchanged_files_are_not_parsed_again() {
        let mut db = db();
        db.load(Stage::Parse);
        let before = db.cache.get("/l/main.bean").map(|c| c.text.as_ptr());
        db.set_file("/l/j.bean", J.replace('2', "3"));
        db.load(Stage::Parse);
        assert_eq!(
            db.cache.get("/l/main.bean").map(|c| c.text.as_ptr()),
            before
        );
    }
}
