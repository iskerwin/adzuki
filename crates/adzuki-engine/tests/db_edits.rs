//! The Db's incremental loads equal a fresh load after every edit of random edit sequences on generated ledgers:
//! the gate for every shortcut the Db takes.

use std::collections::HashMap;
use std::sync::Mutex;

use adzuki_engine::{Db, FileSource, SourceError, Stage, WalkDir, load};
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
        Ok(self
            .0
            .lock()
            .unwrap()
            .contains_key(p)
            .then(|| p.to_owned())
            .into_iter()
            .collect())
    }
    fn exists(&self, p: &str) -> bool {
        self.0.lock().unwrap().contains_key(p)
    }
    fn walk(&self, _: &str) -> Result<Vec<WalkDir>, SourceError> {
        Ok(Vec::new())
    }
}

const FILES: [&str; 3] = ["/l/main.bean", "/l/a.bean", "/l/b.bean"];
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
    Plugin(bool),
}

fn edit() -> impl Strategy<Value = Edit> {
    prop_oneof![
        4 => (0..3usize, any::<prop::sample::Index>(), entry()).prop_map(|(f, i, e)| Edit::Insert(f, i, e)),
        2 => (0..3usize, any::<prop::sample::Index>()).prop_map(|(f, i)| Edit::Delete(f, i)),
        2 => (0..3usize, any::<prop::sample::Index>(), entry()).prop_map(|(f, i, e)| Edit::Replace(f, i, e)),
        1 => prop::bool::ANY.prop_map(Edit::Plugin),
    ]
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

fn main_header(plugin: bool) -> String {
    let p = if plugin {
        "plugin \"beancount.plugins.check_commodity\"\n"
    } else {
        ""
    };
    format!(
        "option \"operating_currency\" \"CNY\"\n{p}include \"a.bean\"\ninclude \"b.bean\"\n\n2024-01-01 open Assets:Cash\n2024-01-01 open Assets:Bank\n2024-01-01 open Assets:Stock\n2024-01-01 open Expenses:Food\n2024-01-01 open Income:Pay\n2024-01-01 open Equity:Open\n"
    )
}

fn same(db: &mut Db<&Mem>, mem: &Mem, stage: Stage) -> Result<(), TestCaseError> {
    let a = db.load(stage).ledger;
    let b = load(FILES[0], mem, stage);
    prop_assert_eq!(format!("{:?}", a.errors), format!("{:?}", b.errors));
    prop_assert_eq!(a.directives.len(), b.directives.len());
    for (x, y) in a.directives.iter().zip(&b.directives) {
        prop_assert_eq!(format!("{x:?}"), format!("{y:?}"));
    }
    prop_assert_eq!(format!("{:?}", a.options), format!("{:?}", b.options));
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, ..ProptestConfig::default() })]
    #[test]
    fn incremental_loads_equal_fresh_loads(
        a in prop::collection::vec(entry(), 0..25),
        b in prop::collection::vec(entry(), 0..25),
        edits in prop::collection::vec(edit(), 1..25),
        every in 1usize..6,
    ) {
        let mem = Mem::default();
        let mut plugin = false;
        let mut texts = [main_header(plugin), join(&a), join(&b)];
        for (f, t) in FILES.iter().zip(&texts) {
            mem.0.lock().unwrap().insert((*f).to_owned(), t.clone());
        }
        let mut db = Db::new(FILES[0], &mem).with_checkpoint_every(every);
        same(&mut db, &mem, Stage::Full)?;
        for e in edits {
            let file = match &e {
                Edit::Insert(f, ..) | Edit::Delete(f, _) | Edit::Replace(f, ..) => *f,
                Edit::Plugin(_) => 0,
            };
            let is_plugin = matches!(e, Edit::Plugin(_));
            let header = main_header(plugin);
            let (head, body) = if file == 0 { texts[0].split_at(header.len()) } else { ("", texts[file].as_str()) };
            let mut bs = blocks(body);
            match e {
                Edit::Insert(_, i, s) => bs.insert(i.index(bs.len() + 1), s),
                Edit::Delete(_, i) if !bs.is_empty() => { bs.remove(i.index(bs.len())); }
                Edit::Replace(_, i, s) if !bs.is_empty() => { let k = i.index(bs.len()); bs[k] = s; }
                Edit::Plugin(p) => plugin = p,
                _ => {}
            }
            let body = join(&bs);
            texts[file] = if file == 0 { format!("{}{}{body}", if is_plugin { main_header(plugin) } else { head.to_owned() }, if body.is_empty() { "" } else { "\n" }) } else { body };
            mem.0.lock().unwrap().insert(FILES[file].to_owned(), texts[file].clone());
            db.set_file(FILES[file], texts[file].clone());
            same(&mut db, &mem, Stage::Full)?;
        }
    }
}
