//! Times what the app pays for a reload through `LedgerDb`, after changing one amount in memory (nothing is
//! written): the engine's reload, then turning it into the FFI's `Ledger`, then packing it; and `load_delta`, the
//! change from the load before, with its size.
//! `cargo run --release -p adzuki-ffi --example time_ledger_db -- LEDGER [N]`.

use std::sync::Arc;
use std::time::{Duration, Instant};

use adzuki_ffi::{DirectiveKind, FileSource, LedgerDb, SourceError, WalkDir, load, load_packed};

/// the ledger on disk, read only
struct Disk;

impl FileSource for Disk {
    fn read(&self, path: String) -> Result<String, SourceError> {
        std::fs::read_to_string(&path).map_err(|_| SourceError::NotFound)
    }
    fn glob(&self, pattern: String) -> Result<Vec<String>, SourceError> {
        use adzuki_engine::FileSource as _;
        adzuki_engine::FsSource
            .glob(&pattern)
            .map_err(|_| SourceError::NotFound)
    }
    fn exists(&self, path: String) -> bool {
        std::path::Path::new(&path).exists()
    }
    fn walk(&self, top: String) -> Result<Vec<WalkDir>, SourceError> {
        use adzuki_engine::FileSource as _;
        Ok(adzuki_engine::FsSource
            .walk(&top)
            .map_err(|_| SourceError::NotFound)?
            .into_iter()
            .map(|d| WalkDir {
                root: d.root,
                dirs: d.dirs,
                files: d.files,
            })
            .collect())
    }
}

fn median(mut t: Vec<Duration>) -> String {
    t.sort();
    format!("{:.1} ms", t[t.len() / 2].as_secs_f64() * 1000.0)
}

fn time<T>(f: impl FnOnce() -> T) -> (Duration, T) {
    let s = Instant::now();
    let v = f();
    (s.elapsed(), v)
}

fn main() {
    let mut args = std::env::args().skip(1);
    let root = std::path::absolute(args.next().expect("usage: time_ledger_db LEDGER [N]"))
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let n: u32 = args.next().map_or(20, |s| s.parse().expect("a count"));
    let source: Arc<dyn FileSource> = Arc::new(Disk);

    let (full, packed) = time(|| load_packed(root.clone(), source.clone()));
    let (full_unpacked, first) = time(|| load(root.clone(), source.clone()));
    println!(
        "{} directives, {} errors",
        first.directives.len(),
        first.errors.len()
    );
    println!(
        "full load_packed {:.1} ms ({} bytes); full load {:.1} ms",
        full.as_secs_f64() * 1e3,
        packed.len(),
        full_unpacked.as_secs_f64() * 1e3
    );

    // the first amount of the latest transaction: what a day's bookkeeping changes
    let (path, at) = first
        .directives
        .iter()
        .rev()
        .filter(|d| matches!(d.kind, DirectiveKind::Transaction { .. }))
        .find_map(|d| {
            let s = d.source.as_ref()?;
            let text = std::fs::read_to_string(&s.file).ok()?;
            let body = &text[s.start as usize..s.end as usize];
            let nl = body.find('\n')?;
            let digit = nl + body[nl..].find(|c: char| c.is_ascii_digit())?;
            Some((s.file.clone(), s.start as usize + digit))
        })
        .expect("a transaction with an amount");
    let base = std::fs::read_to_string(&path).unwrap();

    let db = LedgerDb::new(root.clone(), source.clone());
    db.load_packed();
    let edit = |i: u32| format!("{}{}{}", &base[..at], i % 9 + 1, &base[at + 1..]);
    let (mut loads, mut packs) = (vec![], vec![]);
    for i in 0..n {
        db.set_file(path.clone(), edit(i));
        let (t, l) = time(|| db.load());
        loads.push(t);
        drop(l);
        db.set_file(path.clone(), edit(i + 1));
        packs.push(time(|| db.load_packed()).0);
    }
    // a delta's own number: after the string table, the load it was taken against, then its own
    fn number(bytes: &[u8]) -> u64 {
        let u32_at = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
        let mut at = 8;
        for _ in 0..u32_at(4) {
            at += 4 + u32_at(at);
        }
        u64::from_le_bytes(bytes[at + 8..at + 16].try_into().unwrap())
    }
    let (mut deltas, mut size) = (vec![], 0);
    let mut generation = number(&db.load_delta(0));
    for i in 0..n {
        db.set_file(path.clone(), edit(i));
        let (t, bytes) = time(|| db.load_delta(generation));
        deltas.push(t);
        size = bytes.len();
        generation = number(&bytes);
    }
    // nothing changed: the engine alone, with the conversion, packed, as a delta
    let mut engine = adzuki_engine::Db::new(&root, adzuki_engine::FsSource);
    engine.load(adzuki_engine::Stage::Full);
    let idle = |f: &mut dyn FnMut()| median((0..n).map(|_| time(&mut *f).0).collect());
    let e = idle(&mut || drop(engine.load(adzuki_engine::Stage::Full)));
    let c = idle(&mut || drop(db.load()));
    let p = idle(&mut || drop(db.load_packed()));
    let d = idle(&mut || generation = number(&db.load_delta(generation)));
    println!("nothing changed: engine {e}; + convert {c}; + pack {p}; as a delta {d}");
    println!("after one amount changed, in {path}:");
    println!("  engine reload + convert: median {}", median(loads));
    println!("  engine reload + convert + pack: median {}", median(packs));
    println!("  load_delta: median {} ({size} bytes)", median(deltas));
}
