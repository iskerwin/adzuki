//! What the terminal shows of the oracle's own ledgers: the figures Rava's pages have, each one whole.

use std::path::PathBuf;

use adzuki_core::Date;
use adzuki_diag::Lang;
use adzuki_rava::Rava;
use adzuki_tui::app::{App, Shown};
use adzuki_tui::draw;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent};

const PAGES: [&str; 5] = [
    "income-statement",
    "balance-sheet",
    "trial-balance",
    "journal",
    "holdings",
];

fn ledgers() -> Vec<PathBuf> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../oracle/ledgers");
    let all = std::fs::read_dir(dir).unwrap().map(|f| f.unwrap().path());
    let mut all: Vec<_> = all.filter(|p| p.extension().is_some()).collect();
    all.sort();
    assert!(all.len() > 10);
    all
}

fn rava(path: &std::path::Path) -> Rava {
    let path = path.canonicalize().unwrap();
    Rava::new(&[path.to_str().unwrap().to_owned()], None, today)
}

fn today() -> Date {
    Date::new(2026, 6, 15).unwrap()
}

/// What each account's row says in a page's HTML: its amounts, as they are written there.
fn html_rows(html: &str) -> Vec<(String, Vec<String>)> {
    let html = html.split("id=\"others\"").next().unwrap();
    let rows = html.split("<tr class=\"d").skip(1).filter_map(|r| {
        let r = r.split("</tr>").next()?;
        let account = r.split("data-account=\"").nth(1)?.split('"').next()?;
        let own = if r.split('>').next()?.contains("data-own") {
            "/"
        } else {
            ""
        };
        let amounts = r.split("data-n=\"").skip(1).filter_map(|a| {
            let text = a.split_once('>')?.1.split(['<']).next()?;
            Some(text.trim().to_owned())
        });
        let mut amounts: Vec<String> = amounts.collect();
        amounts.sort();
        Some((format!("{account}{own}"), amounts))
    });
    rows.collect()
}

#[test]
fn a_sheet_has_the_pages_rows() {
    let mut rows = 0;
    for l in ledgers() {
        let r = rava(&l);
        for page in &PAGES[..3] {
            for q in [
                "",
                "?time=2025",
                "?conversion=at_value",
                "?conversion=units&time=2024",
            ] {
                let at = format!("/{page}/{q}");
                let html = String::from_utf8(r.respond(&at, "").body).unwrap();
                let sheet = r.sheet(0, &at, Lang::En).unwrap();
                let main = sheet.blocks.iter().filter(|b| !b.total.is_empty());
                let ours: Vec<(String, Vec<String>)> = main
                    .flat_map(|b| &b.rows)
                    .map(|l| {
                        let cells = l.cells[1..].iter().filter(|c| !c.is_empty()).cloned();
                        let mut cells: Vec<String> = cells.collect();
                        cells.sort();
                        (l.key.clone(), cells)
                    })
                    .collect();
                assert_eq!(ours, html_rows(&html), "{} {at}", l.display());
                rows += ours.len();
            }
        }
    }
    assert!(rows > 200, "{rows}");
}

fn screen(app: &mut App, w: u16, h: u16) -> Vec<String> {
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    t.draw(|f| draw::draw(app, f)).unwrap();
    let b = t.backend().buffer();
    let line = |y| {
        let mut out = String::new();
        let mut skip = 0;
        for x in 0..w {
            let s = b[(x, y)].symbol();
            if skip == 0 {
                out.push_str(s);
                skip = unicode_width::UnicodeWidthStr::width(s).max(1);
            }
            skip -= 1;
        }
        out.trim_end().to_owned()
    };
    (0..h).map(line).collect()
}

fn press(app: &mut App, k: KeyCode) {
    app.key(KeyEvent::from(k));
}

/// At any width a number is there whole or not there, and a row that leaves one out says it when it is opened.
#[test]
fn numbers_are_never_cut() {
    std::thread::scope(|s| {
        for w in [24, 40, 60, 80, 130] {
            s.spawn(move || whole_at(w));
        }
    });
}

