//! The Db's incremental loads equal a fresh load after every edit of random edit sequences on generated ledgers:
//! the gate for every shortcut the Db takes.

use std::collections::HashMap;
use std::sync::Mutex;

use adzuki_engine::{Db, EntryId, FileSource, Loaded, SourceError, Stage, WalkDir, load};
use proptest::prelude::*;

/// Files in memory, shared by the Db (through a reference) and the fresh load.
#[derive(Default)]
struct Mem(Mutex<HashMap<String, String>>);

impl FileSource for Mem {
    fn read(&self, p: &str) -> Result<String, SourceError> {
        self.0
            .lock()
            .unwrap()
            .get(p)
            .cloned()
            .ok_or(SourceError::NotFound)
    }
    fn glob(&self, p: &str) -> Result<Vec<String>, SourceError> {
        // `*` within one path component, as Python's glob
        let matches = |f: &str| match p.split_once('*') {
            None => f == p,
            Some((pre, post)) => {
                f.len() >= pre.len() + post.len()
                    && f.starts_with(pre)
                    && f.ends_with(post)
                    && !f[pre.len()..f.len() - post.len()].contains('/')
            }
        };
        let mut v: Vec<String> = self
            .0
            .lock()
            .unwrap()
            .keys()
            .filter(|f| matches(f))
            .cloned()
            .collect();
        v.sort();
        Ok(v)
    }
    fn exists(&self, p: &str) -> bool {
        self.0.lock().unwrap().contains_key(p)
    }
    fn walk(&self, _: &str) -> Result<Vec<WalkDir>, SourceError> {
        Ok(Vec::new())
    }
}

/// The main file, two included by name, and two a wildcard include may read (`x/*.bean`).
const FILES: [&str; 5] = [
    "/l/main.bean",
    "/l/a.bean",
    "/l/b.bean",
    "/l/x/1.bean",
    "/l/x/2.bean",
];
const ACCOUNTS: [&str; 6] = [
    "Assets:Cash",
    "Assets:Bank",
    "Assets:Stock",
    "Expenses:Food",
    "Income:Pay",
    "Equity:Open",
];

/// One standalone entry (a block of lines, no blank line inside).
fn entry() -> impl Strategy<Value = String> {
    let date = (1u8..=12, 1u8..=28).prop_map(|(m, d)| format!("2024-{m:02}-{d:02}"));
    let acct = prop::sample::select(ACCOUNTS.to_vec());
    let amount = (1u32..500, prop::bool::ANY)
        .prop_map(|(n, neg)| format!("{}{}.{:02}", if neg { "-" } else { "" }, n / 10, n % 100));
    prop_oneof![
        4 => (date.clone(), acct.clone(), acct.clone(), amount.clone(), prop::bool::ANY)
            .prop_map(|(d, a, b, n, blank)| if blank {
                format!("{d} * \"t\"\n  {a} {n} CNY\n  {b}")
            } else {
                format!("{d} * \"t\" #x\n  {a} {n} CNY\n  {b} {}", n.strip_prefix('-').map_or_else(|| format!("-{n}"), str::to_owned))
            }),
        2 => (date.clone(), 1u32..20, 50u32..150, prop::bool::ANY).prop_map(|(d, q, c, sell)| if sell {
            format!("{d} * \"sell\"\n  Assets:Stock -{q} STK {{}}\n  Assets:Cash {} CNY\n  Income:Pay", q * c)
        } else {
            format!("{d} * \"buy\"\n  Assets:Stock {q} STK {{{c} CNY}}\n  Assets:Cash")
        }),
        1 => (date.clone(), acct.clone(), amount.clone()).prop_map(|(d, a, n)| format!("{d} balance {a} {n} CNY")),
        1 => (date.clone(), acct.clone()).prop_map(|(d, a)| format!("{d} pad {a} Equity:Open")),
        1 => (date.clone(), acct.clone()).prop_map(|(d, a)| format!("{d} note {a} \"n\"")),
        1 => (date.clone(), prop::sample::select(vec!["STRICT", "FIFO", "LIFO", "HIFO"])).prop_map(|(d, m)| format!("{d} open Assets:Stock STK \"{m}\"")),
        1 => (date, acct).prop_map(|(d, a)| format!("{d} open {a}")),
        1 => Just("pushtag #p".to_owned()),
        1 => Just("poptag #p".to_owned()),
        1 => Just("2024-01-01 commodity CNY".to_owned()),
    ]
}

