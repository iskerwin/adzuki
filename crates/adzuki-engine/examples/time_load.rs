//! Times loading a ledger to each stage:
//! `cargo run --release --example time_load -- LEDGER [N] [parse|book|full]`.

use std::time::Instant;

use adzuki_engine::{FsSource, Stage, load};

fn main() {
    let mut args = std::env::args().skip(1);
    let ledger = args.next().expect("usage: time_load LEDGER [N] [STAGE]");
    let root = std::path::absolute(&ledger)
        .expect("a path")
        .to_string_lossy()
        .into_owned();
    let n: u32 = args.next().map_or(20, |s| s.parse().expect("a count"));
    let stages = match args.next().as_deref() {
        None => vec![Stage::Parse, Stage::Book, Stage::Full],
        Some("parse") => vec![Stage::Parse],
        Some("book") => vec![Stage::Book],
        Some("full") => vec![Stage::Full],
        Some(other) => panic!("unknown stage {other}"),
    };
    for stage in stages {
        let start = Instant::now();
        for _ in 0..n {
            std::hint::black_box(load(&root, &FsSource, stage));
        }
        println!(
            "{stage:?}: {:.1} ms",
            start.elapsed().as_secs_f64() * 1000.0 / f64::from(n)
        );
    }
}
