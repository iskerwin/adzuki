//! How long the overview takes on a large ledger: `cargo run --release -p adzuki-ffi --example time_overview FILE`.

use std::sync::Arc;
use std::time::Instant;

use adzuki_ffi::{FileSource, LedgerDb, OverviewQuery, PageLanguage, SourceError, WalkDir};

struct One(String);

impl FileSource for One {
    fn read(&self, _: String) -> Result<String, SourceError> {
        Ok(self.0.clone())
    }
    fn glob(&self, _: String) -> Result<Vec<String>, SourceError> {
        Ok(Vec::new())
    }
    fn exists(&self, _: String) -> bool {
        true
    }
    fn walk(&self, _: String) -> Result<Vec<WalkDir>, SourceError> {
        Ok(Vec::new())
    }
}

fn main() {
    let path = std::env::args().nth(1).expect("a ledger");
    let text = std::fs::read_to_string(&path).expect("read");
    let db = LedgerDb::new(path, Arc::new(One(text)));
    let s = db.load_snapshot(0).snapshot;
    let today = || "2027-01-02".to_owned();
    for time in ["2026-12", "2026-11", "2026-10", "2026", "2025"] {
        let at = Instant::now();
        let query = OverviewQuery {
            time: time.to_owned(),
            ..OverviewQuery::default()
        };
        let o = s.overview(query, PageLanguage::Chinese, today()).unwrap();
        println!("{time}: {:?} {}", at.elapsed(), o.is_some());
    }
    for _ in 0..3 {
        let at = Instant::now();
        let w = s.waiting(None, PageLanguage::Chinese, today()).unwrap();
        println!(
            "waiting: {:?} {} {}",
            at.elapsed(),
            w.todo.len(),
            w.notices.len()
        );
    }
}
