//! The pages that list what the ledger has: prices, events, documents, statistics, options and errors.

use std::collections::{BTreeMap, BTreeSet};

use adzuki_core::Date;
use adzuki_core::data::{Kind, MetaValue};
use adzuki_core::path;
use adzuki_diag::{Lang, diagnose};
use adzuki_report::Filtered;
use adzuki_report::stats::{Standing, account_states, counts};
use adzuki_syntax::options::OptValue;
use askama::Template;

use crate::Response;
use crate::book::Book;
use crate::forms::editor_href;
use crate::grid::{Cell, Grid, Line, head};
use crate::journal::{Text, value};
use crate::money::brief;
use crate::page::{Ask, Asked, Rows, Shell, html};
use crate::shared::Shown;
use crate::sheet::{self, Block, Sheet};
use crate::url;
use crate::words::Words;

fn line(name: &str, cells: Vec<Cell>) -> Line {
    Line {
        name: name.to_owned(),
        cells,
    }
}

#[derive(Template)]
#[template(path = "prices.html")]
struct Prices<'a> {
    w: &'a Words,
    shell: Shell<'a>,
    /// The pair charted, and its prices by day.
    chosen: Option<Pair>,
    grid: Option<Grid>,
    /// What a price can be given for: the commodity, its currency, the last price and its day.
    update: Vec<(String, String, String, String)>,
    today: Date,
    /// Whether prices can be asked for.
    quotes: bool,
}

struct Pair {
    base: String,
    quote: String,
    /// The day, the price exactly, and as shown.
    points: Vec<(String, String, String)>,
}

pub fn prices(
    book: &Book,
    w: &Words,
    shell: Shell,
    status: u16,
    f: Option<&Filtered>,
    ask: &Ask,
    quotes: bool,
) -> Response {
    let mut page = Prices {
        w,
        shell,
        chosen: None,
        grid: None,
        update: Vec::new(),
        today: ask.today,
        quotes,
    };
    if let Some(f) = f {
        let all = crate::accounts::pairs(book).into_iter();
        let all = all.map(|p| {
            let last = p.last.map(|(d, n)| (brief(n), d.to_string()));
            let (last, day) = last.unwrap_or_default();
            (p.base, p.quote, last, day)
        });
        page.update = all.collect();
        let within = |d: Date| f.range.is_none_or(|r| r.begin <= d && d < r.end);
        let pairs: Vec<_> = f
            .prices
            .pairs(&book.operating_currencies)
            .into_iter()
            .filter_map(|(base, quote)| {
                let all = f.prices.all(base, quote).iter();
                let points: Vec<_> = all.filter(|(d, _)| within(*d)).collect();
                (!points.is_empty()).then_some((base, quote, points))
            })
            .collect();
        let name = |base: &str, quote: &str| format!("{base}/{quote}");
        let chosen = pairs.iter().find(|(b, q, _)| name(b, q) == ask.pair);
        page.chosen = chosen.or(pairs.first()).map(|(b, q, points)| Pair {
            base: (*b).to_owned(),
            quote: (*q).to_owned(),
            points: points
                .iter()
                .map(|(d, n)| (d.to_string(), n.to_string(), brief(*n)))
                .collect(),
        });
        let rows = pairs.iter().map(|(b, q, points)| {
            let (day, last) = points[points.len() - 1];
            let pair = name(b, q);
            let href = ask.link("/prices/", &[("pair", &pair)]);
            line(
                &pair,
                vec![
                    Cell::link(format!("{b} / {q}"), Some(href)),
                    Cell::number(last, brief(*last)),
                    Cell::text(day.to_string()),
                    Cell::number(points.len(), points.len().to_string()),
                ],
            )
        });
        page.grid = (!pairs.is_empty()).then(|| Grid {
            class: "pairs",
            columns: vec![
                head("pair", w.commodity, false),
                head("price", w.price, true),
                head("date", w.date, false),
                head("count", w.count, true),
            ],
            rows: rows.collect(),
        });
    }
    html(status, &page)
}

#[derive(Template)]
#[template(path = "events.html")]
struct Events<'a> {
    w: &'a Words,
    shell: Shell<'a>,
    kinds: Vec<(String, Grid)>,
}

