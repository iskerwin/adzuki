//! The ledger as a long-lived database: what an editor, Rava or an app holds while a person works.
//!
//! - Files can be replaced in memory (unsaved buffers, edits not yet written); everything else reads from the source.
//! - A file whose text hasn't changed isn't parsed again.
//! - Every entry has an [`EntryId`] that survives edits elsewhere in its file and reloads.
//!
//! The result of [`Db::load`] is exactly what [`crate::load`] gives for the same texts, file ids aside: the Db gives
//! each path one id for its lifetime, so a cached parse stays valid when the include order changes.

use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};
use std::ops::Range;
use std::sync::Arc;

use adzuki_core::FileId;
use adzuki_core::data::{Booking, Directive, Error};
use adzuki_syntax::options::Options;

use crate::SourceError;
use crate::booking::{BookState, Booker, incomplete};
use crate::loader::{FileParse, Files, Refused, discover, read};
use crate::{FileSource, Overlay, Parsed, Stage, path};

/// By default, booking keeps a checkpoint at the first date boundary after every this many entries.
const CHECKPOINT_EVERY: usize = 256;

/// Booking's state before the entry at `at` of the sorted order, which is the first of its date.
struct Checkpoint {
    at: usize,
    /// Booked entries before it.
    booked: usize,
    /// Booking errors before it.
    errors: usize,
    state: BookState,
}

/// What the last load booked, to resume from.
#[derive(Default)]
struct Booked {
    /// The sorted entries, as (parse, index in it).
    order: Vec<(Arc<FileParse>, usize)>,
    options: Option<Options>,
    methods: HashMap<String, Booking>,
    entries: Vec<Directive>,
    errors: Vec<Error>,
    checkpoints: Vec<Checkpoint>,
}

/// An entry's identity while the Db lives. Not written into files.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EntryId(pub u64);

/// A loaded ledger, with the id of each entry that comes from a file (`None` for one a plugin made).
pub struct Loaded {
    pub ledger: Parsed,
    pub ids: Vec<Option<EntryId>>,
}

pub struct Db<S> {
    root: String,
    source: Overlay<S>,
    file_ids: HashMap<String, FileId>,
    cache: HashMap<String, Arc<FileParse>>,
    /// Files whose cached parse is of the text they read as now: these are not read again.
    clean: HashSet<String>,
    /// Include patterns and the files they matched.
    globs: HashMap<String, Vec<String>>,
    booked: Booked,
    checkpoint_every: usize,
    /// Per file: each entry's span (bytes) and id, sorted by start.
    spans: HashMap<String, Vec<(Range<usize>, EntryId)>>,
    next: u64,
}

