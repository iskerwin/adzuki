//! `adzuki plan`: what the ledger's plans mean today (docs/planning.md). Only `due --write` writes.

use std::process::ExitCode;

use adzuki_core::{Date, Decimal, path};
use adzuki_edit::intent::{insert_dated, render};
use adzuki_edit::{Style, apply};
use adzuki_engine::Parsed;
use adzuki_engine::write::{self, Write};
use adzuki_plan::{Occurrence, Plans, State, new_txn, occurrences};
use adzuki_query::render::json_string as js;
use adzuki_report::budgets::Budgets;
use adzuki_report::options::FavaOptions;

#[derive(clap::Args)]
pub struct Common {
    ledger: String,
    /// The day taken as today, YYYY-MM-DD; default the local date.
    #[arg(long, value_parser = day)]
    today: Option<Date>,
    /// JSON instead of text.
    #[arg(long)]
    json: bool,
}

#[derive(clap::Subcommand)]
pub enum Plan {
    /// The recurring transactions still going on, the next day of each and what it comes to a year.
    List(Common),
    /// The occurrences not in the ledger yet, up to today; `--write` adds them.
    Due {
        #[command(flatten)]
        common: Common,
        /// Up to this day (YYYY-MM-DD) instead of today.
        #[arg(long, value_parser = day)]
        through: Option<Date>,
        /// Every occurrence, those in the ledger too.
        #[arg(long, conflicts_with = "write")]
        all: bool,
        /// Write them into the ledger, each in date order.
        #[arg(long)]
        write: bool,
        /// Only the plan of this name.
        #[arg(long)]
        name: Option<String>,
        /// The file to write to, relative to the main file; `{year}` is the transaction's year. Default: the main file.
        #[arg(long, requires = "write")]
        file: Option<String>,
        /// Write even if they add errors.
        #[arg(long, requires = "write")]
        force: bool,
    },
    /// Asset and liability balances at the end of each month to come.
    Forecast {
        #[command(flatten)]
        common: Common,
        /// Up to this day (YYYY-MM-DD); default a year from today.
        #[arg(long, value_parser = day)]
        until: Option<Date>,
        /// Each account too.
        #[arg(long)]
        accounts: bool,
    },
    /// How far each goal is, and whether the plans lead to it.
    Goals(Common),
    /// Transactions that look recurring and no plan covers, as directives to paste into the ledger.
    Suggest(Common),
}

fn day(s: &str) -> Result<Date, String> {
    crate::add::date(s).ok_or_else(|| "not a date (YYYY-MM-DD)".to_owned())
}

struct Ready {
    ledger: Parsed,
    plans: Plans,
    today: Date,
    json: bool,
}

fn ready(c: Common) -> Option<Ready> {
    let ledger = crate::load_whole(&c.ledger, "plan")?;
    let [.., expenses] = ledger.options.root_names();
    let plans = Plans::new(ledger.directives.iter().map(|d| &**d), expenses);
    for p in &plans.problems {
        eprintln!("{}:{}: {}", p.file, p.line, p.kind);
    }
    Some(Ready {
        ledger,
        plans,
        today: c.today.unwrap_or_else(crate::add::today),
        json: c.json,
    })
}

/// 1 when a plan directive couldn't be read: what is shown lacks it.
fn done(r: &Ready) -> ExitCode {
    ExitCode::from(u8::from(!r.plans.problems.is_empty()))
}

fn year_on(d: Date) -> Date {
    adzuki_plan::Every {
        n: 1,
        step: adzuki_plan::Step::Year,
    }
    .nth(d, 1)
    .unwrap_or(d)
}

pub fn run(p: Plan) -> ExitCode {
    let out = match p {
        Plan::List(c) => ready(c).map(|r| list(&r)),
        Plan::Due {
            common,
            through,
            all,
            write,
            name,
            file,
            force,
        } => {
            let root = path::normalize(&crate::absolute(&common.ledger));
            ready(common).map(|r| {
                let through = through.unwrap_or(r.today);
                let mut found = occurrences(&r.plans, &r.ledger.directives, r.today, through);
                found.retain(|o| {
                    (all || o.open()) && name.as_ref().is_none_or(|n| *n == o.rule.name)
                });
                if write {
                    add(&r, &root, &found, file.as_deref(), force)
                } else {
                    due(&r, &found)
                }
            })
        }
        Plan::Forecast {
            common,
            until,
            accounts,
        } => {
            ready(common).map(|r| forecast(&r, until.unwrap_or_else(|| year_on(r.today)), accounts))
        }
        Plan::Goals(c) => ready(c).map(|r| goals(&r)),
        Plan::Suggest(c) => ready(c).map(|r| suggest(&r)),
    };
    out.unwrap_or(ExitCode::from(2))
}