#[derive(Clone, Debug)]
enum Edit {
    Insert(usize, prop::sample::Index, String),
    Delete(usize, prop::sample::Index),
    Replace(usize, prop::sample::Index, String),
    /// Bytes replaced anywhere in a file's entries: inside an entry, across two, a stray quote.
    Bytes(usize, prop::sample::Index, usize, &'static str),
    /// Several ranges replaced in one `Db::apply`.
    Apply(usize, Vec<(prop::sample::Index, usize, &'static str)>),
    /// A file changed behind the Db's back, then `refresh`, `refresh_all`, or (an editor saving its buffer)
    /// `set_file` with the text written.
    OnDisk(usize, prop::sample::Index, String, u8),
    Header(Header),
    /// Intents that name an entry of the last load.
    ChangeEntry(prop::sample::Index, String),
    DeleteEntry(prop::sample::Index),
    MoveEntry(prop::sample::Index, usize),
}

/// The options, plugin and includes at the top of the main file: lines no entry edit or intent reaches.
#[derive(Clone, Debug, Default)]
struct Header {
    plugin: bool,
    booking: Option<&'static str>,
    tolerance: bool,
    second_currency: bool,
    without_b: bool,
    wildcard: bool,
}

impl Header {
    fn render(&self) -> String {
        let mut h = String::from("option \"operating_currency\" \"CNY\"\n");
        if self.second_currency {
            h.push_str("option \"operating_currency\" \"USD\"\n");
        }
        if let Some(b) = self.booking {
            h.push_str(&format!("option \"booking_method\" \"{b}\"\n"));
        }
        if self.tolerance {
            h.push_str("option \"inferred_tolerance_default\" \"CNY:0.1\"\n");
        }
        if self.plugin {
            h.push_str("plugin \"beancount.plugins.check_commodity\"\n");
        }
        h.push_str("include \"a.bean\"\n");
        if !self.without_b {
            h.push_str("include \"b.bean\"\n");
        }
        if self.wildcard {
            h.push_str("include \"x/*.bean\"\n");
        }
        h
    }
}

/// The accounts every generated entry uses, opened at the start of the main file's entries.
const OPENS: &str = "2024-01-01 open Assets:Cash\n2024-01-01 open Assets:Bank\n2024-01-01 open Assets:Stock\n2024-01-01 open Expenses:Food\n2024-01-01 open Income:Pay\n2024-01-01 open Equity:Open\n";

fn header() -> impl Strategy<Value = Header> {
    (
        any::<bool>(),
        prop::option::of(prop::sample::select(vec!["STRICT", "FIFO", "LIFO"])),
        any::<bool>(),
        any::<bool>(),
        prop::bool::weighted(0.2),
        any::<bool>(),
    )
        .prop_map(
            |(plugin, booking, tolerance, second_currency, without_b, wildcard)| Header {
                plugin,
                booking,
                tolerance,
                second_currency,
                without_b,
                wildcard,
            },
        )
}

fn bytes() -> impl Strategy<Value = &'static str> {
    prop::sample::select(vec![
        "",
        "\n",
        "\n\n",
        "  ",
        "\"",
        "1",
        "-",
        " CNY",
        "  Assets:Cash 1 CNY\n",
        "    kk: 1\n",
        "2024-03-03 * \"z\"\n",
        "#x",
    ])
}

fn file() -> impl Strategy<Value = usize> {
    0..FILES.len()
}

fn edit() -> impl Strategy<Value = Edit> {
    let at = any::<prop::sample::Index>;
    prop_oneof![
        4 => (file(), at(), entry()).prop_map(|(f, i, e)| Edit::Insert(f, i, e)),
        2 => (file(), at()).prop_map(|(f, i)| Edit::Delete(f, i)),
        2 => (file(), at(), entry()).prop_map(|(f, i, e)| Edit::Replace(f, i, e)),
        3 => (file(), at(), 0usize..12, bytes()).prop_map(|(f, i, n, b)| Edit::Bytes(f, i, n, b)),
        2 => (file(), prop::collection::vec((at(), 0usize..8, bytes()), 1..4)).prop_map(|(f, v)| Edit::Apply(f, v)),
        2 => (file(), at(), entry(), 0u8..3).prop_map(|(f, i, e, then)| Edit::OnDisk(f, i, e, then)),
        1 => header().prop_map(Edit::Header),
        2 => (at(), entry()).prop_map(|(i, e)| Edit::ChangeEntry(i, e)),
        1 => at().prop_map(Edit::DeleteEntry),
        2 => (at(), file()).prop_map(|(i, f)| Edit::MoveEntry(i, f)),
    ]
}

/// `e` with a comment that no other entry has: a text diff then finds which of two alike entries changed.
fn unique(e: &str, k: &mut usize) -> String {
    *k += 1;
    match e.split_once('\n') {
        Some((head, rest)) => format!("{head} ; u{k}\n{rest}"),
        None => format!("{e} ; u{k}"),
    }
}

fn blocks(text: &str) -> Vec<String> {
    text.split("\n\n")
        .filter(|b| !b.trim().is_empty())
        .map(|b| b.trim_matches('\n').to_owned())
        .collect()
}

fn join(blocks: &[String]) -> String {
    blocks
        .iter()
        .map(|b| format!("{b}\n"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn same(db: &mut Db<&Mem>, mem: &Mem, stage: Stage) -> Result<Loaded, TestCaseError> {
    let l = db.load(stage);
    let (a, b) = (&l.ledger, load(FILES[0], mem, stage));
    // the Db keeps one file id per path for its life, a fresh load numbers files as it reads them: name them by path
    let named = |p: &adzuki_engine::Parsed, text: String| {
        p.files.iter().fold(text, |t, f| {
            t.replace(&format!("FileId({})", f.id.0), &format!("File({})", f.path))
        })
    };
    prop_assert_eq!(format!("{:?}", a.errors), format!("{:?}", b.errors));
    prop_assert_eq!(a.directives.len(), b.directives.len());
    for (x, y) in a.directives.iter().zip(&b.directives) {
        prop_assert_eq!(named(a, format!("{x:?}")), named(&b, format!("{y:?}")));
    }
    prop_assert_eq!(format!("{:?}", a.options), format!("{:?}", b.options));
    prop_assert_eq!(a.files.len(), b.files.len());
    for (x, y) in a.files.iter().zip(&b.files) {
        prop_assert_eq!(&x.path, &y.path);
        prop_assert_eq!(&*x.text, &*y.text);
        let kinds = |t: &[adzuki_syntax::Token]| {
            t.iter()
                .map(|t| (t.kind, t.span.range()))
                .collect::<Vec<_>>()
        };
        prop_assert_eq!(kinds(&x.tokens), kinds(&y.tokens));
    }
    // an id names one entry, and the Db finds it where the load has it
    let mut seen = std::collections::HashSet::new();
    for (d, id) in a.directives.iter().zip(&l.ids) {
        let Some(id) = id else { continue };
        prop_assert!(seen.insert(*id), "{id:?} names two entries");
        let path = &a.files.iter().find(|f| f.id == d.span.file).unwrap().path;
        prop_assert_eq!(db.locate(*id), Some((path.as_str(), d.span.range())));
    }
    Ok(l)
}

/// Each id of a load, with its entry's file and span.
fn placed(l: &Loaded) -> Vec<(EntryId, String, std::ops::Range<usize>)> {
    l.ledger
        .directives
        .iter()
        .zip(&l.ids)
        .filter_map(|(d, id)| {
            Some((
                id.as_ref().copied()?,
                l.ledger
                    .files
                    .iter()
                    .find(|f| f.id == d.span.file)?
                    .path
                    .clone(),
                d.span.range(),
            ))
        })
        .collect()
}

fn stage() -> impl Strategy<Value = Stage> {
    prop_oneof![1 => Just(Stage::Parse), 1 => Just(Stage::Book), 3 => Just(Stage::Full)]
}

/// The common prefix and suffix of two texts, in bytes.
fn unchanged(a: &str, b: &str) -> (usize, usize) {
    let p = a.bytes().zip(b.bytes()).take_while(|(x, y)| x == y).count();
    let room = a.len().min(b.len()) - p;
    let q = a
        .bytes()
        .rev()
        .zip(b.bytes().rev())
        .take(room)
        .take_while(|(x, y)| x == y)
        .count();
    (p, q)
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, ..ProptestConfig::default() })]
    #[test]
    fn incremental_loads_equal_fresh_loads(
        bodies in prop::collection::vec(prop::collection::vec(entry(), 0..20), FILES.len() - 1),
        edits in prop::collection::vec((edit(), prop::option::weighted(0.8, stage())), 1..25),
        every in 1usize..6,
        present in prop::collection::vec(any::<bool>(), 2),
    ) {
        let mem = Mem::default();
        let mut head = Header::default();
        // the main file is its header and then entries; the others only entries
        let mut k = 0;
        let bodies: Vec<Vec<String>> = bodies.iter().map(|b| b.iter().map(|e| unique(e, &mut k)).collect()).collect();
        let mut texts: Vec<String> = std::iter::once(format!("{}\n{OPENS}", head.render())).chain(bodies.iter().map(|b| join(b))).collect();
        // the files under x/ may not exist yet: one made later is new to a wildcard include
        let mut exists: Vec<bool> = [true, true, true].into_iter().chain(present).collect();
        for ((path, t), _) in FILES.iter().zip(&texts).zip(&exists).filter(|(_, e)| **e) {
            mem.0.lock().unwrap().insert((*path).to_owned(), t.clone());
        }
        let mut db = Db::new(FILES[0], &mem).with_checkpoint_every(every);
        let last = same(&mut db, &mem, Stage::Full)?;
        // where each id should be at the next load, carried through edits made without a load between them
        let mut expect: Vec<(EntryId, String, std::ops::Range<usize>)> = placed(&last);
        // the ids intents named since the last load, and where each should be (none once deleted)
        let mut named: HashMap<EntryId, Option<(String, std::ops::Range<usize>)>> = HashMap::new();
        for (e, stage) in edits {
            let e = match e {
                Edit::Insert(f, i, s) => Edit::Insert(f, i, unique(&s, &mut k)),
                Edit::Replace(f, i, s) => Edit::Replace(f, i, unique(&s, &mut k)),
                Edit::OnDisk(f, i, s, then) => Edit::OnDisk(f, i, unique(&s, &mut k), then),
                Edit::ChangeEntry(i, s) => Edit::ChangeEntry(i, unique(&s, &mut k)),
                e => e,
            };
            let before = texts.clone();
            // for edits by range, the bytes they span (a text diff may place a change elsewhere)
            let mut spanned: Option<(usize, usize, usize)> = None;
            // the id an intent names: any the Db can find now, loaded or named by an intent since
            let pool: Vec<EntryId> = expect.iter().map(|e| e.0).chain(named.iter().filter(|(_, at)| at.is_some()).map(|(id, _)| *id)).filter(|id| db.locate(*id).is_some()).collect();
            let pick = |i: &prop::sample::Index| (!pool.is_empty()).then(|| pool[i.index(pool.len())]);
            // the id an intent named, and whether it should still name an entry: yes, no (deleted), or not after
            // the next load (changed into a line that is no entry)
            let mut intent: Option<(EntryId, Option<bool>)> = None;
            // a file's entries, after the main file's header
            let split = |f: usize, t: &str, head: &Header| -> (String, String) {
                if f != 0 {
                    return (String::new(), t.to_owned());
                }
                let rest = t.strip_prefix(head.render().as_str()).expect("the header stays at the top of the main file");
                let body = rest.trim_start_matches('\n');
                (t[..t.len() - body.len()].to_owned(), body.to_owned())
            };
            match e {
                Edit::Insert(f, i, s) => {
                    let (h, body) = split(f, &texts[f], &head);
                    let mut bs = blocks(&body);
                    bs.insert(i.index(bs.len() + 1), s);
                    texts[f] = format!("{h}{}", join(&bs));
                    db.set_file(FILES[f], texts[f].clone());
                    exists[f] = true;
                }
                Edit::Replace(f, i, s) => {
                    let (h, body) = split(f, &texts[f], &head);
                    let mut bs = blocks(&body);
                    if !bs.is_empty() {
                        let k = i.index(bs.len());
                        bs[k] = s;
                        texts[f] = format!("{h}{}", join(&bs));
                        db.set_file(FILES[f], texts[f].clone());
                        exists[f] = true;
                    }
                }
                Edit::Delete(f, i) => {
                    let (h, body) = split(f, &texts[f], &head);
                    let mut bs = blocks(&body);
                    if !bs.is_empty() { bs.remove(i.index(bs.len())); }
                    texts[f] = format!("{h}{}", join(&bs));
                    db.set_file(FILES[f], texts[f].clone());
                    exists[f] = true;
                }
                Edit::Bytes(f, ..) | Edit::Apply(f, _) if !exists[f] => {}
                Edit::Bytes(f, i, n, put) => {
                    let (h, body) = split(f, &texts[f], &head);
                    let at = i.index(body.len() + 1);
                    let end = (at + n).min(body.len());
                    let (a, b) = (h.len() + at, h.len() + end);
                    db.apply(FILES[f], &[(a..b, put.to_owned())]);
                    spanned = Some((f, a, b));
                    texts[f].replace_range(a..b, put);
                }
                Edit::Apply(f, parts) => {
                    let h = split(f, &texts[f], &head).0.len();
                    let len = texts[f].len();
                    let mut ranges: Vec<(std::ops::Range<usize>, String)> = Vec::new();
                    for (i, n, put) in parts {
                        let a = h + i.index(len - h + 1);
                        let r = a..(a + n).min(len);
                        if ranges.iter().all(|(q, _)| r.end < q.start || r.start > q.end) {
                            ranges.push((r, put.to_owned()));
                        }
                    }
                    db.apply(FILES[f], &ranges);
                    let changed: Vec<_> = ranges.iter().filter(|(r, t)| texts[f][r.clone()] != *t).collect();
                    if let (Some(a), Some(b)) = (changed.iter().map(|r| r.0.start).min(), changed.iter().map(|r| r.0.end).max()) {
                        spanned = Some((f, a, b));
                    }
                    ranges.sort_by_key(|r| std::cmp::Reverse(r.0.start));
                    for (r, t) in ranges { texts[f].replace_range(r, &t); }
                }
                Edit::OnDisk(f, i, s, then) => {
                    let (h, body) = split(f, &texts[f], &head);
                    let mut bs = blocks(&body);
                    bs.insert(i.index(bs.len() + 1), s);
                    texts[f] = format!("{h}{}", join(&bs));
                    mem.0.lock().unwrap().insert(FILES[f].to_owned(), texts[f].clone());
                    exists[f] = true;
                    match then {
                        0 => db.refresh(FILES[f]),
                        1 => db.refresh_all(),
                        _ => db.set_file(FILES[f], texts[f].clone()),
                    }
                }
                Edit::Header(h) => {
                    let (_, body) = split(0, &texts[0], &head);
                    head = h;
                    texts[0] = format!("{}\n{body}", head.render());
                    db.set_file(FILES[0], texts[0].clone());
                }
                Edit::ChangeEntry(i, s) => if let Some(id) = pick(&i) {
                    let text = format!("{s}\n");
                    prop_assert!(db.change_entry(id, &text));
                    // a pushtag line is no entry, so the id names nothing afterwards
                    intent = Some((id, (!s.starts_with("p")).then_some(true)));
                }
                Edit::DeleteEntry(i) => if let Some(id) = pick(&i) {
                    prop_assert!(db.delete_entry(id));
                    intent = Some((id, Some(false)));
                }
                Edit::MoveEntry(i, to) => if let Some(id) = pick(&i) {
                    prop_assert!(db.move_entry(id, FILES[to]));
                    intent = Some((id, Some(true)));
                    exists[to] = true;
                }
            }
            // intents change files through the Db: the files read as the Db now has them
            for (f, path) in FILES.iter().enumerate() {
                if let Some(t) = db.text(path) {
                    texts[f] = t;
                }
                if exists[f] {
                    mem.0.lock().unwrap().insert((*path).to_owned(), texts[f].clone());
                }
            }
            // carry the expected ids through the edit: kept before the part that changed, moved after it, gone in it
            // where it went the Db says; whether it is an entry there the next load checks
            let place = |id: EntryId| db.locate(id).map(|(p, r)| (p.to_owned(), r));
            if let Some((id, kept)) = intent {
                if let Some(kept) = kept {
                    prop_assert_eq!(place(id).is_some(), kept, "{:?} after the intent", id);
                }
                expect.retain(|e| e.0 != id);
                named.insert(id, if kept == Some(true) { place(id) } else { None });
            }
            let through = |path: &str, r: &mut std::ops::Range<usize>| -> bool {
                let f = FILES.iter().position(|p| *p == path).unwrap();
                let (p, q) = match spanned {
                    Some((g, a, b)) if g == f => (a, before[f].len() - b),
                    _ if before[f] == texts[f] => return true,
                    _ => unchanged(&before[f], &texts[f]),
                };
                let moved = texts[f].len() as isize - before[f].len() as isize;
                if r.end < p {
                    true
                } else if r.start > before[f].len() - q {
                    *r = (r.start as isize + moved) as usize..(r.end as isize + moved) as usize;
                    true
                } else {
                    false
                }
            };
            expect.retain_mut(|(_, path, r)| through(path, r));
            // an entry an intent named and a later edit changed is no longer what the intent made
            named.retain(|id, at| intent.is_some_and(|i| i.0 == *id) || at.as_mut().is_none_or(|(p, r)| through(p, r)));
            let Some(stage) = stage else { continue };
            let l = same(&mut db, &mem, stage)?;
            let now: HashMap<EntryId, (String, std::ops::Range<usize>)> = placed(&l).into_iter().map(|(id, p, r)| (id, (p, r))).collect();
            // an entry the edits left alone, still an entry at its shifted span, keeps its id
            let at: HashMap<(String, std::ops::Range<usize>), EntryId> = now.iter().map(|(id, (p, r))| ((p.clone(), r.clone()), *id)).collect();
            for (id, path, r) in &expect {
                if let Some(other) = at.get(&(path.clone(), r.clone())) {
                    prop_assert_eq!(other, id, "{}:{:?} changed its id", path, r);
                }
            }
            // the entry an intent named is kept where it went, when the ledger reads that file and it parses (a
            // string left open before it swallows the entry) and booking keeps it (a booking error on its own lines,
            // such as a posting it cannot categorize, drops it, as Beancount does)
            for (id, at) in named.drain() {
                use adzuki_core::data::ErrorKind::*;
                let read = at.filter(|(f, _)| l.ledger.files.iter().any(|g| g.path == *f));
                let lines = |f: &str, r: &std::ops::Range<usize>| {
                    let t = &texts[FILES.iter().position(|p| *p == f).unwrap()];
                    let line = |at: usize| t[..at.min(t.len())].matches('\n').count() as u32 + 1;
                    line(r.start)..=line(r.end.saturating_sub(1))
                };
                let broken = read.as_ref().is_some_and(|(f, r)| {
                    l.ledger.errors.iter().any(|e| {
                        e.file == *f
                            && (matches!(e.kind, LexerError | ParserError | ParserSyntaxError)
                                || matches!(e.kind, CategorizationError | InterpolationError | ReductionError | AmbiguousMatchError | BookingError)
                                    && lines(f, r).contains(&e.line))
                    })
                });
                let found = now.get(&id).cloned();
                if broken {
                    prop_assert!(found.is_none() || found == read, "{:?} in {:?}", id, found);
                } else {
                    prop_assert_eq!(found, read, "{:?}", id);
                }
            }
            expect = placed(&l);
        }
    }
}