impl<S: FileSource> Db<S> {
    pub fn new(root: &str, source: S) -> Self {
        Self {
            root: path::normalize(root),
            source: Overlay::new(source),
            file_ids: HashMap::default(),
            cache: HashMap::default(),
            clean: HashSet::default(),
            globs: HashMap::default(),
            booked: Booked::default(),
            checkpoint_every: CHECKPOINT_EVERY,
            spans: HashMap::default(),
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
        self.touched(path);
    }

    /// `path` may read differently from its source now (the file changed on disk): it is read again at the next
    /// load, and include patterns are matched again.
    pub fn refresh(&mut self, path: &str) {
        self.clean.remove(path);
        self.globs.clear();
    }

    /// Every file is read again at the next load, and include patterns are matched again.
    pub fn refresh_all(&mut self) {
        self.clean.clear();
        self.globs.clear();
    }

    fn touched(&mut self, path: &str) {
        self.clean.remove(path);
        // a file new to the Db may match an include
        if !self.cache.contains_key(path) {
            self.globs.clear();
        }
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
        self.touched(path);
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

    /// Keeps booking checkpoints every `n` entries instead of the default (tests use small ones).
    #[doc(hidden)]
    pub fn with_checkpoint_every(mut self, n: usize) -> Self {
        self.checkpoint_every = n;
        self
    }

    /// Loads the ledger to `stage`, parsing only files whose text changed and booking again only from the last
    /// checkpoint before the first entry that changed.
    pub fn load(&mut self, stage: Stage) -> Loaded {
        let mut files = DbFiles {
            source: &self.source,
            file_ids: &mut self.file_ids,
            cache: &mut self.cache,
            clean: &mut self.clean,
            globs: &mut self.globs,
        };
        let found = discover(&self.root, &mut files);
        let paths: HashMap<FileId, String> =
            found.files.iter().map(|f| (f.id, f.path.clone())).collect();

        // `entries.sort(key=entry_sortkey)` over the files' entries in the order they were read: stable
        let mut keyed: Vec<_> = found
            .parses
            .iter()
            .enumerate()
            .flat_map(|(f, p)| {
                p.directives
                    .iter()
                    .enumerate()
                    .map(move |(i, d)| (d.sort_key(), f, i))
            })
            .collect();
        keyed.sort_unstable();
        let order: Vec<(Arc<FileParse>, usize)> = keyed
            .into_iter()
            .map(|(_, f, i)| (found.parses[f].clone(), i))
            .collect();
        self.assign_ids(&order, &paths);

        let mut ledger = Parsed {
            files: found.files,
            directives: Vec::new(),
            errors: found.errors,
            options: found.options,
        };
        if stage == Stage::Parse {
            ledger.directives = order
                .iter()
                .map(|(p, i)| p.directives[*i].clone())
                .collect();
        } else {
            self.book(order, &ledger.options);
            ledger.directives = self.booked.entries.clone();
            ledger.errors.extend(self.booked.errors.iter().cloned());
            ledger.errors.extend(incomplete(&ledger.directives));
            if stage == Stage::Full {
                let ctx = crate::ops::Context {
                    options: &ledger.options,
                    filename: &self.root,
                    fs: &self.source,
                };
                let (entries, errors) = crate::ops::finish(
                    std::mem::take(&mut ledger.directives),
                    std::mem::take(&mut ledger.errors),
                    &ctx,
                );
                ledger.directives = entries;
                ledger.errors = errors;
            }
        }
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

    /// Books `order`, resuming from the last load where it can.
    fn book(&mut self, order: Vec<(Arc<FileParse>, usize)>, options: &Options) {
        let entries: Vec<&Directive> = order.iter().map(|(p, i)| &p.directives[*i]).collect();
        let mut opens = HashMap::default();
        for e in &entries {
            if let adzuki_core::data::Kind::Open {
                account,
                booking: Some(b),
                ..
            } = &e.kind
            {
                opens.insert(account.clone(), *b);
            }
        }
        let every = self.checkpoint_every.max(1);
        let b = &mut self.booked;
        // the first entry that differs from last time; everything from it on is booked again
        let same_setup = b.options.as_ref() == Some(options) && b.methods == opens;
        let first_change = if same_setup {
            b.order
                .iter()
                .zip(&order)
                .position(|((p, i), (q, j))| {
                    !(Arc::ptr_eq(p, q) && i == j) && p.directives[*i] != q.directives[*j]
                })
                .unwrap_or(b.order.len().min(order.len()))
        } else {
            0
        };
        let resume = b
            .checkpoints
            .iter()
            .rposition(|c| c.at <= first_change)
            .filter(|_| same_setup);
        let mut booker = match resume {
            Some(c) => {
                b.checkpoints.truncate(c + 1);
                let cp = &b.checkpoints[c];
                b.entries.truncate(cp.booked);
                b.errors.truncate(cp.errors);
                Booker::new(
                    options,
                    opens.clone(),
                    cp.state.clone(),
                    std::mem::take(&mut b.errors),
                )
            }
            None => {
                b.checkpoints.clear();
                b.entries.clear();
                Booker::new(options, opens.clone(), BookState::default(), Vec::new())
            }
        };
        let start = b.checkpoints.last().map_or(0, |c| c.at);
        for i in start..entries.len() {
            let last = b.checkpoints.last().map(|c| c.at);
            let boundary = i == 0 || entries[i].date > entries[i - 1].date;
            if boundary && last.is_none_or(|at| i - at >= every) {
                b.checkpoints.push(Checkpoint {
                    at: i,
                    booked: b.entries.len(),
                    errors: booker.errors.len(),
                    state: booker.state(),
                });
            }
            if let Some(e) = booker.book_entry(entries[i].clone()) {
                b.entries.push(e);
            }
        }
        b.errors = std::mem::take(&mut booker.errors);
        drop(booker);
        b.order = order;
        b.options = Some(options.clone());
        b.methods = opens;
    }

    /// Gives every parsed entry an id: the one its span had, or a new one.
    fn assign_ids(&mut self, order: &[(Arc<FileParse>, usize)], paths: &HashMap<FileId, String>) {
        let mut by_file: HashMap<&str, Vec<Range<usize>>> = HashMap::default();
        for (p, i) in order {
            let d = &p.directives[*i];
            if let Some(p) = paths.get(&d.span.file) {
                by_file.entry(p).or_default().push(d.span.range());
            }
        }
        let mut spans = HashMap::default();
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

/// The Db's files as [`discover`] reads them: a clean file's parse is kept without reading it, a changed one is
/// re-parsed from its last parse.
struct DbFiles<'a, S> {
    source: &'a Overlay<S>,
    file_ids: &'a mut HashMap<String, FileId>,
    cache: &'a mut HashMap<String, Arc<FileParse>>,
    clean: &'a mut HashSet<String>,
    globs: &'a mut HashMap<String, Vec<String>>,
}

impl<S: FileSource> Files for DbFiles<'_, S> {
    fn open(&mut self, _next: FileId, path: &str) -> Result<(FileId, Arc<FileParse>), Refused> {
        let n = self.file_ids.len();
        let id = *self
            .file_ids
            .entry(path.to_owned())
            .or_insert_with(|| FileId(u32::try_from(n).expect("fewer than 4 billion files")));
        let cached = self.cache.get(path);
        if let Some(c) = cached.filter(|_| self.clean.contains(path)) {
            return Ok((id, c.clone()));
        }
        let text = match read(self.source, path) {
            Ok(t) => t,
            Err(e) => {
                self.cache.remove(path);
                self.clean.remove(path);
                return Err(e);
            }
        };
        let parsed = match cached {
            Some(c) if *c.text == *text => c.clone(),
            Some(c) => Arc::new(c.changed(id, path, text)),
            None => Arc::new(FileParse::new(id, path, text)),
        };
        self.cache.insert(path.to_owned(), parsed.clone());
        self.clean.insert(path.to_owned());
        Ok((id, parsed))
    }

    fn glob(&mut self, pattern: &str) -> Result<Vec<String>, SourceError> {
        if let Some(m) = self.globs.get(pattern) {
            return Ok(m.clone());
        }
        let m = self.source.glob(pattern)?;
        self.globs.insert(pattern.to_owned(), m.clone());
        Ok(m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Mem(std::collections::HashMap<String, String>);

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
            Mem(std::collections::HashMap::from([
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
        let before = db.cache.get("/l/main.bean").map(Arc::as_ptr);
        db.set_file("/l/j.bean", J.replace('2', "3"));
        db.load(Stage::Parse);
        assert_eq!(db.cache.get("/l/main.bean").map(Arc::as_ptr), before);
    }
}