/// The columns a terminal gives `s`: two for a Chinese, Japanese or Korean character.
fn width(s: &str) -> usize {
    let wide = |c: char| {
        matches!(c, '\u{1100}'..='\u{115f}' | '\u{2e80}'..='\u{a4cf}' | '\u{ac00}'..='\u{d7a3}'
            | '\u{f900}'..='\u{faff}' | '\u{fe30}'..='\u{fe6f}' | '\u{ff00}'..='\u{ff60}'
            | '\u{ffe0}'..='\u{ffe6}' | '\u{1f300}'..='\u{1faff}' | '\u{20000}'..='\u{3fffd}')
    };
    s.chars().map(|c| if wide(c) { 2 } else { 1 }).sum()
}

/// Rows with their columns as wide as their widest cell; `right` columns aligned right.
pub(crate) fn table(rows: &[Vec<String>], right: &[usize]) {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    let widest = |c: usize| {
        rows.iter()
            .filter_map(|r| r.get(c))
            .map(|s| width(s))
            .max()
            .unwrap_or(0)
    };
    let widths: Vec<usize> = (0..columns).map(widest).collect();
    for r in rows {
        let cells: Vec<String> = (r.iter().enumerate())
            .map(|(c, s)| {
                let pad = " ".repeat(widths[c] - width(s));
                if right.contains(&c) {
                    format!("{pad}{s}")
                } else {
                    format!("{s}{pad}")
                }
            })
            .collect();
        println!("{}", cells.join("  ").trim_end());
    }
}

fn sums(list: &[(String, Decimal)]) -> String {
    let all: Vec<String> = list.iter().map(|(c, n)| format!("{n} {c}")).collect();
    all.join(", ")
}

fn sums_json(list: &[(String, Decimal)]) -> String {
    let all: Vec<String> = (list.iter())
        .map(|(c, n)| format!("{}:{}", js(c), js(&n.to_string())))
        .collect();
    format!("{{{}}}", all.join(","))
}

fn date_or_null(d: Option<Date>) -> String {
    d.map_or_else(|| "null".to_owned(), |d| js(&d.to_string()))
}

fn list(r: &Ready) -> ExitCode {
    let far = year_on(year_on(r.today));
    let found = occurrences(&r.plans, &r.ledger.directives, r.today, far);
    let [assets, liabilities, ..] = r.ledger.options.root_names();
    let mut rows = Vec::new();
    let mut objects = Vec::new();
    let mut before = "";
    for rule in r.plans.rules.iter().filter(|x| x.goes_on(r.today)) {
        // one that takes over later is not in force yet
        if rule.sub.is_none() && std::mem::replace(&mut before, &rule.name) == rule.name {
            continue;
        }
        let next = (found.iter())
            .find(|o| std::ptr::eq(o.rule, rule) && o.open())
            .map(|o| o.date);
        let a_year = rule.a_year(&[assets, liabilities]);
        let every = match rule.every.n {
            1 => rule.every.step.word().to_owned(),
            n => format!("{} x{n}", rule.every.step.word()),
        };
        if r.json {
            objects.push(format!(
                "{{\"name\":{},\"payee\":{},\"every\":{},\"interval\":{},\"next\":{},\"until\":{},\"varies\":{},\"a_year\":{}}}",
                js(&rule.name),
                rule.payee.as_deref().map_or_else(|| "null".to_owned(), js),
                rule.every.n,
                js(rule.every.step.word()),
                date_or_null(next),
                date_or_null(rule.until),
                rule.varies,
                sums_json(&a_year)
            ));
        } else {
            let mark = if rule.varies { "~" } else { "" };
            rows.push(vec![
                next.map_or_else(|| "-".to_owned(), |d| d.to_string()),
                rule.name.clone(),
                rule.payee.clone().unwrap_or_default(),
                every,
                format!("{mark}{}", sums(&a_year)),
            ]);
        }
    }
    if r.json {
        println!("[{}]", objects.join(","));
    } else {
        rows.sort();
        if !rows.is_empty() {
            rows.insert(
                0,
                ["next", "name", "payee", "every", "a year"]
                    .map(str::to_owned)
                    .into(),
            );
        }
        table(&rows, &[4]);
    }
    done(r)
}

