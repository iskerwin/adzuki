//! `LedgerDb` as the apps use it: files set one after another, each load packed. Every load must give the bytes a
//! fresh `load_packed` gives for the same files.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use adzuki_ffi::{FileSource, LedgerDb, SourceError, WalkDir, load_packed};
use proptest::prelude::*;

/// The files as they are now; the app's source (its cache with the queue applied) changes the same way.
#[derive(Default)]
struct Files(Mutex<BTreeMap<String, String>>);

impl FileSource for Files {
    fn read(&self, path: String) -> Result<String, SourceError> {
        self.0
            .lock()
            .unwrap()
            .get(&path)
            .cloned()
            .ok_or(SourceError::NotFound)
    }
    fn glob(&self, pattern: String) -> Result<Vec<String>, SourceError> {
        let dir = pattern.trim_end_matches("*.bean");
        Ok(self
            .0
            .lock()
            .unwrap()
            .keys()
            .filter(|p| p.starts_with(dir) && p.ends_with(".bean") && !p[dir.len()..].contains('/'))
            .cloned()
            .collect())
    }
    fn exists(&self, path: String) -> bool {
        self.0.lock().unwrap().contains_key(&path)
    }
    fn walk(&self, _top: String) -> Result<Vec<WalkDir>, SourceError> {
        Ok(vec![])
    }
}

const MAIN: &str = "/l/main.bean";

fn main_text(booking: bool) -> String {
    format!(
        "option \"operating_currency\" \"CNY\"\n2024-01-01 open Assets:Cash\n2024-01-01 open Assets:Broker{}\n\
         2024-01-01 open Expenses:Food\n2024-01-01 open Income:Gain\ninclude \"j/*.bean\"\n",
        if booking { " \"FIFO\"" } else { "" }
    )
}

/// one entry of a journal file, from a small set that covers booking, balances, pads and errors
fn entry(kind: u8, day: u8, n: u16) -> String {
    let d = format!("2024-02-{:02}", day % 28 + 1);
    match kind % 7 {
        0 => format!(
            "{d} * \"Shop\" \"lunch {n}\"\n  Expenses:Food  {}.{:02} CNY\n  Assets:Cash\n",
            n % 90,
            n % 100
        ),
        1 => format!(
            "{d} * \"Buy\"\n  Assets:Broker  {} HOOL {{{} CNY}}\n  Assets:Cash\n",
            n % 5 + 1,
            n % 30 + 10
        ),
        2 => format!(
            "{d} * \"Sell\"\n  Assets:Broker  -1 HOOL {{}} @ 40 CNY\n  Assets:Cash  40 CNY\n  Income:Gain\n"
        ),
        3 => format!("{d} balance Assets:Cash  -{} CNY\n", n % 200),
        4 => format!("{d} pad Assets:Cash Income:Gain\n"),
        5 => format!("{d} * \"Broken \"quote\n  Expenses:Food  1 CNY\n  Assets:Cash\n"),
        _ => format!("{d} price HOOL {} CNY\n", n % 50 + 1),
    }
}

#[derive(Debug, Clone)]
enum Step {
    /// file index (a new one when past the last), its entries
    Journal(u8, Vec<(u8, u8, u16)>),
    Booking(bool),
    Load,
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        6 => (0u8..4, prop::collection::vec((any::<u8>(), any::<u8>(), any::<u16>()), 0..6)).prop_map(|(f, e)| Step::Journal(f, e)),
        1 => any::<bool>().prop_map(Step::Booking),
        3 => Just(Step::Load),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(300))]
    #[test]
    fn each_load_is_a_fresh_load(steps in prop::collection::vec(step(), 1..20)) {
        let files = Arc::new(Files::default());
        files.0.lock().unwrap().insert(MAIN.into(), main_text(false));
        files.0.lock().unwrap().insert("/l/j/2024.bean".into(), entry(0, 1, 5));
        let db = LedgerDb::new(MAIN.into(), files.clone());
        let check = || {
            let snapshot = Files(Mutex::new(files.0.lock().unwrap().clone()));
            let fresh = load_packed(MAIN.into(), Arc::new(snapshot));
            prop_assert_eq!(db.load_packed(), fresh);
            Ok(())
        };
        check()?;
        for s in steps {
            match s {
                Step::Journal(f, es) => {
                    let path = format!("/l/j/{}.bean", 2024 + f as u32);
                    let text: String = es.iter().map(|&(k, d, n)| entry(k, d, n)).collect();
                    files.0.lock().unwrap().insert(path.clone(), text.clone());
                    db.set_file(path, text);
                }
                Step::Booking(b) => {
                    files.0.lock().unwrap().insert(MAIN.into(), main_text(b));
                    db.set_file(MAIN.into(), main_text(b));
                }
                Step::Load => check()?,
            }
        }
        check()?;
    }
}
