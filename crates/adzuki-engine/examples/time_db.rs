//! Times reloading through the Db after changing one file in memory (nothing is written):
//! `cargo run --release --example time_db -- LEDGER [N]`.

use std::time::Instant;

use adzuki_engine::{Db, FsSource, Overlay, Stage, load};

fn main() {
    let mut args = std::env::args().skip(1);
    let ledger = std::path::absolute(args.next().expect("usage: time_db LEDGER [N]"))
        .expect("a path")
        .to_string_lossy()
        .into_owned();
    let n: u32 = args.next().map_or(20, |s| s.parse().expect("a count"));
    let mut db = Db::new(&ledger, FsSource);
    let start = Instant::now();
    let first = db.load(Stage::Full);
    println!(
        "first load: {:.1} ms",
        start.elapsed().as_secs_f64() * 1000.0
    );
    // the file with the most entries, as the one being edited
    let paths: Vec<String> = first.ledger.files.iter().map(|f| f.path.clone()).collect();
    let busiest = paths
        .iter()
        .max_by_key(|p| {
            first
                .ledger
                .files
                .iter()
                .find(|f| &&f.path == p)
                .map_or(0, |f| f.text.len())
        })
        .unwrap()
        .clone();
    let base = db.text(&busiest).unwrap();
    let errors = first.ledger.errors.len();
    for (name, stage) in [
        ("parse", Stage::Parse),
        ("book", Stage::Book),
        ("full", Stage::Full),
    ] {
        let start = Instant::now();
        for i in 0..n {
            db.set_file(&busiest, format!("{base}\n; edit {i}\n"));
            std::hint::black_box(db.load(stage));
        }
        println!(
            "after a change to {} ({name}): {:.1} ms",
            busiest.rsplit('/').next().unwrap(),
            start.elapsed().as_secs_f64() * 1000.0 / f64::from(n)
        );
    }
    let start = Instant::now();
    for _ in 0..n {
        std::hint::black_box(db.load(Stage::Full));
    }
    println!(
        "unchanged (full): {:.1} ms; errors {errors}",
        start.elapsed().as_secs_f64() * 1000.0 / f64::from(n)
    );

    // the Db's result is a fresh load's, after an entry is added in the middle of the busiest file
    let mid = base[..base.len() / 2].rfind("\n\n").map_or(0, |i| i + 2);
    let edited = format!(
        "{}2020-06-15 * \"edit\"\n  Expenses:Nothing 1 CNY\n  Assets:Nothing\n\n{}",
        &base[..mid],
        &base[mid..]
    );
    db.set_file(&busiest, edited.clone());
    let a = db.load(Stage::Full).ledger;
    let mut o = Overlay::new(FsSource);
    o.set(busiest.clone(), edited);
    let b = load(&ledger, &o, Stage::Full);
    assert_eq!(format!("{:?}", a.directives), format!("{:?}", b.directives));
    assert_eq!(format!("{:?}", a.errors), format!("{:?}", b.errors));
    println!(
        "equal to a fresh load after an edit: {} entries, {} errors",
        a.directives.len(),
        a.errors.len()
    );
}
