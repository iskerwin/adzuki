//! `adzuki doctor`: explanations of a ledger.

use std::process::ExitCode;

use adzuki_diag::doctor::{Conversion, context, entry_at, linked, missing_opens, region};
use adzuki_engine::{FsSource, Overlay, Parsed, Stage, load};
use clap::Subcommand;

#[derive(Subcommand)]
pub enum Doctor {
    /// The entry at FILE:LINE and the balances of its accounts before and after it.
    Context { ledger: String, at: String },
    /// The entries linked (`^link`) to the one at FILE:LINE.
    Linked { ledger: String, at: String },
    /// The `open` directives the ledger lacks, dated at each account's first use.
    MissingOpen { ledger: String },
    /// Every option and its value.
    ListOptions { ledger: String },
    /// Formats every file in memory and checks the ledger loads the same.
    Roundtrip { ledger: String },
    /// The transactions on lines START to END (of the main file, or FILE) and each account's total over them.
    Region {
        ledger: String,
        /// START:END or FILE:START:END, lines inclusive.
        region: String,
        /// Sum lots at cost instead of in units.
        #[arg(long)]
        cost: bool,
    },
}

fn full(ledger: &str) -> (String, Parsed) {
    let root = adzuki_core::path::normalize(&crate::absolute(ledger));
    let l = load(&root, &FsSource, Stage::Full);
    (root, l)
}

fn at(ledger: &Parsed, at: &str) -> Result<usize, String> {
    let (file, line) = at.rsplit_once(':').ok_or("expected FILE:LINE")?;
    let line: u32 = line
        .parse()
        .map_err(|_| format!("not a line number: {line}"))?;
    let file = adzuki_core::path::normalize(&crate::absolute(file));
    entry_at(ledger, &file, line).ok_or_else(|| format!("no entry at {file}:{line}"))
}

fn source(l: &Parsed, i: usize) -> &str {
    let d = &l.directives[i];
    l.files
        .iter()
        .find(|f| f.id == d.span.file)
        .map_or("", |f| &f.text[d.span.range()])
}

pub fn run(cmd: Doctor) -> ExitCode {
    let result = match cmd {
        Doctor::Context { ledger, at: a } => {
            let (_, l) = full(&ledger);
            at(&l, &a).map(|i| {
                println!("{}\n", source(&l, i).trim_end());
                let changes = context(&l, i);
                let w = changes
                    .iter()
                    .map(|c| c.account.chars().count())
                    .max()
                    .unwrap_or(0);
                for c in changes {
                    println!("{:<w$}  {}  ->  {}", c.account, c.before, c.after);
                }
            })
        }
        Doctor::Linked { ledger, at: a } => {
            let (_, l) = full(&ledger);
            at(&l, &a).map(|i| {
                for j in linked(&l, i) {
                    println!("{}\n", source(&l, j).trim_end());
                }
            })
        }
        Doctor::Region {
            ledger,
            region: spec,
            cost,
        } => {
            let (root, l) = full(&ledger);
            let parts: Vec<&str> = spec.rsplitn(3, ':').collect();
            let lines = match parts.as_slice() {
                [end, start, rest @ ..] => start
                    .parse::<u32>()
                    .ok()
                    .zip(end.parse::<u32>().ok())
                    .map(|(a, b)| {
                        let file = rest.first().map_or(root.clone(), |f| {
                            adzuki_core::path::normalize(&crate::absolute(f))
                        });
                        (file, a, b)
                    }),
                _ => None,
            };
            match lines {
                None => Err(format!("expected START:END or FILE:START:END, not {spec}")),
                Some((file, a, b)) => {
                    let r = region(
                        &l,
                        &file,
                        a,
                        b,
                        if cost {
                            Conversion::Cost
                        } else {
                            Conversion::Units
                        },
                    );
                    for &i in &r.entries {
                        println!(
                            "{}:{}\n{}\n",
                            file,
                            l.directives[i].meta.line,
                            source(&l, i).trim_end()
                        );
                    }
                    let w = r
                        .balances
                        .iter()
                        .map(|(a, _)| a.chars().count())
                        .max()
                        .unwrap_or(0);
                    for (a, total) in &r.balances {
                        println!("{a:<w$}  {total}");
                    }
                    println!("\nNet income  {}", r.net_income);
                    Ok(())
                }
            }
        }
        Doctor::MissingOpen { ledger } => {
            let (_, l) = full(&ledger);
            for o in missing_opens(&l) {
                println!("{o}");
            }
            Ok(())
        }
        Doctor::ListOptions { ledger } => {
            let (_, l) = full(&ledger);
            for (k, v) in l.options.iter() {
                println!("{k}: {v:?}");
            }
            Ok(())
        }
        Doctor::Roundtrip { ledger } => {
            let (root, before) = full(&ledger);
            let mut o = Overlay::new(FsSource);
            for f in &before.files {
                o.set(
                    f.path.clone(),
                    adzuki_edit::format(&f.text, adzuki_edit::Style::default()),
                );
            }
            let after = load(&root, &o, Stage::Full);
            // the canonical dump: what the oracle compares (lines, not byte offsets, which formatting moves)
            let dump = |l: &Parsed| crate::dump::Dumper::new(&root).dump(l, "full");
            if dump(&before) == dump(&after) {
                println!(
                    "formatting every file leaves the ledger as it is ({} entries)",
                    before.directives.len()
                );
                Ok(())
            } else {
                Err("formatting changes what the ledger reads as".into())
            }
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("doctor: {e}");
            ExitCode::FAILURE
        }
    }
}
