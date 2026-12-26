//! The screen, from what the app holds: nothing is kept here.

use adzuki_rava::sheet::{Block, Figure};
use ratatui::Frame;
use ratatui::layout::Position;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::app::{Act, App, Ask, Form, HEAD, Mode, Review, Shown};

const DIM: Style = Style::new().add_modifier(Modifier::DIM);
const BOLD: Style = Style::new().add_modifier(Modifier::BOLD);
const CHOSEN: Style = Style::new().add_modifier(Modifier::REVERSED);
/// Between two columns.
const GAP: usize = 2;
/// What the column that gives way keeps.
const LEAST: usize = 12;

/// The terminal's own red, unless it wants no colors.
fn red() -> Style {
    let none = std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty());
    if none {
        BOLD
    } else {
        Style::new().fg(Color::Red)
    }
}

/// The start of `s` that fits, with a mark if that isn't all.
fn cut(s: &str, width: usize) -> String {
    if s.width() <= width {
        return s.to_owned();
    }
    let (mut out, mut used) = (String::new(), 0);
    for c in s.chars() {
        let w = c.width().unwrap_or(0);
        if used + w + 1 > width {
            break;
        }
        used += w;
        out.push(c);
    }
    // half a number would be another one
    let from = out.rfind(' ').map_or(0, |i| i + 1);
    let inside = s[out.len()..].starts_with(|c: char| c != ' ');
    let number = |c: char| c.is_ascii_digit() || "+-−".contains(c);
    if inside && from > 0 && out[from..].starts_with(number) {
        out.truncate(from);
    }
    if width > 0 {
        out.push('…');
    }
    out
}

fn left(s: &str, width: usize) -> String {
    let s = cut(s, width);
    let pad = width.saturating_sub(s.width());
    s + &" ".repeat(pad)
}

fn right(s: &str, width: usize) -> String {
    format!("{}{s}", " ".repeat(width.saturating_sub(s.width())))
}

/// Numbers that fit whole, and how many don't: one is never cut, as what is left would be another number.
fn whole(s: &str, width: usize) -> String {
    if s.width() <= width {
        return s.to_owned();
    }
    let all: Vec<&str> = s.split("  ").collect();
    for n in (1..all.len()).rev() {
        let some = format!("{}  +{}", all[..n].join("  "), all.len() - n);
        if some.width() <= width {
            return some;
        }
    }
    cut("…", width)
}

/// Whether the names of a block's columns need a line: a single currency stands in the title.
pub fn has_heads(b: &Block) -> bool {
    let numbers = b.heads.iter().filter(|h| h.number).count();
    b.heads.iter().any(|h| !h.name.is_empty()) && (b.total.is_empty() || numbers > 1)
}

/// Whether a block's title stands before the names of its columns, over the rows' names.
pub fn heads_title(b: &Block) -> bool {
    has_heads(b) && b.total.is_empty() && b.heads[0].name.is_empty()
}

/// How wide each column is; none for one there is no room for.
pub fn widths(b: &Block, width: usize) -> Vec<Option<usize>> {
    let most = (width / 3).max(24);
    let mut out: Vec<Option<usize>> = (b.heads.iter().enumerate())
        .map(|(i, h)| {
            let cells = b.rows.iter().filter_map(|r| r.cells.get(i));
            let cells = cells.chain(b.total.get(i)).map(|c| c.width());
            let name = if has_heads(b) { h.name.width() } else { 0 };
            let w = cells.max().unwrap_or(0).max(name);
            Some(if h.wide { w } else { w.min(most) })
        })
        .collect();
    let Some(wide) = b.heads.iter().position(|h| h.wide) else {
        return out;
    };
    let deepest = b.rows.iter().map(|r| r.depth * 2 + 2).max().unwrap_or(0);
    let wants = out[wide].unwrap_or(0) + deepest;
    loop {
        let shown = out.iter().flatten().count();
        let others: usize = (out.iter().enumerate())
            .filter(|(i, _)| *i != wide)
            .filter_map(|(_, w)| *w)
            .sum();
        let room = width.saturating_sub(others + shown.saturating_sub(1) * GAP);
        if room >= LEAST.min(wants) || shown <= 2 {
            out[wide] = Some(room);
            return out;
        }
        // a text goes before a number, the last before the first
        let gives = |number: bool| {
            let found = (0..out.len())
                .rev()
                .filter(|i| *i != wide && out[*i].is_some());
            found.into_iter().find(|i| b.heads[*i].number == number)
        };
        let Some(i) = gives(false).filter(|i| *i > 0).or_else(|| gives(true)) else {
            out[wide] = Some(room);
            return out;
        };
        out[i] = None;
    }
}