pub fn events(w: &Words, shell: Shell, status: u16, f: Option<&Filtered>) -> Response {
    let mut kinds: BTreeMap<&str, Vec<Line>> = BTreeMap::new();
    for d in f.iter().flat_map(|f| f.entries.iter().rev()) {
        if let Kind::Event { kind, description } = &d.kind {
            let day = d.date.to_string();
            let cells = vec![Cell::text(&*day), Cell::text(description)];
            kinds.entry(kind).or_default().push(line(&day, cells));
        }
    }
    let grid = |rows| Grid {
        class: "events",
        columns: vec![
            head("date", w.date, false),
            head("description", w.description, false),
        ],
        rows,
    };
    let kinds = kinds.into_iter().map(|(k, v)| (k.to_owned(), grid(v)));
    let kinds = kinds.collect();
    html(status, &Events { w, shell, kinds })
}

#[derive(Template)]
#[template(path = "tables.html")]
struct Tables<'a> {
    w: &'a Words,
    shell: Shell<'a>,
    /// Each with its title; one without a title is the whole page.
    grids: Vec<(String, Grid)>,
    /// To choose from, on the options page: each with its name, and whether it is the one.
    languages: Vec<(&'static str, &'a str, bool)>,
    settings: Option<Shown>,
    /// What there is instead of tables.
    nothing: &'a str,
    /// `balance` directives to copy.
    to_check: String,
    activity: Activity,
}

#[derive(Default)]
struct Activity {
    days: BTreeMap<String, (usize, String)>,
    accounts: BTreeMap<String, Usage>,
    payees: usize,
}

#[derive(Default)]
struct Usage {
    title: String,
    months: BTreeMap<String, usize>,
    last: String,
    count: usize,
}

fn activity(book: &Book, f: &Filtered, ask: &Ask) -> Activity {
    let [assets, liabilities, ..] = book.ledger.options.root_names();
    let mut activity = Activity::default();
    let mut names = BTreeSet::new();
    for d in &f.entries {
        let Kind::Transaction {
            payee, postings, ..
        } = &d.kind
        else {
            continue;
        };
        if crate::journal::SUMS.contains(&&*d.meta.file)
            || f.range.is_some_and(|r| d.date < r.begin || d.date >= r.end)
        {
            continue;
        }
        let day = d.date.to_string();
        activity
            .days
            .entry(day.clone())
            .or_insert_with(|| (0, ask.link_at(crate::page::JOURNAL, &day, &ask.filter, &[])))
            .0 += 1;
        if let Some(p) = payee.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
            names.insert(p);
        }
        // Count a split transaction once per distinct account.
        let mut seen = BTreeSet::new();
        for p in postings {
            let root = p.account.split(':').next().unwrap_or_default();
            if (root != assets && root != liabilities) || !seen.insert(&p.account) {
                continue;
            }
            let usage = activity
                .accounts
                .entry(p.account.to_string())
                .or_insert_with(|| Usage {
                    title: crate::accounts::title(book, &p.account),
                    ..Usage::default()
                });
            usage.count += 1;
            usage.last.clone_from(&day);
            *usage
                .months
                .entry(format!("{:04}-{:02}", d.date.year, d.date.month))
                .or_default() += 1;
        }
    }
    activity.payees = names.len();
    activity
}

pub fn document_href(base: &str, filename: &str) -> String {
    format!("{base}/document/{}", url::query(&[("name", filename)]))
}

