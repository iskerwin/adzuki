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
    /// The sorted entries.
    order: Vec<Arc<Directive>>,
    options: Option<Options>,
    methods: HashMap<String, Booking>,
    entries: Vec<Arc<Directive>>,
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
    /// Per file: ids an intent kept for the text it put in place, given at the next load to the entry starting there.
    pinned: HashMap<String, Vec<(Range<usize>, EntryId)>>,
    /// The text a refresh found, for files not read again since: what their ids are relative to until the next load.
    refreshed: HashMap<String, String>,
    /// The last load's transaction checks, for the ones still the same entry.
    balanced: std::cell::RefCell<crate::ops::Balanced>,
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
            pinned: HashMap::default(),
            refreshed: HashMap::default(),
            balanced: Default::default(),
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
        if let Some(old) = self.seen(path) {
            self.changed(path, &old, &text);
        }
        self.source.set(path, text);
        self.touched(path);
    }

    /// `path` reads from its source again, as it was before `set_file` (an editor closing a buffer without saving
    /// it). Entries outside the part that changed keep their ids.
    pub fn unset_file(&mut self, path: &str) {
        let old = self.seen(path);
        self.source.unset(path);
        if let (Some(old), Ok(new)) = (old, self.source.read(path)) {
            self.changed(path, &old, &new);
        }
        self.touched(path);
    }

    /// `path` may read differently from its source now (the file changed on disk): it is read again at the next
    /// load, include patterns are matched again, and entries outside the part that changed keep their ids. A file
    /// set in the Db reads as set, whatever the disk holds.
    pub fn refresh(&mut self, path: &str) {
        if let (Some(old), Ok(new)) = (self.seen(path), self.source.read(path)) {
            self.changed(path, &old, &new);
            self.refreshed.insert(path.to_owned(), new);
        }
        self.clean.remove(path);
        self.globs.clear();
    }

    /// Every file is read again at the next load, and include patterns are matched again.
    pub fn refresh_all(&mut self) {
        let paths: Vec<String> = self.cache.keys().cloned().collect();
        for p in paths {
            self.refresh(&p);
        }
    }

    /// The text the ids of `path` are relative to: as set, as a refresh found it, or as last read.
    fn seen(&self, path: &str) -> Option<String> {
        if self.source.holds(path) {
            return self.text(path);
        }
        self.refreshed
            .get(path)
            .cloned()
            .or_else(|| self.cache.get(path).map(|f| f.text.to_string()))
    }

    /// Shifts the ids of `path` from `old` to `new` through the one range they differ in.
    fn changed(&mut self, path: &str, old: &str, new: &str) {
        if old != new {
            let pre = common_prefix(old, new);
            let suf = common_suffix(&old[pre..], &new[pre..]);
            self.shift(path, pre..old.len() - suf, new.len() - suf - pre);
        }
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
        let mut text = old.clone();
        // an edit that leaves the bytes as they were touches nothing
        for (r, t) in sorted.into_iter().filter(|(r, t)| old[r.clone()] != **t) {
            text.replace_range(r.clone(), t);
            self.shift(path, r.clone(), t.len());
        }
        self.source.set(path, text);
        self.touched(path);
    }

    /// Moves the spans of `path` through replacing `r` with `len` bytes: those after it move, those it touches lose
    /// their id.
    fn shift(&mut self, path: &str, r: Range<usize>, len: usize) {
        let grow = len as isize - r.len() as isize;
        let moved = |s: &mut Range<usize>| {
            let touches = if r.is_empty() {
                r.start > s.start && r.start < s.end
            } else {
                r.start < s.end && r.end > s.start
            };
            if !touches && r.end <= s.start {
                *s = (s.start as isize + grow) as usize..(s.end as isize + grow) as usize;
            }
            !touches
        };
        if let Some(pins) = self.pinned.get_mut(path) {
            pins.retain_mut(|(s, _)| moved(s));
        }
        let Some(spans) = self.spans.get_mut(path) else {
            return;
        };
        spans.retain_mut(|(s, _)| moved(s));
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
        // every file read from here on is as its source has it
        self.refreshed.clear();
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
        let order: Vec<Arc<Directive>> = keyed
            .into_iter()
            .map(|(_, f, i)| found.parses[f].directives[i].clone())
            .collect();
        self.assign_ids(&order, &paths);

        let display = found.display();
        let mut ledger = Parsed {
            display,
            files: found.files,
            directives: Vec::new(),
            errors: found.errors,
            unread: found.unread,
            options: found.options,
            plugins: Vec::new(),
        };
        if stage == Stage::Parse {
            ledger.directives = order;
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
                    balanced: Some(&self.balanced),
                };
                let (entries, errors, plugins) = crate::ops::finish(
                    std::mem::take(&mut ledger.directives),
                    std::mem::take(&mut ledger.errors),
                    &ctx,
                );
                ledger.directives = entries;
                ledger.errors = errors;
                ledger.plugins = plugins;
            }
        }
        // An id names one entry: the first with the span. A plugin's entry that copies a span (a pad's padding
        // transaction) comes after the entry it was made from, and gets none.
        let mut given = HashSet::default();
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
                    .filter(|id| given.insert(*id))
            })
            .collect();
        Loaded { ledger, ids }
    }

    /// Books `order`, resuming from the last load where it can.
    fn book(&mut self, order: Vec<Arc<Directive>>, options: &Options) {
        let entries = &order;
        let mut opens = HashMap::default();
        for e in entries {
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
                .position(|(a, b)| !Arc::ptr_eq(a, b) && a != b)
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
            if let Some(e) = booker.book_entry((*entries[i]).clone()) {
                b.entries.push(Arc::new(e));
            }
        }
        b.errors = std::mem::take(&mut booker.errors);
        drop(booker);
        b.order = order;
        b.options = Some(options.clone());
        b.methods = opens;
    }

    /// Gives every parsed entry an id: the one its span had, or a new one.
    fn assign_ids(&mut self, order: &[Arc<Directive>], paths: &HashMap<FileId, String>) {
        let mut by_file: HashMap<&str, Vec<Range<usize>>> = HashMap::default();
        for d in order {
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
            let pins = self.pinned.remove(path).unwrap_or_default();
            let v: Vec<_> = ranges
                .into_iter()
                .map(|r| {
                    let pinned = || pins.iter().find(|p| p.0.start == r.start).map(|p| p.1);
                    let id = old
                        .get(&(r.start, r.end))
                        .copied()
                        .or_else(pinned)
                        .unwrap_or_else(|| {
                            self.next += 1;
                            EntryId(self.next)
                        });
                    (r, id)
                })
                .collect();
            spans.insert(path.to_owned(), v);
        }
        self.spans = spans;
        // a pin no entry starts at (the edit made none there) is dropped
        self.pinned.clear();
    }

    /// The entry `id` replaced by `text` (the whole entry, ending with a newline); it keeps its id. False when
    /// `id` names no entry.
    pub fn change_entry(&mut self, id: EntryId, text: &str) -> bool {
        let Some((path, span, src)) = self.entry(id) else {
            return false;
        };
        let e = adzuki_edit::intent::change(&src, span, text);
        let at = e.range.start;
        let len = e.text.len();
        self.apply(&path, &[(e.range, e.text)]);
        self.pin(&path, at..at + len, id);
        true
    }

    /// The entry `id` removed, with one blank line around it. False when `id` names no entry.
    pub fn delete_entry(&mut self, id: EntryId) -> bool {
        let Some((path, span, src)) = self.entry(id) else {
            return false;
        };
        let e = adzuki_edit::intent::delete(&src, span);
        self.apply(&path, &[(e.range, e.text)]);
        true
    }

    /// The entry `id` moved to its place by date in the file `to` (its own or another, which need not exist yet;
    /// an `include` for a new file is the caller's); it keeps its id. False when `id` names no entry or its text
    /// doesn't start with a date.
    pub fn move_entry(&mut self, id: EntryId, to: &str) -> bool {
        let Some((path, span, src)) = self.entry(id) else {
            return false;
        };
        let Some(date) = src.get(span.start..).and_then(adzuki_syntax::leading_date) else {
            return false;
        };
        let date = adzuki_core::Date {
            year: date.0 as u16,
            month: date.1 as u8,
            day: date.2 as u8,
        };
        let to = path::normalize(to);
        let edits = |es: Vec<adzuki_edit::TextEdit>| {
            es.into_iter()
                .map(|e| (e.range, e.text))
                .collect::<Vec<_>>()
        };
        if to == path {
            let len = adzuki_edit::intent::entry_text(&src, span.clone()).len();
            let placed = adzuki_edit::intent::move_to_date(&src, span, date);
            self.apply(&path, &edits(placed.edits));
            self.pin(&path, placed.start..placed.start + len, id);
        } else {
            let text = adzuki_edit::intent::entry_text(&src, span.clone());
            let del = adzuki_edit::intent::delete(&src, span);
            self.apply(&path, &[(del.range, del.text)]);
            let dest = self.text(&to).unwrap_or_default();
            let placed = adzuki_edit::intent::place_dated(&dest, date, &text);
            let new = adzuki_edit::apply(&dest, &placed.edits);
            self.set_file(&to, new);
            self.pin(&to, placed.start..placed.start + text.len(), id);
        }
        true
    }

    /// The file, span and file text of the entry `id`.
    fn entry(&self, id: EntryId) -> Option<(String, Range<usize>, String)> {
        let (path, span) = self.locate(id)?;
        let path = path.to_owned();
        let src = self.text(&path)?;
        Some((path, span, src))
    }

    /// `id` goes to the entry that starts where `span` does in `path` after the next load.
    fn pin(&mut self, path: &str, span: Range<usize>, id: EntryId) {
        for spans in self.spans.values_mut() {
            spans.retain(|s| s.1 != id);
        }
        for pins in self.pinned.values_mut() {
            pins.retain(|p| p.1 != id);
        }
        self.pinned
            .entry(path.to_owned())
            .or_default()
            .push((span, id));
    }

    /// The file and span of the entry `id`.
    pub fn locate(&self, id: EntryId) -> Option<(&str, Range<usize>)> {
        self.spans.iter().chain(&self.pinned).find_map(|(p, v)| {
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
    use adzuki_core::data::Kind;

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

    /// Each currency's precision stays what a fresh load counts as edits add and take away amounts.
    #[test]
    fn display_precision_follows_edits() {
        let mut db = db();
        assert_eq!(
            db.load(Stage::Full).ledger.display.most_common("CNY"),
            Some(0)
        );
        let entry = "2024-01-04 * \"c\"\n  Expenses:Food 3.25 CNY\n  Assets:Cash -3.25 CNY\n\n";
        db.apply("/l/j.bean", &[(0..0, entry.into())]);
        let fresh = |db: &Db<Mem>| crate::load("/l/main.bean", &db.source, Stage::Full).display;
        let edited = db.load(Stage::Full).ledger.display;
        assert_eq!(edited.most_common("CNY"), Some(2));
        assert_eq!(edited, fresh(&db));
        db.apply("/l/j.bean", &[(0..entry.len(), String::new())]);
        let edited = db.load(Stage::Full).ledger.display;
        assert_eq!(edited.most_common("CNY"), Some(0));
        assert_eq!(edited, fresh(&db));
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

    /// A buffer closed without saving: the file reads from its source again, and ids outside the change survive.
    #[test]
    fn unset_file_goes_back_to_the_source() {
        let mut db = db();
        let l = db.load(Stage::Full);
        let b = id_of(&l, "b");
        db.set_file("/l/j.bean", J.replace("\"a\"", "\"A\""));
        assert_eq!(
            db.load(Stage::Full).ledger.directives.len(),
            l.ledger.directives.len()
        );
        db.unset_file("/l/j.bean");
        assert_eq!(db.text("/l/j.bean").as_deref(), Some(J));
        let l = db.load(Stage::Full);
        id_of(&l, "a");
        assert_eq!(id_of(&l, "b"), b);
        let fresh = crate::load("/l/main.bean", &db.source, Stage::Full);
        assert_eq!(
            format!("{:?}", l.ledger.directives),
            format!("{:?}", fresh.directives)
        );
    }

    #[test]
    fn a_padding_entry_gets_no_id() {
        let mut db = db();
        db.load(Stage::Full);
        db.set_file(
            "/l/j.bean",
            "2024-01-02 pad Assets:Cash Expenses:Food\n\n2024-01-04 balance Assets:Cash 5 CNY\n",
        );
        let l = db.load(Stage::Full);
        let pad = l
            .ledger
            .directives
            .iter()
            .position(|d| matches!(d.kind, Kind::Pad { .. }))
            .unwrap();
        let padding = l
            .ledger
            .directives
            .iter()
            .position(|d| matches!(&d.kind, Kind::Transaction { flag, .. } if *flag == 'P'))
            .expect("a padding entry");
        assert_eq!(
            l.ledger.directives[pad].span,
            l.ledger.directives[padding].span
        );
        assert!(l.ids[pad].is_some());
        assert_eq!(l.ids[padding], None);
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

    #[test]
    fn intents_keep_the_id_of_the_entry_they_name() {
        let mut db = db();
        let l = db.load(Stage::Full);
        let (a, b) = (id_of(&l, "a"), id_of(&l, "b"));
        // a changed entry keeps its id
        assert!(db.change_entry(
            a,
            "2024-01-02 * \"A\"\n  Expenses:Food 1 CNY\n  Assets:Cash\n"
        ));
        let l = db.load(Stage::Full);
        assert_eq!((id_of(&l, "A"), id_of(&l, "b")), (a, b));
        // re-dated after "b", then moved to its place: still the same entry, and "b" keeps its id
        assert!(db.change_entry(
            a,
            "2024-01-05 * \"A\"\n  Expenses:Food 1 CNY\n  Assets:Cash\n"
        ));
        assert!(db.move_entry(a, "/l/j.bean"));
        let l = db.load(Stage::Full);
        assert_eq!((id_of(&l, "A"), id_of(&l, "b")), (a, b));
        let j = db.text("/l/j.bean").unwrap();
        assert!(j.find("\"b\"").unwrap() < j.find("\"A\"").unwrap(), "{j}");
        // to another file
        assert!(db.move_entry(a, "/l/main.bean"));
        let l = db.load(Stage::Full);
        assert_eq!(id_of(&l, "A"), a);
        assert_eq!(db.locate(a).map(|(p, _)| p), Some("/l/main.bean"));
        assert!(!db.text("/l/j.bean").unwrap().contains("\"A\""));
        assert!(l.ledger.errors.is_empty(), "{:?}", l.ledger.errors);
        // a deleted entry is gone; its id names nothing
        assert!(db.delete_entry(a));
        let l = db.load(Stage::Full);
        assert_eq!(db.locate(a), None);
        assert!(!db.change_entry(a, "2024-01-01 * \"x\"\n"));
        assert_eq!(id_of(&l, "b"), b);
    }
}