/// What a row shows when it is opened: the cells there was no room for, then what it has for that.
pub fn more(b: &Block, row: usize, width: usize) -> Vec<(String, String)> {
    let line = &b.rows[row];
    if line.parent {
        return Vec::new();
    }
    let widths = widths(b, width);
    let tree = b.rows.iter().any(|l| l.parent) || !b.total.is_empty();
    let mut out = Vec::new();
    for ((h, w), c) in b.heads.iter().zip(&widths).zip(&line.cells) {
        let lead = if h.wide {
            lead_width(line.depth, tree)
        } else {
            0
        };
        if c.is_empty() || c.width() <= w.unwrap_or(0).saturating_sub(lead) {
            continue;
        }
        if h.number {
            let name = std::iter::once(h.name.clone()).chain(std::iter::repeat(String::new()));
            out.extend(name.zip(c.split("  ").map(str::to_owned)));
        } else {
            out.extend(
                wrap(c, width.saturating_sub(4))
                    .into_iter()
                    .map(|p| (p, String::new())),
            );
        }
    }
    out.extend(line.more.iter().cloned());
    out
}

/// What stands before a row's name: its depth, and in a tree the mark.
fn lead_width(depth: usize, tree: bool) -> usize {
    depth * 2 + if tree { 2 } else { 0 }
}

fn wrap(s: &str, width: usize) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut used = 0;
    for c in s.chars() {
        let w = c.width().unwrap_or(0);
        if used + w > width.max(8) {
            out.push(String::new());
            used = 0;
        }
        used += w;
        out.last_mut().expect("there is one").push(c);
    }
    out
}

fn row(b: &Block, cells: &[String], widths: &[Option<usize>], lead: &str) -> String {
    let mut out = Vec::new();
    for ((h, w), c) in b.heads.iter().zip(widths).zip(cells) {
        let Some(w) = *w else { continue };
        out.push(if h.number {
            right(&whole(c, w), w)
        } else if h.wide {
            left(&format!("{lead}{c}"), w)
        } else {
            left(c, w)
        });
    }
    out.join("  ")
}

/// The lines over the list: the page's name and period, and its figures.
fn top(app: &App) -> Vec<Line<'static>> {
    let (w, v, width) = (app.w, app.view(), app.width());
    let s = &v.sheet;
    let mut out = Vec::new();
    let mut first = Vec::new();
    let above: String = s.above.iter().map(|(n, _)| format!("{n}:")).collect();
    let time = v.at.get("time");
    let mut said = Vec::new();
    if s.timed && !time.is_empty() {
        said.push(if s.before.is_some() {
            format!("‹ {time} ›")
        } else {
            time.to_owned()
        });
    }
    if s.filtered {
        let given = [v.at.get("account"), v.at.get("filter")];
        said.extend(
            given
                .into_iter()
                .filter(|f| !f.is_empty())
                .map(str::to_owned),
        );
    }
    let conversion = v.at.get("conversion");
    let named = s.conversions.iter().find(|(c, _)| c == conversion);
    said.extend(named.map(|(_, n)| n.clone()));
    let said = said.join("   ");
    let room = width
        .saturating_sub(s.heading.width() + if said.is_empty() { 0 } else { said.width() + 3 });
    if room >= above.width() {
        first.push(Span::styled(above, DIM));
    }
    first.push(Span::styled(s.heading.clone(), BOLD));
    if !said.is_empty() {
        first.push(Span::raw(format!("   {said}")));
    }
    out.push(Line::from(first));
    if let Some(p) = &s.problem {
        out.extend(wrap(p, width).into_iter().map(|l| Line::styled(l, red())));
    }
    if !s.unread.is_empty() {
        out.push(Line::styled(w.unread, red()));
        out.extend(s.unread.iter().take(5).map(|f| Line::raw(f.clone())));
    }
    out.extend(figures(&s.figures, s.since.as_deref(), w.since, width));
    out
}

