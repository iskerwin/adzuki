//! What `plugins_diff.py` runs: each configuration string is one thing to check. `checks.py` does the same in Python.

wit_bindgen::generate!({ path: "../../crates/adzuki-plugins/wit", world: "plugin" });

use adzuki::plugin::types::{Amount, Change, Kind, Note, Open, Posting, Problem, Transaction, Value};

struct Checks;

fn done(changes: Vec<Change>) -> Result<Outcome, String> {
    Ok(Outcome {
        changes,
        problems: Vec::new(),
    })
}

fn note(date: &str) -> Entry {
    Entry {
        date: date.into(),
        kind: Kind::Note(Note {
            account: "Assets:Checks".into(),
            comment: "x".into(),
            tags: Vec::new(),
            links: Vec::new(),
        }),
        meta: Vec::new(),
    }
}

impl Guest for Checks {
    fn run(
        entries: Vec<Entry>,
        options: Vec<Setting>,
        config: Option<String>,
    ) -> Result<Outcome, String> {
        let numbered = || entries.clone().into_iter().enumerate().map(|(n, e)| (n as u32, e));
        match config.as_deref().unwrap_or("") {
            // every entry by itself
            "same" => done(numbered().map(Change::Replace).collect()),
            // a fee on every third transaction, on an account of its own
            "add" => {
                let Some(first) = entries.first() else {
                    return done(Vec::new());
                };
                let mut out = Vec::new();
                for account in ["Assets:Checks", "Expenses:Checks"] {
                    out.push(Change::Add(Entry {
                        date: first.date.clone(),
                        kind: Kind::Open(Open {
                            account: account.into(),
                            currencies: Vec::new(),
                            booking: None,
                        }),
                        meta: Vec::new(),
                    }));
                }
                let txns = entries.iter().filter(|e| matches!(e.kind, Kind::Transaction(_)));
                for (i, e) in txns.enumerate().filter(|(i, _)| i % 3 == 0) {
                    let leg = |account: &str, sign: &str| Posting {
                        account: account.into(),
                        units: Some(Amount {
                            number: format!("{sign}{i}.25"),
                            currency: "XCK".into(),
                        }),
                        cost: None,
                        price: None,
                        flag: None,
                        meta: Vec::new(),
                    };
                    out.push(Change::Add(Entry {
                        date: e.date.clone(),
                        kind: Kind::Transaction(Transaction {
                            flag: "*".into(),
                            payee: None,
                            narration: format!("Fee \"{i}\" \\ 费用"),
                            tags: vec!["checks".into()],
                            links: Vec::new(),
                            postings: vec![leg("Expenses:Checks", ""), leg("Assets:Checks", "-")],
                        }),
                        meta: vec![adzuki::plugin::types::Meta {
                            key: "nth".into(),
                            value: Value::Number(i.to_string()),
                        }],
                    }));
                }
                done(out)
            }
            // every transaction tagged: its postings stay as they were written
            "tag" => done(
                numbered()
                    .filter_map(|(n, mut e)| {
                        let Kind::Transaction(t) = &mut e.kind else {
                            return None;
                        };
                        t.tags.push("seen".into());
                        Some(Change::Replace((n, e)))
                    })
                    .collect(),
            ),
            // every transaction with a payee: tagged, linked, its payee in capitals, a note on its first posting
            "replace" => done(
                numbered()
                    .filter_map(|(n, mut e)| {
                        let Kind::Transaction(t) = &mut e.kind else {
                            return None;
                        };
                        t.payee = Some(t.payee.as_ref().filter(|p| !p.is_empty())?.to_ascii_uppercase());
                        t.tags.push("seen".into());
                        t.links.push(format!("n-{n}"));
                        if let Some(p) = t.postings.first_mut() {
                            p.meta.retain(|m| m.key != "seen");
                            p.meta.push(adzuki::plugin::types::Meta {
                                key: "seen".into(),
                                value: Value::Bool(true),
                            });
                        }
                        Some(Change::Replace((n, e)))
                    })
                    .collect(),
            ),
            // notes, events and prices go
            "remove" => done(
                numbered()
                    .filter(|(_, e)| matches!(e.kind, Kind::Note(_) | Kind::Event(_) | Kind::Price(_)))
                    .map(|(n, _)| Change::Remove(n))
                    .collect(),
            ),
            // a message on every balance, and one on nothing
            "report" => {
                let mut problems: Vec<Problem> = numbered()
                    .filter(|(_, e)| matches!(e.kind, Kind::Balance(_)))
                    .map(|(n, _)| Problem {
                        entry: Some(n),
                        message: "a balance".into(),
                    })
                    .collect();
                problems.push(Problem {
                    entry: None,
                    message: format!("{} entries", entries.len()),
                });
                Ok(Outcome {
                    changes: Vec::new(),
                    problems,
                })
            }
            "options" => Ok(Outcome {
                changes: Vec::new(),
                problems: options
                    .iter()
                    .map(|o| Problem {
                        entry: None,
                        message: format!("{}={}", o.name, o.values.join(",")),
                    })
                    .collect(),
            }),
            "refuse" => Err("it won't".into()),
            "panic" => panic!("on purpose"),
            "endless" => {
                let mut n = 0u64;
                loop {
                    n = core::hint::black_box(n.wrapping_add(1));
                }
            }
            "memory" => {
                let mut all: Vec<Vec<u8>> = Vec::new();
                loop {
                    all.push(core::hint::black_box(vec![1; 16 << 20]));
                }
            }
            "nowhere" => done(vec![Change::Remove(u32::MAX)]),
            "twice" => done(vec![Change::Remove(0), Change::Remove(0)]),
            "date" => done(vec![Change::Add(note("2020-02-30"))]),
            "account" => {
                let mut e = note("2020-01-01");
                e.kind = Kind::Close("Assets:A\n2020-01-01 open Assets:B".into());
                done(vec![Change::Add(e)])
            }
            "half" => {
                // the first is right, the second isn't: neither is made
                done(vec![Change::Remove(0), Change::Add(note("never"))])
            }
            other => Err(format!("unknown check {other:?}")),
        }
    }
}

export!(Checks);
