//! The ledger as the pages read it, loaded again when a file it reads changes on disk.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use adzuki_core::Date;
use adzuki_core::data::{Directive, Kind, MetaValue};
use adzuki_engine::{
    Db, EntryId, FileSource, FsSource, Loaded, Parsed, SourceError, Stage, WalkDir,
};
use adzuki_report::options::FavaOptions;
use adzuki_report::stats::{Standing, account_states};
use adzuki_syntax::options::OptValue;

use crate::icons;
use crate::links;
use crate::money::Precisions;
use crate::words::Words;

pub struct Book {
    pub ledger: Parsed,
    /// Which entry each directive is; `None` for one a plugin made.
    pub ids: Vec<Option<EntryId>>,
    pub fava: FavaOptions,
    pub precisions: Precisions,
    /// Every account opened or closed.
    pub accounts: BTreeSet<String>,
    pub closed: HashMap<String, Date>,
    /// What the accounts opened with a `name:` are called.
    named: HashMap<String, String>,
    /// Those, the ones with postings, and every account above them: the ones with a page.
    pub known: HashSet<String>,
    pub operating_currencies: Vec<String>,
    /// The accounts one level under Expenses, those with the most postings first: a category keeps its place, and so
    /// its color, whatever a page's filters.
    pub categories: Vec<String>,
    /// The same under Income.
    pub sources: Vec<String>,
    pub title: String,
    /// The documents: each one's account and its file's whole path. Only these files are served.
    pub documents: Vec<(String, String)>,
    /// The ids again, by where a directive is in memory: a filter keeps the ledger's own.
    numbers: HashMap<usize, EntryId>,
    /// The sidebar's own links.
    pub links: Vec<(String, String)>,
    /// How the accounts that ask for it stand (`fava-uptodate-indication`), and the day of each one's last entry.
    pub standing: HashMap<String, (Standing, Option<Date>)>,
}

impl Book {
    /// What an account is called where its place is plain: its `name:`, or else its last part, in Chinese when that is
    /// a common word and the page is in Chinese.
    pub fn label<'a>(&'a self, account: &'a str, w: &Words) -> &'a str {
        if let Some(name) = self.named.get(account) {
            return name;
        }
        let last = account.rsplit(':').next().unwrap_or(account);
        let chinese = icons::chinese(last).filter(|_| w.lang.starts_with("zh"));
        chinese.unwrap_or(last)
    }