pub fn statistics(
    book: &Book,
    w: &Words,
    shell: Shell,
    status: u16,
    seen: Option<(&Filtered, &Asked)>,
    today: Date,
) -> Response {
    let mut page = Tables {
        w,
        shell,
        grids: Vec::new(),
        languages: Vec::new(),
        settings: None,
        nothing: w.nothing,
        to_check: String::new(),
        activity: Activity::default(),
    };
    if let Some((f, asked)) = seen {
        let rows = Rows::plain(book, w, asked.ask);
        let [assets, liabilities, ..] = book.ledger.options.root_names();
        let tree = f.tree();
        page.activity = activity(book, f, asked.ask);
        let states = account_states(&book.ledger, today);
        page.to_check = states
            .iter()
            .filter_map(|s| s.to_check.as_deref())
            .collect();
        let standing = states.iter().any(|s| s.standing.is_some());
        let accounts = states
            .iter()
            .filter(|s| s.account.starts_with(assets) || s.account.starts_with(liabilities))
            .filter_map(|s| {
                let last = s.last?.to_string();
                let (word, tone) = match s.standing {
                    Some(Standing::Passed) => (w.passed, "good"),
                    Some(Standing::Failed) => (w.failed, "bad"),
                    Some(Standing::Unchecked) => (w.unchecked, ""),
                    None => ("", ""),
                };
                let units = tree.units(&s.account);
                let mut cells = vec![
                    Cell::link(&*s.account, rows.href(&s.account)),
                    Cell::text(last),
                    Cell {
                        amounts: units.iter().map(|(c, n)| rows.named(*n, c)).collect(),
                        ..Cell::default()
                    },
                ];
                if standing {
                    let state = Cell {
                        tone,
                        ..Cell::text(word)
                    };
                    cells.insert(2, state);
                }
                Some(line(&s.account, cells))
            })
            .collect();
        let mut columns = vec![
            head("account", w.account, false),
            head("last", w.last_entry, false),
            head("balance", w.balance, true),
        ];
        if standing {
            columns.insert(2, head("standing", w.standing, false));
        }
        let accounts = Grid {
            class: "accounts",
            columns,
            rows: accounts,
        };
        let mut types: Vec<_> = counts(f).into_iter().filter(|(_, n)| *n > 0).collect();
        types.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
        let total: usize = types.iter().map(|(_, n)| n).sum();
        let count = |key: &str, name: &str, n: usize| {
            line(key, vec![Cell::text(name), Cell::number(n, n.to_string())])
        };
        let mut lines: Vec<Line> = types.iter().map(|(t, n)| count(t, w.kind(t), *n)).collect();
        lines.push(count("total", w.total, total));
        let types = Grid {
            class: "types",
            columns: vec![
                head("type", w.kind_name, false),
                head("count", w.count, true),
            ],
            rows: lines,
        };
        page.grids = vec![
            (w.accounts.to_owned(), accounts),
            (w.entries_by_type.to_owned(), types),
        ];
        page.grids.retain(|(_, g)| !g.rows.is_empty());
    }
    html(status, &page)
}

fn written(v: &OptValue) -> String {
    match v {
        OptValue::Null => "None".to_owned(),
        OptValue::Bool(b) => if *b { "True" } else { "False" }.to_owned(),
        OptValue::Int(n) => n.to_string(),
        OptValue::Str(s) => s.clone(),
        OptValue::Decimal(d) => d.to_string(),
        OptValue::Booking(b) => format!("{b:?}").to_uppercase(),
        OptValue::Plugin(name, config) => match config {
            Some(c) => format!("{name} ({c})"),
            None => name.clone(),
        },
        OptValue::List(v) => v.iter().map(written).collect::<Vec<_>>().join(", "),
        OptValue::Dict(v) => {
            let all: Vec<String> = v.iter().map(|(k, n)| format!("{k}: {n}")).collect();
            all.join(", ")
        }
        OptValue::Set(v) => v.join(", "),
    }
}