/// The figures in as many lines as they need, each one whole.
fn figures(all: &[Figure], since: Option<&str>, word: &str, width: usize) -> Vec<Line<'static>> {
    let mut out: Vec<(Vec<Span>, usize)> = Vec::new();
    for f in all {
        let mut spans = vec![Span::styled(format!("{} ", f.name), DIM)];
        spans.push(Span::styled(f.amounts.join("  "), BOLD));
        if let (Some(t), false) = (since, f.change.is_empty()) {
            spans.push(Span::styled(
                format!(" ({word} {t} {})", f.change.join("  ")),
                DIM,
            ));
        }
        let size: usize = spans.iter().map(|s| s.content.width()).sum();
        match out.last_mut() {
            Some((line, used)) if *used + 4 + size <= width => {
                line.push(Span::raw("    "));
                line.extend(spans);
                *used += 4 + size;
            }
            _ if size > width => {
                // the change gives way, then each amount has its line
                let name = spans.swap_remove(0);
                out.push((vec![name], width));
                for a in &f.amounts {
                    out.push((vec![Span::styled(format!("  {a}"), BOLD)], width));
                }
            }
            _ => out.push((spans, size)),
        }
    }
    out.into_iter().map(|(l, _)| Line::from(l)).collect()
}

/// How many lines the list has.
pub fn room(app: &App) -> usize {
    // the pages, a line between, one after the figures, and two below
    usize::from(app.size.1)
        .saturating_sub(top(app).len() + 5)
        .max(1)
}

pub fn draw(app: &mut App, frame: &mut Frame) {
    let area = frame.area();
    app.size = (area.width, area.height);
    let (width, height) = (app.width(), usize::from(area.height));
    if height < 3 || width < 8 {
        return;
    }
    let mut lines = vec![tabs(app), Line::raw("")];
    let mut cursor = None;
    match &app.mode {
        Mode::Form(f) => cursor = form(app, f, height, &mut lines),
        Mode::Review(r) => review(app, r, height, &mut lines),
        _ => {
            lines.extend(top(app));
            lines.push(Line::raw(""));
            let room = room(app);
            list(app, room, &mut lines);
        }
    }
    lines.truncate(height - 2);
    lines.resize(height - 2, Line::raw(""));
    lines.push(said(app));
    let (bar, at) = bar(app);
    lines.push(bar);
    if let Some(x) = at {
        cursor = Some((x, height - 1));
    }
    for (y, l) in lines.into_iter().enumerate() {
        let y = u16::try_from(y).unwrap_or(u16::MAX);
        frame.buffer_mut().set_line(0, y, &l, area.width);
    }
    if let Some((x, y)) = cursor {
        // where the terminal's own input window opens too
        let at = |n: usize, most: u16| u16::try_from(n).unwrap_or(most).min(most.saturating_sub(1));
        frame.set_cursor_position(Position::new(at(x, area.width), at(y, area.height)));
    }
}

