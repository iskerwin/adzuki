//! The pages that list what the ledger has: prices, events, documents, statistics, options and errors.

use std::collections::{BTreeMap, BTreeSet};

use adzuki_core::Date;
use adzuki_core::data::{Kind, MetaValue};
use adzuki_core::path;
use adzuki_diag::{Lang, diagnose};
use adzuki_report::Filtered;
use adzuki_report::stats::Standing;
use adzuki_syntax::options::OptValue;
use adzuki_view::lists as view;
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
        let all = view::pairs(&book.ledger, &book.facts).into_iter();
        let all = all.map(|p| {
            let last = p.last.map(|(d, n)| (brief(n), d.to_string()));
            let (last, day) = last.unwrap_or_default();
            (p.base, p.quote, last, day)
        });
        page.update = all.collect();
        let pairs = view::prices(f, &book.facts);
        let name = |base: &str, quote: &str| format!("{base}/{quote}");
        let chosen = pairs.iter().find(|p| name(&p.base, &p.quote) == ask.pair);
        page.chosen = chosen.or(pairs.first()).map(|p| Pair {
            base: p.base.clone(),
            quote: p.quote.clone(),
            points: (p.points)
                .iter()
                .map(|(d, n)| (d.to_string(), n.to_string(), brief(*n)))
                .collect(),
        });
        let rows = pairs.iter().map(
            |view::Priced {
                 base: b,
                 quote: q,
                 points,
             }| {
                let (day, last) = points[points.len() - 1];
                let pair = name(b, q);
                let href = ask.link("/prices/", &[("pair", &pair)]);
                line(
                    &pair,
                    vec![
                        Cell::link(format!("{b} / {q}"), Some(href)),
                        Cell::number(last, brief(last)),
                        Cell::text(day.to_string()),
                        Cell::number(points.len(), points.len().to_string()),
                    ],
                )
            },
        );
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
    let grid = |rows| Grid {
        class: "events",
        columns: vec![
            head("date", w.date, false),
            head("description", w.description, false),
        ],
        rows,
    };
    let one = |(date, said): (Date, &str)| {
        let day = date.to_string();
        line(&day, vec![Cell::text(&*day), Cell::text(said)])
    };
    let kinds = f.map(view::events).unwrap_or_default().into_iter();
    let kinds = kinds.map(|(k, v)| (k.to_owned(), grid(v.into_iter().map(one).collect())));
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
    days: Vec<(String, (usize, String))>,
    accounts: Vec<(String, Usage)>,
    payees: usize,
}

#[derive(Default)]
struct Usage {
    title: String,
    months: BTreeMap<String, usize>,
    last: String,
    count: usize,
}

fn activity(a: view::Activity, ask: &Ask) -> Activity {
    let day = |(d, n): (Date, usize)| {
        let d = d.to_string();
        let href = ask.link_at(crate::page::JOURNAL, &d, &ask.filter, &[]);
        (d, (n, href))
    };
    let usage = |(account, u): (String, view::Usage)| {
        let u = Usage {
            title: u.title,
            months: u.months,
            last: u.last.map_or_else(String::new, |d| d.to_string()),
            count: u.count,
        };
        (account, u)
    };
    Activity {
        days: a.days.into_iter().map(day).collect(),
        accounts: a.accounts.into_iter().map(usage).collect(),
        payees: a.payees,
    }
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
        let all = view::statistics(f, today);
        page.activity = activity(all.activity, asked.ask);
        page.to_check = all.to_check;
        let standing = all.watched;
        let accounts = (all.accounts.iter())
            .map(|s| {
                let last = s.last.to_string();
                let (word, tone) = match s.standing {
                    Some(Standing::Passed) => (w.passed, "good"),
                    Some(Standing::Failed) => (w.failed, "bad"),
                    Some(Standing::Unchecked) => (w.unchecked, ""),
                    None => ("", ""),
                };
                let mut cells = vec![
                    Cell::link(&*s.account, rows.href(&s.account)),
                    Cell::text(last),
                    Cell {
                        amounts: s.units.iter().map(|(c, n)| rows.named(*n, c)).collect(),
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
                line(&s.account, cells)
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
        let types = all.types;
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