fn state(o: &Occurrence) -> (&'static str, Option<usize>) {
    match o.state {
        State::Recorded(i) => ("recorded", Some(i)),
        State::Matched(i) => ("matched", Some(i)),
        State::Due => ("due", None),
        State::Coming => ("coming", None),
    }
}

fn due(r: &Ready, found: &[Occurrence]) -> ExitCode {
    let place = |i: usize| {
        let m = &r.ledger.directives[i].meta;
        format!("{}:{}", m.file, m.line)
    };
    if r.json {
        let all: Vec<String> = (found.iter())
            .map(|o| {
                let (word, entry) = state(o);
                let legs: Vec<String> = (o.rule.legs.iter())
                    .map(|l| {
                        format!(
                            "[{},{},{}]",
                            js(&l.account),
                            js(&l.number.to_string()),
                            js(&l.currency)
                        )
                    })
                    .collect();
                format!(
                    "{{\"date\":{},\"name\":{},\"state\":{},\"entry\":{},\"postings\":[{}]}}",
                    js(&o.date.to_string()),
                    js(&o.rule.name),
                    js(word),
                    entry.map_or_else(|| "null".to_owned(), |i| js(&place(i))),
                    legs.join(",")
                )
            })
            .collect();
        println!("[{}]", all.join(","));
        return done(r);
    }
    let rows: Vec<Vec<String>> = (found.iter())
        .map(|o| {
            let (word, entry) = state(o);
            // a subscription that is over may not say its accounts
            let first = o.rule.legs.first();
            vec![
                o.date.to_string(),
                word.to_owned(),
                o.rule.name.clone(),
                first.map_or_else(String::new, |l| {
                    let about = if o.rule.varies { "~" } else { "" };
                    format!("{about}{} {}", l.number, l.currency)
                }),
                first.map_or_else(String::new, |l| l.account.clone()),
                entry.map(place).unwrap_or_default(),
            ]
        })
        .collect();
    table(&rows, &[3]);
    done(r)
}

fn add(r: &Ready, root: &str, found: &[Occurrence], file: Option<&str>, force: bool) -> ExitCode {
    let written = || -> Result<ExitCode, String> {
        let mut writes: Vec<Write> = Vec::new();
        for o in found {
            let target = match file {
                Some(f) => write::target(root, &f.replace("{year}", &o.date.year.to_string())),
                None => root.to_owned(),
            };
            let at = match writes.iter().position(|w| w.path == target) {
                Some(i) => i,
                None => {
                    let was = write::read(&target)?;
                    writes.push(Write {
                        path: target.clone(),
                        now: was.clone().unwrap_or_default(),
                        was,
                    });
                    writes.len() - 1
                }
            };
            let text = render(&new_txn(o), Style::default());
            let w = &mut writes[at];
            w.now = apply(&w.now, &[insert_dated(&w.now, o.date, &text)]);
            if !r.json {
                println!("{target}\n{text}");
            }
        }
        if writes.is_empty() {
            return Ok(done(r));
        }
        let change = write::prepare(root, writes)?;
        for e in &change.added {
            eprintln!("{}:{}: {}", e.file, e.line, e.message);
        }
        if !change.added.is_empty() && !force {
            return Err(format!(
                "not written; they add {} error(s) (--force writes them anyway)",
                change.added.len()
            ));
        }
        change.commit().map_err(|e| e.to_string())?;
        Ok(done(r))
    };
    written().unwrap_or_else(|e| {
        eprintln!("plan: {e}");
        ExitCode::FAILURE
    })
}