fn tabs(app: &App) -> Line<'static> {
    let on = app.tab();
    let names = app.w.tabs;
    let errors = app.view().sheet.errors;
    let full: usize = names.iter().map(|n| n.width() + 4).sum();
    let mut out = Vec::new();
    for (i, n) in names.iter().enumerate() {
        let mut name = (*n).to_owned();
        if i + 1 == names.len() && errors > 0 {
            name = format!("{name} {errors}");
        }
        // in a narrow window only this page has its name
        let text = if full <= app.width() || on == Some(i) {
            format!("{} {name}", i + 1)
        } else {
            (i + 1).to_string()
        };
        let style = if on == Some(i) {
            BOLD.add_modifier(Modifier::UNDERLINED)
        } else {
            DIM
        };
        out.push(Span::styled(text, style));
        out.push(Span::raw("  "));
    }
    Line::from(out)
}

fn list(app: &mut App, room: usize, out: &mut Vec<Line<'static>>) {
    let width = app.width();
    let chosen = app.chosen();
    let view = app.trail.last_mut().expect("there is always a page");
    let shown = view.shown(width);
    // the chosen row stays in sight with what it opened, and what is over the first one
    let (at, lines) = view.extent(&shown);
    let long = lines > room && matches!(shown.get(at + 1), Some(Shown::More(..)));
    view.deep = if long { view.deep.min(lines - room) } else { 0 };
    let top = if view.pos == 0 { 0 } else { view.top.min(at) };
    let top = top.max((at + lines).saturating_sub(room)).min(at);
    view.top = if long { at + view.deep } else { top };
    let view = app.view();
    if shown.is_empty() && view.sheet.problem.is_none() && view.sheet.unread.is_empty() {
        let nothing = if view.at.path == "/errors/" {
            app.w.no_errors
        } else {
            app.w.nothing
        };
        let asked = view.at.path != "/query/" || !view.at.get("query_string").is_empty();
        if asked {
            out.push(Line::styled(nothing, DIM));
        }
        return;
    }
    let all: Vec<Vec<Option<usize>>> = view.sheet.blocks.iter().map(|b| widths(b, width)).collect();
    for s in shown.iter().skip(view.top).take(room) {
        out.push(match *s {
            Shown::Blank => Line::raw(""),
            Shown::Heads(b) => {
                let block = &view.sheet.blocks[b];
                let mut names: Vec<String> = block.heads.iter().map(|h| h.name.clone()).collect();
                if heads_title(block) {
                    names[0].clone_from(&block.title);
                }
                Line::styled(row(block, &names, &all[b], ""), DIM)
            }
            Shown::Title(b) => {
                let block = &view.sheet.blocks[b];
                if block.total.is_empty() {
                    Line::styled(cut(&block.title, width), BOLD)
                } else {
                    let mut total = block.total.clone();
                    if !has_heads(block)
                        && let Some(h) = block.heads.iter().find(|h| h.number)
                    {
                        total[0] = format!("{}  {}", total[0], h.name);
                    }
                    Line::styled(row(block, &total, &all[b], ""), BOLD)
                }
            }
            Shown::Row(b, r) => {
                let (block, line) = (&view.sheet.blocks[b], view.line(b, r));
                let tree = block.rows.iter().any(|l| l.parent) || !block.total.is_empty();
                let mark = match (line.parent, view.opened(b, r)) {
                    (true, true) => "▾ ",
                    (true, false) => "▸ ",
                    _ if tree => "  ",
                    _ => "",
                };
                let lead = format!("{}{mark}", "  ".repeat(line.depth));
                let text = row(block, &line.cells, &all[b], &lead);
                let on = Some((b, r)) == chosen;
                Line::styled(left(&text, width), if on { CHOSEN } else { Style::new() })
            }
            Shown::More(b, r, i) => {
                let block = &view.sheet.blocks[b];
                let all = more(block, r, width);
                let numbers = all.iter().map(|(_, n)| n.width()).max().unwrap_or(0);
                let names = all.iter().map(|(n, _)| n.width()).max().unwrap_or(0);
                let (name, number) = &all[i];
                let name_room = width
                    .saturating_sub(4 + GAP + numbers)
                    .min(names.max(LEAST));
                let text = if number.is_empty() {
                    cut(name, width.saturating_sub(4))
                } else {
                    format!("{}  {}", left(name, name_room), right(number, numbers))
                };
                Line::styled(format!("    {text}"), DIM)
            }
        });
    }
}

