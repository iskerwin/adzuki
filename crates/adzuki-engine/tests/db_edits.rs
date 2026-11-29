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
    /// Bytes replaced anywhere in a file's entries: inside an entry, across two, a stray quote.
    Bytes(usize, prop::sample::Index, usize, &'static str),
    Header(Header),
}

/// The options, plugin and includes of the main file.
#[derive(Clone, Debug, Default)]
struct Header {
    plugin: bool,
    booking: Option<&'static str>,
    tolerance: bool,
    second_currency: bool,
    without_b: bool,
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
        h.push_str("\n2024-01-01 open Assets:Cash\n2024-01-01 open Assets:Bank\n2024-01-01 open Assets:Stock\n2024-01-01 open Expenses:Food\n2024-01-01 open Income:Pay\n2024-01-01 open Equity:Open\n");
        h
    }
}

fn header() -> impl Strategy<Value = Header> {
    (
        any::<bool>(),
        prop::option::of(prop::sample::select(vec!["STRICT", "FIFO", "LIFO"])),
        any::<bool>(),
        any::<bool>(),
        prop::bool::weighted(0.2),
    )
        .prop_map(
            |(plugin, booking, tolerance, second_currency, without_b)| Header {
                plugin,
                booking,
                tolerance,
                second_currency,
                without_b,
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

fn edit() -> impl Strategy<Value = Edit> {
    prop_oneof![
        4 => (0..3usize, any::<prop::sample::Index>(), entry()).prop_map(|(f, i, e)| Edit::Insert(f, i, e)),
        2 => (0..3usize, any::<prop::sample::Index>()).prop_map(|(f, i)| Edit::Delete(f, i)),
        2 => (0..3usize, any::<prop::sample::Index>(), entry()).prop_map(|(f, i, e)| Edit::Replace(f, i, e)),
        3 => (0..3usize, any::<prop::sample::Index>(), 0usize..12, bytes()).prop_map(|(f, i, n, b)| Edit::Bytes(f, i, n, b)),
        1 => header().prop_map(Edit::Header),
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

fn same(db: &mut Db<&Mem>, mem: &Mem, stage: Stage) -> Result<(), TestCaseError> {
    let a = db.load(stage).ledger;
    let b = load(FILES[0], mem, stage);
    prop_assert_eq!(format!("{:?}", a.errors), format!("{:?}", b.errors));
    prop_assert_eq!(a.directives.len(), b.directives.len());
    for (x, y) in a.directives.iter().zip(&b.directives) {
        prop_assert_eq!(format!("{x:?}"), format!("{y:?}"));
    }
    prop_assert_eq!(format!("{:?}", a.options), format!("{:?}", b.options));
    prop_assert_eq!(a.files.len(), b.files.len());
    for (x, y) in a.files.iter().zip(&b.files) {
        prop_assert_eq!(&x.path, &y.path);
        prop_assert_eq!(&*x.text, &*y.text);
        prop_assert_eq!(&*x.tokens, &*y.tokens);
    }
    Ok(())
}

fn stage() -> impl Strategy<Value = Stage> {
    prop_oneof![1 => Just(Stage::Parse), 1 => Just(Stage::Book), 3 => Just(Stage::Full)]
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, ..ProptestConfig::default() })]
    #[test]
    fn incremental_loads_equal_fresh_loads(
        a in prop::collection::vec(entry(), 0..25),
        b in prop::collection::vec(entry(), 0..25),
        edits in prop::collection::vec((edit(), stage()), 1..25),
        every in 1usize..6,
    ) {
        let mem = Mem::default();
        let mut head = Header::default();
        // the main file is its header and then entries; the others only entries
        let mut bodies = [String::new(), join(&a), join(&b)];
        let text = |head: &Header, bodies: &[String; 3], f: usize| if f == 0 { format!("{}\n{}", head.render(), bodies[0]) } else { bodies[f].clone() };
        for (f, path) in FILES.iter().enumerate() {
            mem.0.lock().unwrap().insert((*path).to_owned(), text(&head, &bodies, f));
        }
        let mut db = Db::new(FILES[0], &mem).with_checkpoint_every(every);
        same(&mut db, &mem, Stage::Full)?;
        for (e, stage) in edits {
            let file = match &e {
                Edit::Insert(f, ..) | Edit::Delete(f, _) | Edit::Replace(f, ..) | Edit::Bytes(f, ..) => *f,
                Edit::Header(_) => 0,
            };
            let mut bs = blocks(&bodies[file]);
            match e {
                Edit::Insert(_, i, s) => { bs.insert(i.index(bs.len() + 1), s); bodies[file] = join(&bs); }
                Edit::Delete(_, i) if !bs.is_empty() => { bs.remove(i.index(bs.len())); bodies[file] = join(&bs); }
                Edit::Replace(_, i, s) if !bs.is_empty() => { let k = i.index(bs.len()); bs[k] = s; bodies[file] = join(&bs); }
                Edit::Bytes(_, i, n, put) => {
                    let body = &bodies[file];
                    let at = i.index(body.len() + 1);
                    let end = (at + n).min(body.len());
                    bodies[file] = format!("{}{put}{}", &body[..at], &body[end..]);
                }
                Edit::Header(h) => head = h,
                _ => {}
            }
            let t = text(&head, &bodies, file);
            mem.0.lock().unwrap().insert(FILES[file].to_owned(), t.clone());
            db.set_file(FILES[file], t);
            same(&mut db, &mem, stage)?;
        }
    }
}