fn forecast(r: &Ready, until: Date, accounts: bool) -> ExitCode {
    let found = occurrences(&r.plans, &r.ledger.directives, r.today, until);
    let fava = FavaOptions::new(r.ledger.directives.iter().map(|d| &**d));
    let budgets = Budgets::new(
        r.ledger.directives.iter().map(|d| &**d),
        fava.fiscal_year_end,
    );
    let f = adzuki_plan::forecast(&r.ledger, &budgets, &found, r.today, until);
    if r.json {
        let all: Vec<String> = (f.points.iter())
            .map(|p| {
                let each: Vec<String> = (p.accounts.iter())
                    .map(|((a, c), n)| format!("[{},{},{}]", js(a), js(&n.to_string()), js(c)))
                    .collect();
                format!(
                    "{{\"date\":{},\"total\":{},\"budgeted\":{},\"accounts\":[{}]}}",
                    js(&p.date.to_string()),
                    sums_json(&p.total),
                    sums_json(&p.budgeted),
                    each.join(",")
                )
            })
            .collect();
        println!("[{}]", all.join(","));
        return done(r);
    }
    let mut rows = vec![
        ["day", "", "balance", "budgeted", "left"]
            .map(str::to_owned)
            .to_vec(),
    ];
    for p in &f.points {
        for (i, (c, n)) in p.total.iter().enumerate() {
            let b = p.budgeted.iter().find(|(x, _)| x == c).map(|(_, b)| *b);
            rows.push(vec![
                if i == 0 {
                    p.date.to_string()
                } else {
                    String::new()
                },
                c.clone(),
                n.to_string(),
                b.map(|b| b.to_string()).unwrap_or_default(),
                b.map_or(*n, |b| *n - b).to_string(),
            ]);
        }
        if accounts {
            for ((a, c), n) in &p.accounts {
                rows.push(vec![format!("  {a}"), c.clone(), n.to_string()]);
            }
        }
    }
    table(&rows, &[2, 3, 4]);
    done(r)
}

fn goals(r: &Ready) -> ExitCode {
    let last = r.plans.goals.iter().map(|g| g.by).max().unwrap_or(r.today);
    let found = occurrences(&r.plans, &r.ledger.directives, r.today, last.max(r.today));
    let all = adzuki_plan::goals(&r.plans, &r.ledger, &found, r.today);
    if r.json {
        let all: Vec<String> = (all.iter())
            .map(|g| {
                format!(
                    "{{\"name\":{},\"account\":{},\"target\":{},\"currency\":{},\"by\":{},\"start\":{},\"now\":{},\"expected\":{},\"percent\":{},\"monthly\":{}}}",
                    js(&g.goal.name),
                    js(&g.goal.account),
                    js(&g.goal.number.to_string()),
                    js(&g.goal.currency),
                    js(&g.goal.by.to_string()),
                    js(&g.start.to_string()),
                    js(&g.now.to_string()),
                    js(&g.expected.to_string()),
                    g.percent(),
                    g.monthly.map_or_else(|| "null".to_owned(), |n| js(&n.to_string()))
                )
            })
            .collect();
        println!("[{}]", all.join(","));
        return done(r);
    }
    let rows: Vec<Vec<String>> = (all.iter())
        .map(|g| {
            let c = &g.goal.currency;
            let word = if g.reached() {
                "reached"
            } else if g.goal.by <= r.today {
                "missed"
            } else if g.on_track() {
                "on track"
            } else {
                "short"
            };
            vec![
                g.goal.name.clone(),
                format!("{}%", g.percent()),
                format!("{} of {} {c}", g.now, g.goal.number),
                format!("by {}", g.goal.by),
                word.to_owned(),
                g.monthly
                    .map(|n| format!("{n} {c} a month"))
                    .unwrap_or_default(),
            ]
        })
        .collect();
    table(&rows, &[1]);
    done(r)
}

fn suggest(r: &Ready) -> ExitCode {
    let found = occurrences(&r.plans, &r.ledger.directives, r.today, r.today);
    let all = adzuki_plan::suggest(&r.plans, &r.ledger.directives, &found, r.today);
    if r.json {
        let all: Vec<String> = (all.iter())
            .map(|s| {
                format!(
                    "{{\"name\":{},\"seen\":{},\"last\":{},\"directive\":{}}}",
                    js(&s.name),
                    s.seen,
                    js(&s.last.to_string()),
                    js(&s.directive())
                )
            })
            .collect();
        println!("[{}]", all.join(","));
        return done(r);
    }
    for s in &all {
        println!(
            "; {} times, the last on {}\n{}",
            s.seen,
            s.last,
            s.directive()
        );
    }
    done(r)
}