fn said(app: &App) -> Line<'static> {
    if let Some(s) = &app.said {
        return Line::styled(cut(s, app.width()), BOLD);
    }
    if !matches!(app.mode, Mode::Browse | Mode::Bar(_)) {
        return Line::raw("");
    }
    let (w, v, width) = (app.w, app.view(), app.width());
    let hidden = v
        .sheet
        .blocks
        .iter()
        .map(|b| widths(b, width).iter().filter(|w| w.is_none()).count());
    let hidden = hidden.max().unwrap_or(0);
    let mut parts: Vec<String> = v
        .sheet
        .blocks
        .iter()
        .filter_map(|b| b.place.clone())
        .collect();
    if hidden > 0 {
        parts.push(format!(
            "{hidden} {}{}{}",
            w.columns,
            if w.wider.starts_with('，') { "" } else { " " },
            w.wider
        ));
    }
    Line::styled(cut(&parts.join("   "), width), DIM)
}

/// The last line: the keys, or what is being typed. With where the cursor is.
fn bar(app: &App) -> (Line<'static>, Option<usize>) {
    let width = app.width();
    match &app.mode {
        Mode::Ask(ask, input) => {
            let (name, eg) = match ask {
                Ask::Time => (app.w.time, app.w.eg_time),
                Ask::Filter => (app.w.filter, app.w.eg_filter),
                Ask::Account => (app.w.account, app.w.eg_account),
                Ask::Query => ("BQL", "SELECT account, sum(position) GROUP BY account"),
            };
            let name = format!("{name}: ");
            let (seen, at) = input.seen(width.saturating_sub(name.width() + 1));
            let at = name.width() + at;
            let mut spans = vec![Span::styled(name, BOLD), Span::raw(seen.to_owned())];
            if input.text.is_empty() {
                spans.push(Span::styled(eg, DIM));
            }
            (Line::from(spans), Some(at))
        }
        Mode::Form(_) | Mode::Review(_) => (Line::raw(""), None),
        Mode::Browse | Mode::Bar(_) => {
            let on = match app.mode {
                Mode::Bar(i) => Some(i),
                _ => None,
            };
            let acts = app.acts();
            let size = |(k, n, _): &(&str, &str, Act)| k.width() + n.width() + 3;
            // the one chosen is in sight
            let mut from = 0;
            while on
                .is_some_and(|i| from < i && acts[from..=i].iter().map(size).sum::<usize>() > width)
            {
                from += 1;
            }
            let (mut spans, mut used) = (Vec::new(), 0);
            for (i, a) in acts.iter().enumerate().skip(from) {
                if used + size(a) > width + 2 {
                    break;
                }
                used += size(a);
                let style = if on == Some(i) { CHOSEN } else { DIM };
                spans.push(Span::styled(a.0, if on == Some(i) { CHOSEN } else { BOLD }));
                spans.push(Span::styled(format!(" {}", a.1), style));
                spans.push(Span::raw("  "));
            }
            (Line::from(spans), None)
        }
    }
}

