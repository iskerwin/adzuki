//! `LedgerDb` as the apps use it: files set one after another, each load packed. Every load must give the bytes a
//! fresh `load_packed` gives for the same files, and each delta, applied to the load it was taken against, the
//! ledger a fresh `load` gives.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use adzuki_ffi::{FileSource, Ledger, LedgerDb, SourceError, WalkDir, load, load_packed};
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
    /// a small change to the text of a journal that exists: file index, where (wrapped to its length), what
    Edit(u8, u16, u8),
    /// the next delta is asked for against a load the app no longer holds
    Forget,
    Load,
}

/// `text` with one small change at `at`: a digit, a newline, a whole entry, a comment line, a byte gone, or one
/// byte turned into a newline or a newline into a space (the same length: what follows moves lines, not bytes)
fn edit(text: &str, at: u16, what: u8) -> String {
    let at = at as usize % (text.len() + 1);
    let mut t = text.to_owned();
    match what % 7 {
        5 | 6 => {
            if at < t.len() {
                let by = if t.as_bytes()[at] == b'\n' { " " } else { "\n" };
                t.replace_range(at..=at, by);
            }
        }
        0 => t.insert(at, '1'),
        1 => t.insert(at, '\n'),
        2 => t.insert_str(
            at,
            "\n2024-02-03 * \"In\"\n  Expenses:Food  3 CNY\n  Assets:Cash\n",
        ),
        3 => t.insert_str(at, "  ; note\n"),
        _ => {
            if at < t.len() {
                t.remove(at);
            }
        }
    }
    t
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        6 => (0u8..4, prop::collection::vec((any::<u8>(), any::<u8>(), any::<u16>()), 0..6)).prop_map(|(f, e)| Step::Journal(f, e)),
        1 => any::<bool>().prop_map(Step::Booking),
        6 => (0u8..4, any::<u16>(), any::<u8>()).prop_map(|(f, at, w)| Step::Edit(f, at, w)),
        1 => Just(Step::Forget),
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
        // the load the app holds, and its number
        let mut held: (u64, Ledger) = (0, Ledger { files: vec![], directives: vec![], errors: vec![], options: vec![] });
        let mut forget = false;
        let mut check = |forget: &mut bool| {
            let snapshot = Arc::new(Files(Mutex::new(files.0.lock().unwrap().clone())));
            prop_assert_eq!(db.load_packed(), load_packed(MAIN.into(), snapshot.clone()));
            let asked = if std::mem::take(forget) { held.0.saturating_sub(1) } else { held.0 };
            let (l, base, generation, _) = db.load_delta_onto(asked, &held.1);
            // taken against the load asked for when that is the last one, otherwise against none
            prop_assert_eq!(base, if asked != 0 && asked == held.0 { asked } else { 0 });
            prop_assert_eq!(format!("{l:?}"), format!("{:?}", load(MAIN.into(), snapshot)));
            held = (generation, l);
            Ok(())
        };
        check(&mut forget)?;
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
                Step::Edit(f, at, w) => {
                    let path = format!("/l/j/{}.bean", 2024 + f as u32);
                    let Some(old) = files.0.lock().unwrap().get(&path).cloned() else { continue };
                    let text = edit(&old, at, w);
                    files.0.lock().unwrap().insert(path.clone(), text.clone());
                    db.set_file(path, text);
                }
                Step::Forget => forget = true,
                Step::Load => check(&mut forget)?,
            }
        }
        check(&mut forget)?;
        // nothing changed since: every directive is sent as an index
        let (l, _, _, same) = db.load_delta_onto(held.0, &held.1);
        prop_assert_eq!(same, l.directives.len());
    }
}

/// A number written another way with the same value and length (`001` → `1.0`): the engine's directives compare
/// equal (decimals compare by value) and sit at the same place, but the app must get the new writing.
#[test]
fn a_number_written_another_way_is_sent() {
    let text = |n: &str| {
        format!(
            "2024-01-01 open Assets:Cash\n2024-01-01 open Expenses:Food\n2024-02-02 * \"Shop\"\n  Expenses:Food  {n} CNY\n  Assets:Cash\n"
        )
    };
    let files = Arc::new(Files::default());
    files.0.lock().unwrap().insert(MAIN.into(), text("001"));
    let db = LedgerDb::new(MAIN.into(), files.clone());
    let empty = Ledger {
        files: vec![],
        directives: vec![],
        errors: vec![],
        options: vec![],
    };
    let (first, _, generation, _) = db.load_delta_onto(0, &empty);
    db.set_file(MAIN.into(), text("1.0"));
    let (l, base, _, same) = db.load_delta_onto(generation, &first);
    assert_eq!(base, generation);
    assert_eq!(same, 2, "the two opens");
    files.0.lock().unwrap().insert(MAIN.into(), text("1.0"));
    let fresh = load(
        MAIN.into(),
        Arc::new(Files(Mutex::new(files.0.lock().unwrap().clone()))),
    );
    assert_eq!(format!("{l:?}"), format!("{fresh:?}"));
    assert!(format!("{l:?}").contains("\"1.0\""));
}

/// A number another entry works out, written differently after an amount it comes from changes its writing only
/// (`2` → `2.00` in another file): the balance's own text and place are the same, and its difference the same
/// value, but the app must get the new writing.
#[test]
fn a_worked_out_number_written_another_way_is_sent() {
    let main = "2024-01-01 open Assets:Cash\n2024-01-01 open Income:Gain\ninclude \"j/2024.bean\"\n\
                2024-01-05 balance Assets:Cash  1 CNY\n";
    let journal =
        |n: &str| format!("2024-01-02 * \"Pay\"\n  Assets:Cash  {n} CNY\n  Income:Gain\n");
    let files = Arc::new(Files::default());
    files.0.lock().unwrap().insert(MAIN.into(), main.into());
    files
        .0
        .lock()
        .unwrap()
        .insert("/l/j/2024.bean".into(), journal("2"));
    let db = LedgerDb::new(MAIN.into(), files.clone());
    let empty = Ledger {
        files: vec![],
        directives: vec![],
        errors: vec![],
        options: vec![],
    };
    let (first, _, generation, _) = db.load_delta_onto(0, &empty);
    files
        .0
        .lock()
        .unwrap()
        .insert("/l/j/2024.bean".into(), journal("2.00"));
    db.set_file("/l/j/2024.bean".into(), journal("2.00"));
    let (l, _, _, _) = db.load_delta_onto(generation, &first);
    let fresh = load(
        MAIN.into(),
        Arc::new(Files(Mutex::new(files.0.lock().unwrap().clone()))),
    );
    assert_eq!(format!("{l:?}"), format!("{fresh:?}"));
    assert!(
        format!("{fresh:?}").contains("\"1.00\""),
        "the difference is written as worked out: {fresh:?}"
    );
}