    fn new(Loaded { ledger, ids }: Loaded) -> Self {
        let mut accounts = BTreeSet::new();
        let mut closed = HashMap::new();
        let mut named = HashMap::new();
        for d in &ledger.directives {
            match &d.kind {
                Kind::Open { account, .. } => {
                    accounts.insert(account.clone());
                    if let Some(MetaValue::Str(s)) = d.meta.get("name")
                        && !s.trim().is_empty()
                    {
                        named.insert(account.clone(), s.trim().to_owned());
                    }
                }
                Kind::Close { account } => {
                    accounts.insert(account.clone());
                    closed.insert(account.clone(), d.date);
                }
                _ => {}
            }
        }
        let operating_currencies = match ledger.options.get("operating_currency") {
            Some(OptValue::List(v)) => v
                .iter()
                .filter_map(|c| match c {
                    OptValue::Str(s) => Some(s.clone()),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        };
        Self {
            fava: FavaOptions::new(ledger.directives.iter().map(|d| &**d)),
            precisions: Precisions::new(&ledger),
            title: ledger
                .options
                .str("title")
                .unwrap_or("Beancount")
                .to_owned(),
            documents: ledger
                .directives
                .iter()
                .filter_map(|d| match &d.kind {
                    Kind::Document {
                        account, filename, ..
                    } => Some((account.clone(), filename.clone())),
                    _ => None,
                })
                .collect(),
            links: links::given(ledger.directives.iter().map(|d| &**d)),
            standing: account_states(&ledger, Date::today_utc())
                .into_iter()
                .filter_map(|s| Some((s.account, (s.standing?, s.last))))
                .collect(),
            known: known(&ledger, &accounts),
            accounts,
            closed,
            named,
            operating_currencies,
            categories: categories(&ledger, 4),
            sources: categories(&ledger, 3),
            numbers: numbered(&ledger, &ids),
            ids,
            ledger,
        }
    }

    /// Which entry a directive of a filtered ledger is, if it is one of the files' own.
    pub fn id(&self, d: &Directive) -> Option<EntryId> {
        self.numbers.get(&std::ptr::from_ref(d).addr()).copied()
    }

    /// The document an entry in `file` names in its metadata, as Fava finds it: by its path from there, or by its name
    /// alone among those of the entry's accounts.
    pub fn document(&self, named: &str, file: &str, accounts: &[&str]) -> Option<&str> {
        adzuki_papers::named(&self.documents, named, file, accounts)
    }

    /// The years with a transaction, the last first.
    pub fn years(&self) -> Vec<u16> {
        let years: BTreeSet<u16> = self
            .ledger
            .directives
            .iter()
            .filter(|d| matches!(d.kind, Kind::Transaction { .. }))
            .map(|d| d.date.year)
            .collect();
        years.into_iter().rev().collect()
    }
}

fn numbered(ledger: &Parsed, ids: &[Option<EntryId>]) -> HashMap<usize, EntryId> {
    let all = ledger.directives.iter().zip(ids);
    all.filter_map(|(d, id)| Some((Arc::as_ptr(d).addr(), (*id)?)))
        .collect()
}

fn known(ledger: &Parsed, accounts: &BTreeSet<String>) -> HashSet<String> {
    let mut known = HashSet::new();
    let mut add = |a: &str| {
        if !known.contains(a) {
            known.extend(a.match_indices(':').map(|(i, _)| a[..i].to_owned()));
            known.insert(a.to_owned());
        }
    };
    accounts.iter().for_each(|a| add(a));
    for d in &ledger.directives {
        if let Kind::Transaction { postings, .. } = &d.kind {
            postings.iter().for_each(|p| add(&p.account));
        }
    }
    known
}

fn categories(ledger: &Parsed, root: usize) -> Vec<String> {
    let root = ledger.options.root_names()[root];
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    let mut level = 1;
    let mut used: Vec<&str> = Vec::new();
    for d in &ledger.directives {
        if let Kind::Transaction { postings, .. } = &d.kind {
            let accounts = postings.iter().map(|p| &*p.account);
            used.extend(accounts.filter(|a| a.split(':').next() == Some(root)));
        }
    }
    // a level that only holds everything else (`Expenses:US`) isn't a category
    let at = |a: &str, level: usize| a.match_indices(':').nth(level).map_or(a.len(), |(i, _)| i);
    let first = used.first().map(|a| &a[..at(a, 1)]);
    if first.is_some_and(|f| {
        used.iter()
            .all(|a| &a[..at(a, 1)] == f && a.len() > f.len())
    }) {
        level = 2;
    }
    for a in used {
        if a.contains(':') {
            *counts.entry(&a[..at(a, level)]).or_default() += 1;
        }
    }
    let mut all: Vec<(&str, usize)> = counts.into_iter().collect();
    all.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    all.into_iter().map(|(a, _)| a.to_owned()).collect()
}

/// When a path last changed and its size; `None` when it isn't there, or may have changed while it was read.
type Stamp = Option<(SystemTime, u64)>;

fn stamp(p: &Path) -> Stamp {
    let m = std::fs::metadata(p).ok()?;
    Some((m.modified().ok()?, m.len()))
}

/// What each include pattern matched at the last load.
type Matches = Arc<Mutex<BTreeMap<String, Vec<String>>>>;

/// The local disk, noting the patterns the engine asks for.
struct Noted(Matches);

impl FileSource for Noted {
    fn read(&self, path: &str) -> Result<String, SourceError> {
        FsSource.read(path)
    }
    fn read_bytes(&self, path: &str) -> Result<Vec<u8>, SourceError> {
        FsSource.read_bytes(path)
    }
    fn glob(&self, pattern: &str) -> Result<Vec<String>, SourceError> {
        let found = FsSource.glob(pattern);
        let paths = found.clone().unwrap_or_default();
        lock(&self.0).insert(pattern.to_owned(), paths);
        found
    }
    fn exists(&self, path: &str) -> bool {
        FsSource.exists(path)
    }
    fn walk(&self, top: &str) -> Result<Vec<WalkDir>, SourceError> {
        FsSource.walk(top)
    }
}

pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct Shelf {
    db: Db<Noted>,
    book: Option<Arc<Book>>,
    includes: Matches,
    seen: Vec<(PathBuf, Stamp)>,
    stale: bool,
    /// How many times it was read.
    version: usize,
}

impl Shelf {
    pub fn new(root: &str) -> Self {
        let includes = Matches::default();
        Self {
            db: Db::new(root, Noted(Arc::clone(&includes))),
            book: None,
            includes,
            seen: Vec::new(),
            stale: true,
            version: 0,
        }
    }

    /// The ledger as the disk has it now: read again when a file it was read from changed, when an include would
    /// match other files, or when a documents folder changed.
    pub fn current(&mut self) -> &Arc<Book> {
        self.stale = self.stale
            || self.seen.iter().any(|(p, s)| stamp(p) != *s)
            || lock(&self.includes)
                .iter()
                .any(|(p, found)| FsSource.glob(p).unwrap_or_default() != *found);
        if self.stale {
            self.book = None;
        }
        if self.book.is_none() {
            let started = SystemTime::now();
            lock(&self.includes).clear();
            self.db.refresh_all();
            let loaded = self.db.load(Stage::Full);
            let ledger = &loaded.ledger;
            self.stale = false;
            let seen: Vec<_> = watched(ledger, self.db.root())
                .into_iter()
                .map(|p| {
                    let s = stamp(&p);
                    // written since the load began: what was read may be older
                    self.stale |= s.is_some_and(|(t, _)| t >= started);
                    (p, s)
                })
                .collect();
            // read again only because it was so new, it is still the same
            self.version += usize::from(seen != self.seen);
            self.seen = seen;
            self.book = Some(Arc::new(Book::new(loaded)));
        }
        self.book.as_ref().expect("just loaded")
    }

    /// Counts on from the versions of an earlier run, whose pages may still be open.
    pub fn after(&mut self, version: usize) {
        self.version = version;
    }

    pub fn root(&self) -> &str {
        self.db.root()
    }

    /// A number that changes when the ledger does.
    pub fn version(&mut self) -> usize {
        self.current();
        self.version
    }
}

/// The files a load read or couldn't, and the document folders.
fn watched(ledger: &Parsed, root: &str) -> BTreeSet<PathBuf> {
    let paths = (ledger.files.iter().map(|f| &f.path))
        .chain(&ledger.unread)
        .chain(ledger.plugins.iter().map(|p| &p.path));
    let mut out: BTreeSet<PathBuf> = paths.map(PathBuf::from).collect();
    let base = Path::new(root).parent().unwrap_or(Path::new("/"));
    if let Some(OptValue::List(v)) = ledger.options.get("documents") {
        for d in v {
            if let OptValue::Str(d) = d {
                let top = base.join(d);
                let below = FsSource.walk(&top.to_string_lossy()).unwrap_or_default();
                out.extend(below.into_iter().map(|w| PathBuf::from(w.root)));
                out.insert(top);
            }
        }
    }
    out
}