fn form(
    app: &App,
    f: &Form,
    height: usize,
    all: &mut Vec<Line<'static>>,
) -> Option<(usize, usize)> {
    let (w, width) = (app.w, app.width());
    all.push(Line::styled(w.new_entry, BOLD));
    if let Some(p) = &f.problem {
        all.extend(wrap(p, width).into_iter().map(|l| Line::styled(l, red())));
    }
    all.push(Line::raw(""));
    let mut out = Vec::new();
    let names = [w.date, w.payee, w.narration, w.marks];
    let name_width = names.iter().map(|n| n.width()).max().unwrap_or(0) + GAP;
    let mut cursor = None;
    let mut typed = |i: usize, x: usize, room: usize, y: usize| -> String {
        let input = &f.fields[i];
        if i == f.on {
            let (seen, at) = input.seen(room);
            cursor = Some((x + at, y));
            left(seen, room)
        } else {
            left(&input.text, room)
        }
    };
    let field = |i: usize| if i == f.on { Style::new() } else { DIM };
    for (i, n) in names.iter().enumerate() {
        let y = out.len();
        let text = typed(i, name_width, width.saturating_sub(name_width), y);
        out.push(Line::from(vec![
            Span::styled(left(n, name_width), DIM),
            Span::styled(text, if i == f.on { field(i) } else { Style::new() }),
        ]));
    }
    out.push(Line::raw(""));
    let amount = (width / 3).clamp(10, 24);
    let account = width.saturating_sub(amount + GAP).min(60);
    out.push(Line::styled(
        format!("{}  {}", left(w.account, account), w.amount),
        DIM,
    ));
    for i in (HEAD..f.fields.len()).step_by(2) {
        let y = out.len();
        let a = typed(i, 0, account, y);
        let n = typed(i + 1, account + GAP, amount, y);
        out.push(Line::raw(format!("{a}  {n}")));
        if i == f.on {
            for (k, fit) in f.fits.iter().enumerate() {
                let style = if k == f.fit { CHOSEN } else { DIM };
                out.push(Line::styled(cut(&format!("  {fit}"), width), style));
            }
        }
    }
    out.push(Line::raw(""));
    let on = f.on == f.fields.len();
    out.push(Line::styled(
        format!(" {} ", w.review),
        if on { CHOSEN } else { BOLD },
    ));
    // what is being typed stays in sight, with the accounts that fit under it
    let room = height.saturating_sub(all.len() + 2).max(1);
    let at = cursor.map_or(out.len() - 1, |(_, y)| y);
    let end = (at + f.fits.len() + 1).min(out.len());
    let top = end.saturating_sub(room).min(at);
    let over = all.len();
    all.extend(out.into_iter().skip(top).take(room));
    cursor.map(|(x, y)| (x, y - top + over))
}

/// A key's name as a title or a button.
fn title(s: &str) -> String {
    let mut c = s.chars();
    let first = c.next().map(|c| c.to_uppercase().to_string());
    first.unwrap_or_default() + c.as_str()
}

fn review(app: &App, r: &Review, height: usize, out: &mut Vec<Line<'static>>) {
    let (w, width) = (app.w, app.width());
    let mut spans = Vec::new();
    for (i, a) in r.acts.iter().enumerate() {
        let name = match a {
            Act::Force if matches!(r.what, crate::app::What::Delete { .. }) => w.delete,
            Act::Write => w.write,
            Act::Force => w.write_anyway,
            Act::Again => w.again,
            Act::Drop => w.drop,
            Act::Delete => w.delete,
            _ => w.back,
        };
        spans.push(Span::styled(
            format!(" {} ", title(name)),
            if i == r.on { CHOSEN } else { BOLD },
        ));
        spans.push(Span::raw("  "));
    }
    // what is wrong first, then what is to be written
    let mut all = Vec::new();
    if !r.errors.is_empty() {
        all.push(Line::styled(w.adds, red()));
        let errors = r.errors.iter().flat_map(|e| wrap(e, width));
        all.extend(errors.map(Line::raw));
        all.push(Line::raw(""));
    }
    let text = r.note.iter().chain(&r.lines).flat_map(|l| wrap(l, width));
    all.extend(text.map(Line::raw));
    // the pages, the title and the buttons, each with a line between, and two below
    let room = height.saturating_sub(out.len() + 6).max(1);
    let top = r.top.get().min(all.len().saturating_sub(room));
    r.top.set(top);
    let mut first = title(&r.title);
    if all.len() > room {
        let last = (top + room).min(all.len());
        first = format!("{first}   ↑↓ {}–{last} / {}", top + 1, all.len());
    }
    out.push(Line::styled(cut(&first, width), BOLD));
    out.push(Line::raw(""));
    out.extend(all.into_iter().skip(top).take(room));
    out.push(Line::raw(""));
    out.push(Line::from(spans));
}