fn whole_at(w: u16) {
    for l in ledgers() {
        {
            let mut app = App::new(rava(&l), Lang::Zh, today(), (w, 2000));
            for n in '1'..='5' {
                press(&mut app, KeyCode::Char(n));
                let width = usize::from(w);
                for _ in 0..400 {
                    let last = app.view().rows(width).len();
                    press(&mut app, KeyCode::Right);
                    press(&mut app, KeyCode::Down);
                    if app.view().pos + 1 >= last && app.view().rows(width).len() == last {
                        break;
                    }
                }
                press(&mut app, KeyCode::Home);
                let shown = app.view().shown(width);
                if shown.is_empty() {
                    continue;
                }
                let lines = screen(&mut app, w, 2000);
                let from = 2000 - 2 - draw::room(&app);
                for (i, s) in shown.iter().enumerate().take(draw::room(&app)) {
                    let Shown::Row(b, r) = *s else { continue };
                    let block = &app.view().sheet.blocks[b];
                    let more = draw::more(block, r, width);
                    let line = &block.rows[r];
                    for (h, c) in block.heads.iter().zip(&line.cells) {
                        if !h.number || c.is_empty() || line.parent {
                            continue;
                        }
                        for amount in c.split("  ") {
                            let there = lines[from + i].contains(amount);
                            let opened = more.iter().any(|(_, n)| n == amount);
                            assert!(
                                there || opened,
                                "{} {w}: {amount}\n{}",
                                l.display(),
                                lines[from + i]
                            );
                        }
                    }
                    let whole: Vec<&str> = line
                        .cells
                        .iter()
                        .flat_map(|c| c.split_whitespace())
                        .collect();
                    let numbers = lines[from + i].split_whitespace().rev();
                    let numbers = numbers.take_while(|t| {
                        t.starts_with(|c: char| c.is_ascii_digit() || "−-".contains(c))
                    });
                    // a text cut just after a number ends with the mark
                    for t in numbers.map(|t| t.trim_end_matches('…')) {
                        assert!(
                            whole.contains(&t),
                            "{} {w}: {t}\n{}",
                            l.display(),
                            lines[from + i]
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn small_windows_dont_break_it() {
    for l in ledgers().iter().take(4) {
        for (w, h) in [(1, 1), (7, 3), (8, 3), (12, 5), (20, 8), (300, 4)] {
            let mut app = App::new(rava(l), Lang::En, today(), (w, h));
            for k in "1j2\x1b4 7nabc".chars() {
                press(
                    &mut app,
                    if k == '\x1b' {
                        KeyCode::Esc
                    } else {
                        KeyCode::Char(k)
                    },
                );
                screen(&mut app, w, h);
            }
        }
    }
}

#[test]
fn chinese_names_line_up() {
    let dir = std::env::temp_dir().join(format!("adzuki-tui-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("main.beancount");
    let text = "option \"operating_currency\" \"CNY\"\n\
        2026-01-01 open Assets:C现金\n2026-01-01 open Expenses:D餐饮\n2026-01-01 open Expenses:Transport\n\
        2026-02-01 * \"小店\" \"午饭\"\n  Expenses:D餐饮  1,025.50 CNY\n  Assets:C现金\n\
        2026-02-02 * \"Tram\"\n  Expenses:Transport  3 CNY\n  Assets:C现金\n";
    std::fs::write(&file, text).unwrap();
    let mut app = App::new(rava(&file), Lang::Zh, today(), (40, 20));
    let lines = screen(&mut app, 40, 20);
    let ends: Vec<usize> = (lines.iter())
        .filter(|l| l.contains("餐饮") || l.contains("Transport"))
        .map(|l| unicode_width::UnicodeWidthStr::width(&**l))
        .collect();
    assert_eq!(ends, [40, 40], "{lines:#?}");
    // Enter goes to the account, Esc back to the same row
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.view().sheet.heading, "Transport");
    press(&mut app, KeyCode::Esc);
    assert_eq!(app.view().pos, 1);
    std::fs::remove_dir_all(dir).unwrap();
}
