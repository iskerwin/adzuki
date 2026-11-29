//! Times reloading through the Db after changing one file in memory (nothing is written):
//! `cargo run --release --example time_db -- LEDGER [N]`.

use std::time::Instant;

use adzuki_engine::{Db, FsSource, Overlay, Stage, load};

/// The median and 90th percentile of a load, the result's drop included (as an editor replacing its last result).
fn spread(mut times: Vec<std::time::Duration>) -> String {
    times.sort();
    let ms = |q: f64| times[((times.len() - 1) as f64 * q) as usize].as_secs_f64() * 1000.0;
    format!("median {:.1} ms, p90 {:.1} ms", ms(0.5), ms(0.9))
}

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
    // the file of the ledger's latest transaction, as the one being edited: where a day's bookkeeping goes
    let latest = first
        .ledger
        .directives
        .iter()
        .rev()
        .find(|d| {
            matches!(d.kind, adzuki_core::data::Kind::Transaction { .. })
                && d.span.end > d.span.start
        })
        .expect("a transaction");
    let busiest = first
        .ledger
        .files
        .iter()
        .find(|f| f.id == latest.span.file)
        .unwrap()
        .path
        .clone();
    let base = db.text(&busiest).unwrap();
    let errors = first.ledger.errors.len();
    let file_id = first
        .ledger
        .files
        .iter()
        .find(|f| f.path == busiest)
        .unwrap()
        .id;
    // the first amount of the latest transaction in that file that has one: what a day's bookkeeping changes
    let amount = first
        .ledger
        .directives
        .iter()
        .rev()
        .filter(|d| {
            d.span.file == file_id && matches!(d.kind, adzuki_core::data::Kind::Transaction { .. })
        })
        .find_map(|d| {
            let r = d.span.range();
            let text = &base[r.clone()];
            let start =
                text.find('\n')? + text[text.find('\n')?..].find(|c: char| c.is_ascii_digit())?;
            let len = text[start..]
                .find(|c: char| !(c.is_ascii_digit() || c == '.'))
                .unwrap_or(text.len() - start);
            Some(r.start + start..r.start + start + len)
        })
        .expect("a transaction with an amount");
    let mid = base[..base.len() / 2].rfind("\n\n").map_or(0, |i| i + 2);
    type Edit<'a> = Box<dyn Fn(u32) -> String + 'a>;
    let cases: [(&str, Edit); 3] = [
        (
            "comment appended",
            Box::new(|i| format!("{base}\n; edit {i}\n")),
        ),
        (
            "latest amount changed",
            Box::new(|i| {
                format!(
                    "{}{}{}{}",
                    &base[..amount.end],
                    i % 10,
                    &base[amount.end..],
                    ""
                )
            }),
        ),
        (
            "entry inserted mid-file",
            Box::new(|i| {
                format!(
                    "{}2020-06-15 * \"edit {i}\"\n  Expenses:Nothing 1 CNY\n  Assets:Nothing\n\n{}",
                    &base[..mid],
                    &base[mid..]
                )
            }),
        ),
    ];
    for (what, edit) in &cases {
        for (name, stage) in [
            ("parse", Stage::Parse),
            ("book", Stage::Book),
            ("full", Stage::Full),
        ] {
            db.set_file(&busiest, base.clone());
            db.load(stage);
            let mut times = Vec::new();
            for i in 0..n {
                db.set_file(&busiest, edit(i));
                let start = Instant::now();
                std::hint::black_box(db.load(stage));
                times.push(start.elapsed());
            }
            println!(
                "{what} in {} ({name}): {}",
                busiest.rsplit('/').next().unwrap(),
                spread(times)
            );
        }
    }
    db.set_file(&busiest, base.clone());
    db.load(Stage::Full);
    let mut times = Vec::new();
    for _ in 0..n {
        let start = Instant::now();
        std::hint::black_box(db.load(Stage::Full));
        times.push(start.elapsed());
    }
    println!("unchanged (full): {}; errors {errors}", spread(times));

    // the Db's result is a fresh load's, after an entry is added in the middle of the busiest file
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