pub fn options(
    book: &Book,
    w: &Words,
    shell: Shell,
    chosen: Option<Lang>,
    today: Date,
) -> Response {
    let grid = |rows: Vec<(String, String)>| Grid {
        class: "options",
        columns: vec![head("name", w.name, false), head("value", w.value, false)],
        rows: rows
            .into_iter()
            .map(|(k, v)| line(&k, vec![Cell::text(&*k), Cell::text(v)]))
            .collect(),
    };
    let said = book.ledger.directives.iter().filter_map(|d| {
        let Kind::Custom {
            kind,
            values: Some(v),
        } = &d.kind
        else {
            return None;
        };
        let name = match v.first() {
            Some((MetaValue::Str(s), _)) if kind == "fava-option" => s.clone(),
            _ => return None,
        };
        Some((name, v.get(1).map_or(String::new(), |(x, _)| value(x))))
    });
    let fava = grid(said.collect());
    // Beancount's own mark for its cache, which adzuki has not
    let ours = book
        .ledger
        .options
        .iter()
        .filter(|(k, _)| *k != "input_hash");
    let file = |k| book.ledger.files.first().filter(|_| k == "filename");
    let ours = ours.map(|(k, v)| {
        (
            k.to_owned(),
            file(k).map_or_else(|| written(v), |f| f.path.clone()),
        )
    });
    let ours = grid(ours.collect());
    let mut grids = vec![(w.ledger_options.to_owned(), ours)];
    if !fava.rows.is_empty() {
        grids.insert(0, (w.fava_options.to_owned(), fava));
    }
    let page = Tables {
        w,
        shell,
        grids,
        languages: vec![
            ("auto", w.automatic, chosen.is_none()),
            ("zh", "中文", chosen == Some(Lang::Zh)),
            ("en", "English", chosen == Some(Lang::En)),
        ],
        settings: Some(Shown::read(book, w, today)),
        nothing: "",
        to_check: String::new(),
        activity: Activity::default(),
    };
    html(200, &page)
}

/// The errors, as `adzuki check` says them, with the accounts they name leading to their pages.
pub fn errors(book: &Book, w: &Words, shell: Shell, ask: &Ask, lang: Lang) -> Response {
    let rows = Rows::plain(book, w, ask);
    let base = book
        .ledger
        .files
        .first()
        .map_or("", |f| path::dirname(&f.path));
    let lines = diagnose(&book.ledger).into_iter().map(|d| {
        let file = &d.error.file;
        let place = if file.starts_with('<') {
            String::new()
        } else {
            format!("{}:{}", path::relative(file, base), d.error.line)
        };
        let mut said = Cell {
            text: linked(&rows, d.message.get(lang)),
            ..Cell::default()
        };
        for f in &d.fixes {
            said.text.push(Text {
                text: format!(" {}{}", w.fix, f.title.get(lang)),
                href: None,
            });
        }
        line(
            &d.error.message,
            vec![
                if place.is_empty() {
                    Cell::text(place)
                } else {
                    Cell::link(place, Some(editor_href(book, ask, file, d.error.line)))
                },
                said,
                Cell::text(d.code),
            ],
        )
    });
    let grid = Grid {
        class: "errors-list",
        columns: vec![
            head("place", w.place, false),
            head("message", w.error, false),
            head("code", w.code, false),
        ],
        rows: lines.collect(),
    };
    let grids = if grid.rows.is_empty() {
        Vec::new()
    } else {
        vec![(String::new(), grid)]
    };
    let page = Tables {
        w,
        shell,
        grids,
        languages: Vec::new(),
        settings: None,
        nothing: w.no_errors,
        to_check: String::new(),
        activity: Activity::default(),
    };
    sheet::give(200, &page, &page.shell, || {
        let mut blocks: Vec<Block> = (page.grids.iter())
            .map(|(_, g)| sheet::of_grid(g, ""))
            .collect();
        let rows = blocks.iter_mut().flat_map(|b| &mut b.rows);
        for (l, d) in rows.zip(diagnose(&book.ledger)) {
            let line = usize::try_from(d.error.line).unwrap_or(1);
            l.at = Some((d.error.file.clone(), line)).filter(|(f, _)| !f.starts_with('<'));
        }
        Sheet {
            blocks,
            ..Sheet::default()
        }
    })
}

fn linked(rows: &Rows, message: &str) -> Vec<Text> {
    let mut out: Vec<Text> = Vec::new();
    let plain = |s: &str| Text {
        text: s.to_owned(),
        href: None,
    };
    let known: &BTreeSet<String> = &rows.book.accounts;
    let ends = |c: char| !(c.is_alphanumeric() || c == ':' || c == '-');
    for part in message.split_inclusive(ends) {
        let word = part.trim_end_matches(ends);
        if word.contains(':') && known.contains(word) {
            out.push(Text {
                text: word.to_owned(),
                href: rows.href(word),
            });
            out.push(plain(&part[word.len()..]));
        } else if let Some(last) = out.last_mut().filter(|t| t.href.is_none()) {
            last.text.push_str(part);
        } else {
            out.push(plain(part));
        }
    }
    out
}
