//! What the pages write: an entry changed, deleted or added, a file's source, documents. Every change to a ledger's
//! file is `TextEdit`s put through [`adzuki_engine::write`]: checked first, and refused when the file isn't as the
//! page read it.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;

use adzuki_core::data::{Directive, Kind};
use adzuki_core::{Date, Decimal, FileId, path};
use adzuki_diag::{Lang, diagnose};
use adzuki_edit::intent::{self, NewPosting, NewTxn, quoted};
use adzuki_edit::marks;
use adzuki_edit::text::in_endings_of;
use adzuki_edit::{Style, TextEdit, apply};
use adzuki_engine::EntryId;
use adzuki_engine::write::{self, Write, WriteError};
use adzuki_settings::{Settings, layout};
use adzuki_syntax::options::OptValue;
use adzuki_syntax::{parse, parse_date};
use regex::Regex;
use serde_json::{Value, json};

use crate::book::{Book, lock};
use crate::words::{self, Words};
use crate::{Ledger, Response, url};

/// Why something isn't written.
pub enum No {
    /// Something else changed what the page read.
    Changed(String),
    NotThere,
    /// What was asked can't be done, and why.
    Wrong(String),
    /// It would add these errors to the ledger.
    Errors(Vec<String>),
    /// An account would hold less than nothing, or owe more than it may.
    Strained(Vec<String>),
    /// It may be there already: to be asked again with `twice`.
    Twice(String),
}

pub type Done = Result<Value, No>;

/// One change to the ledger's files.
#[derive(Clone, Default)]
pub struct Written {
    files: Vec<Write>,
    /// Files that aren't text: where each was and where it is.
    moves: Vec<(String, String)>,
}

/// What goes with a change to the ledger's own files, all of it or nothing.
pub struct More<'a> {
    /// Files that aren't the ledger's.
    pub beside: Vec<Write>,
    pub moves: Vec<(String, String)>,
    /// An error the ledger had, as it is told after the change.
    pub said: &'a dyn Fn(&str) -> String,
}

/// Moves files, or puts back those moved when one can't be. None is put over another.
fn relocate(moves: &[(String, String)]) -> Result<(), String> {
    let one = |from: &str, to: &str| -> std::io::Result<()> {
        std::fs::create_dir_all(path::dirname(to))?;
        // a folder whose name changes only in its capitals
        if std::fs::metadata(from)?.is_dir() {
            return std::fs::rename(from, to);
        }
        match std::fs::hard_link(from, to) {
            Err(e) if e.kind() == std::io::ErrorKind::CrossesDevices => {
                let mut f = std::fs::File::create_new(to)?;
                std::io::copy(&mut std::fs::File::open(from)?, &mut f)?;
            }
            done => done?,
        }
        std::fs::remove_file(from).inspect_err(|_| {
            let _ = std::fs::remove_file(to);
        })
    };
    for (i, (from, to)) in moves.iter().enumerate() {
        if let Err(e) = one(from, to) {
            for (from, to) in moves[..i].iter().rev() {
                let _ = one(to, from);
            }
            return Err(format!("{to}: {e}"));
        }
    }
    // the folders that held nothing else
    for (from, _) in moves {
        let mut at = path::dirname(from);
        while std::fs::remove_dir(at).is_ok() {
            at = path::dirname(at);
        }
    }
    Ok(())
}

pub fn reply(done: Done, w: &Words) -> Response {
    let (status, v) = match done {
        Ok(v) => (200, v),
        Err(No::Changed(file)) => (
            409,
            json!({"error": format!("{} {file}", w.changed_meanwhile)}),
        ),
        Err(No::NotThere) => (404, json!({"error": w.not_there})),
        Err(No::Wrong(e)) => (400, json!({"error": e})),
        Err(No::Errors(all)) => (422, json!({"error": w.adds_errors, "errors": all})),
        Err(No::Strained(all)) => (422, json!({"error": w.strains, "errors": all})),
        Err(No::Twice(e)) => (422, json!({"error": e, "twice": true})),
    };
    Response::new(status, "application/json", v.to_string())
}

/// What a text is known by when it comes back.
pub fn mark(text: &str) -> String {
    let mut h = DefaultHasher::new();
    text.hash(&mut h);
    format!("{:016x}", h.finish())
}

/// What the browser makes of a text in a field: one line ending, no mark at the start.
pub fn plain(text: &str) -> String {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// Each line with its ending.
fn lines(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut from = 0;
    let bytes = text.as_bytes();
    for (i, b) in bytes.iter().enumerate() {
        if *b == b'\n' || (*b == b'\r' && bytes.get(i + 1) != Some(&b'\n')) {
            out.push(&text[from..=i]);
            from = i + 1;
        }
    }
    if from < text.len() {
        out.push(&text[from..]);
    }
    out
}

/// The edit that makes `src` read as the field's `new` text: the lines that stay keep their bytes, the others get the
/// file's line endings.
pub fn edit_to(src: &str, new: &str) -> Option<TextEdit> {
    let skip = src.len() - src.strip_prefix('\u{feff}').unwrap_or(src).len();
    let new_text = plain(new);
    let (old, new) = (lines(&src[skip..]), lines(&new_text));
    let same = |a: &&str, b: &&str| plain(a) == **b;
    let head = old.iter().zip(&new).take_while(|(a, b)| same(a, b)).count();
    let rest = old.len().min(new.len()) - head;
    let ends = old.iter().rev().zip(new.iter().rev());
    let tail = ends.take(rest).take_while(|(a, b)| same(a, b)).count();
    let from = skip + old[..head].iter().map(|l| l.len()).sum::<usize>();
    let to = src.len()
        - old[old.len() - tail..]
            .iter()
            .map(|l| l.len())
            .sum::<usize>();
    let text = in_endings_of(src, &new[head..new.len() - tail].concat());
    if src[from..to] == text {
        return None;
    }
    let edit = TextEdit::replace(from..to, text);
    // a lone CR that stays and an LF put after it would be one line ending
    if plain(&apply(src, std::slice::from_ref(&edit))) == new_text {
        return Some(edit);
    }
    Some(TextEdit::replace(skip..src.len(), new_text))
}

pub fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}

/// One field can't bring another line, and with it another entry or an option.
pub fn no_line(v: &Value) -> bool {
    match v {
        Value::String(s) => !s.contains(['\n', '\r']),
        Value::Array(a) => a.iter().all(no_line),
        Value::Object(o) => o.values().all(no_line),
        _ => true,
    }
}

/// How the ledger's entries are written: Fava's `currency-column` is where the currency starts, after a space.
pub fn style(book: &Book) -> Style {
    match book.fava.currency_column {
        Some(c) if c > 2 => Style {
            amount_column: c - 2,
        },
        _ => Style::default(),
    }
}

/// The text the ledger read of one of its files. No other file is ever read or written.
pub fn source<'a>(book: &'a Book, file: &str) -> Option<&'a str> {
    let f = book.ledger.files.iter().find(|f| f.path == file)?;
    Some(&f.text)
}

/// A file as the pages name it.
pub fn short(book: &Book, file: &str) -> String {
    let root = book.ledger.files.first();
    path::relative(file, root.map_or("", |f| path::dirname(&f.path)))
}

/// Where the entry `id` is, and its whole lines.
pub fn entry_source(book: &Book, id: EntryId) -> Option<(usize, &str, Range<usize>, String)> {
    let i = book.ids.iter().position(|x| *x == Some(id))?;
    let d = &book.ledger.directives[i];
    let f = book.ledger.files.iter().find(|f| f.id == d.span.file)?;
    let span = d.span.range();
    let text = intent::entry_text(&f.text, span.clone());
    Some((i, &f.path, span, text))
}

/// What an entry written in the files is known by when it comes back.
pub fn was(book: &Book, d: &Directive) -> String {
    let f = book.ledger.files.iter().find(|f| f.id == d.span.file);
    f.map_or(String::new(), |f| {
        mark(&intent::entry_text(&f.text, d.span.range()))
    })
}

fn back(moves: &[(String, String)]) -> Vec<(String, String)> {
    let all = moves.iter().rev();
    all.map(|(from, to)| (to.clone(), from.clone())).collect()
}

/// Why a write didn't come about.
pub fn failed(book: &Book, e: WriteError) -> No {
    match e {
        WriteError::Changed(p) => No::Changed(short(book, &p)),
        WriteError::Io(e) => No::Wrong(e),
    }
}

fn id_of(v: &Value) -> Option<EntryId> {
    text(v, "id").parse().ok().map(EntryId)
}

/// A file with entries put in it.
pub struct Put {
    pub file: String,
    pub now: String,
    pub entries: usize,
}

pub(crate) struct Desk<'a> {
    pub ledger: &'a Ledger,
    pub lang: Lang,
    pub today: Date,
    /// Whether a change that leaves an account short is asked about first: there is someone to ask.
    pub asks: bool,
}

impl Desk<'_> {
    pub fn w(&self) -> &'static Words {
        words::of(self.lang)
    }

    pub fn book(&self) -> std::sync::Arc<Book> {
        std::sync::Arc::clone(lock(&self.ledger.shelf).current())
    }

    pub fn version(&self) -> String {
        lock(&self.ledger.shelf).version().to_string()
    }

    pub fn root(&self) -> String {
        lock(&self.ledger.shelf).root().to_owned()
    }

    /// Writes `now` over what the ledger read of each file. Errors it would add stop it unless `force`; `None` only
    /// says what would come of it.
    pub fn write(&self, book: &Book, new: Vec<(String, String)>, force: Option<bool>) -> Done {
        let more = More {
            beside: Vec::new(),
            moves: Vec::new(),
            said: &str::to_owned,
        };
        self.write_more(book, new, force, more)
    }

    pub fn write_more(
        &self,
        book: &Book,
        new: Vec<(String, String)>,
        force: Option<bool>,
        more: More,
    ) -> Done {
        let writes = new
            .into_iter()
            .map(|(file, now)| Write {
                was: source(book, &file).map(str::to_owned),
                path: file,
                now,
            })
            .collect();
        let mut change = write::prepare_as(&self.root(), writes, more.said).map_err(No::Wrong)?;
        let added = |e: &adzuki_core::data::Error| {
            let same = |a: &adzuki_core::data::Error| {
                (&a.file, a.line, &a.message) == (&e.file, e.line, &e.message)
            };
            change.added.iter().any(same)
        };
        let errors: Vec<String> = if change.added.is_empty() {
            Vec::new()
        } else {
            let all = diagnose(&change.ledger).into_iter();
            let all = all.filter(|d| added(&d.error));
            all.map(|d| d.message.get(self.lang).to_owned()).collect()
        };
        let Some(force) = force else {
            return Ok(json!({"errors": errors}));
        };
        if !errors.is_empty() && !force {
            return Err(No::Errors(errors));
        }
        let strained = if force || !self.asks {
            Vec::new()
        } else {
            crate::accounts::strained(book, &change.ledger, self.w())
        };
        if !strained.is_empty() {
            return Err(No::Strained(strained));
        }
        // with the include a new file needed
        change.writes.extend(more.beside);
        let files = change.writes.iter();
        let files = files.filter(|w| w.was.as_ref() != Some(&w.now)).cloned();
        let written = Written {
            files: files.collect(),
            moves: more.moves,
        };
        relocate(&written.moves).map_err(No::Wrong)?;
        change.commit().map_err(|e| {
            let _ = relocate(&back(&written.moves));
            failed(book, e)
        })?;
        if !written.files.is_empty() {
            *lock(&self.ledger.written) = Some(written);
        }
        Ok(json!({"version": self.version()}))
    }

    /// The last change taken back. `version` is the ledger's with that change: when anything came after it, or a file
    /// it wrote isn't as it left it, nothing is.
    pub fn undo(&self, v: &Value) -> Done {
        let book = self.book();
        let Some(last) = lock(&self.ledger.written).clone() else {
            return Err(No::Wrong(self.w().nothing_to_undo.to_owned()));
        };
        if text(v, "version") != self.version() {
            let file = last
                .files
                .first()
                .map_or(String::new(), |f| short(&book, &f.path));
            return Err(No::Changed(file));
        }
        relocate(&back(&last.moves)).map_err(No::Wrong)?;
        write::revert(&last.files).map_err(|e| {
            let _ = relocate(&last.moves);
            failed(&book, e)
        })?;
        *lock(&self.ledger.written) = None;
        Ok(json!({"version": self.version()}))
    }

    /// Transactions of one day in one file, in the order given: they change places, and what is between them stays.
    pub fn order(&self, v: &Value) -> Done {
        let book = self.book();
        let mut all = Vec::new();
        for e in v["entries"].as_array().into_iter().flatten() {
            let (i, file, span) = self.entry(&book, e)?;
            let src = source(&book, file).ok_or(No::NotThere)?;
            let d = &book.ledger.directives[i];
            all.push((file, d.date, intent::change(src, span, "").range));
        }
        let (file, day) = all.first().map(|x| (x.0, x.1)).ok_or(No::NotThere)?;
        let mut places: Vec<Range<usize>> = all.iter().map(|x| x.2.clone()).collect();
        places.sort_by_key(|r| r.start);
        let apart = places.windows(2).all(|w| w[0].end <= w[1].start);
        if !apart || all.iter().any(|x| (x.0, x.1) != (file, day)) {
            return Err(No::NotThere);
        }
        let src = source(&book, file).ok_or(No::NotThere)?;
        let edits: Vec<TextEdit> = places
            .into_iter()
            .zip(&all)
            .map(|(at, (_, _, from))| {
                // the file's last line may have no end
                let text = src[from.clone()].trim_end_matches(['\r', '\n']);
                let whole = &src[at.clone()];
                let end = &whole[whole.trim_end_matches(['\r', '\n']).len()..];
                TextEdit::replace(at, format!("{text}{end}"))
            })
            .collect();
        let now = apply(src, &edits);
        self.write(
            &book,
            vec![(file.to_owned(), now)],
            Some(v["force"] == true),
        )
    }

    /// The entry a page names, as it still is.
    pub fn entry<'b>(
        &self,
        book: &'b Book,
        v: &Value,
    ) -> Result<(usize, &'b str, Range<usize>), No> {
        let found = id_of(v).and_then(|id| entry_source(book, id));
        let (i, file, span, now) = found.ok_or(No::NotThere)?;
        if mark(&now) != text(v, "was") {
            return Err(No::Changed(short(book, file)));
        }
        Ok((i, file, span))
    }

    /// An entry's lines made the text given.
    pub fn change_entry(&self, v: &Value) -> Done {
        let book = self.book();
        let (_, file, span) = self.entry(&book, v)?;
        let new = plain(text(v, "text"));
        if new.trim().is_empty() {
            return Err(No::Wrong(self.w().empty_entry.to_owned()));
        }
        let src = source(&book, file).ok_or(No::NotThere)?;
        let lines = intent::change(src, span, "").range;
        let new = format!("{}\n", new.trim_end_matches('\n'));
        let now = match edit_to(&src[lines.clone()], &new) {
            Some(e) => {
                let r = lines.start + e.range.start..lines.start + e.range.end;
                apply(src, &[TextEdit::replace(r, in_endings_of(src, &e.text))])
            }
            None => src.to_owned(),
        };
        self.write(
            &book,
            vec![(file.to_owned(), now)],
            Some(v["force"] == true),
        )
    }

    pub fn delete_entry(&self, v: &Value) -> Done {
        let book = self.book();
        let (i, file, span) = self.entry(&book, v)?;
        let mut files = vec![(
            file,
            vec![intent::delete(
                source(&book, file).ok_or(No::NotThere)?,
                span,
            )],
        )];
        // the other of a refund and what it refunds has nothing to be linked to any more
        for (other, link) in paired(&book, i) {
            let id = book.ids[other].and_then(|id| entry_source(&book, id));
            let Some((_, file, span, _)) = id else {
                continue;
            };
            let edits = marks::unmark(source(&book, file).ok_or(No::NotThere)?, span, &link);
            match files.iter_mut().find(|(f, _)| *f == file) {
                Some((_, all)) => all.extend(edits),
                None => files.push((file, edits)),
            }
        }
        let now = files.into_iter().map(|(file, mut edits)| {
            edits.sort_by_key(|e| e.range.start);
            let src = source(&book, file).ok_or(No::NotThere)?;
            Ok((file.to_owned(), apply(src, &edits)))
        });
        let now = now.collect::<Result<_, No>>()?;
        self.write(&book, now, Some(v["force"] == true))
    }

    /// A new transaction, balance check or note; with `look` nothing is written, only said what would be.
    pub fn add(&self, v: &Value) -> Done {
        let book = self.book();
        let w = self.w();
        let (new, open) = New::read(&book, v, w).map_err(No::Wrong)?;
        // an account it needs is opened in the same write
        let open = open.map(|(account, text)| (new.date, text, vec![account]));
        let mut one: Vec<_> = open.into_iter().collect();
        one.push((new.date, new.text.clone(), new.accounts));
        let link = self.refunded(&book, &v["refund"], &new.text)?;
        let written = self.put_with(&book, text(v, "file"), &one, link)?;
        let file = written[written.len() - 1].file.clone();
        let text: Vec<&str> = one.iter().map(|(_, text, _)| text.as_str()).collect();
        let text = text.join("\n");
        let written = written.into_iter().map(|p| (p.file, p.now)).collect();
        let look = v["look"] == true;
        let force = (!look).then_some(v["force"] == true);
        let mut done = self.write(&book, written, force)?;
        done["text"] = text.into();
        done["file"] = short(&book, &file).into();
        Ok(done)
    }

    /// What a refund is of gets the link the refund was saved with, whatever the form offered.
    fn refunded(
        &self,
        book: &Book,
        of: &Value,
        saved: &str,
    ) -> Result<Vec<(String, TextEdit)>, No> {
        if of.is_null() {
            return Ok(Vec::new());
        }
        let (_, file, span) = self.entry(book, of)?;
        let on = marks::marks(saved, 0..saved.len());
        let mut links = on
            .iter()
            .filter(|m| m.strip_prefix('^').is_some_and(crate::again::is_refund));
        let offered = links.clone().find(|l| l[1..] == *text(of, "link"));
        let link = offered.or_else(|| links.next().filter(|_| links.next().is_none()));
        let src = source(book, file).ok_or(No::NotThere)?;
        let edit = link.and_then(|l| marks::mark(src, span, &[l.as_str()]));
        Ok(edit.into_iter().map(|e| (file.to_owned(), e)).collect())
    }

    /// An account, tag or link of many entries at once.
    pub fn batch(&self, v: &Value) -> Done {
        let w = self.w();
        let book = self.book();
        let typed = |k| text(v, k).trim();
        let (from, to) = (typed("from"), typed("to"));
        match typed("do") {
            "account" => {
                if !book.accounts.contains(to) {
                    return Err(No::Wrong(format!("{} {to}", w.no_account)));
                }
                let style = style(&book);
                self.each(&book, v, |d, src, span| match d.kind {
                    Kind::Transaction { .. } if from != to => {
                        marks::move_postings(src, span, from, to, style)
                    }
                    _ => Vec::new(),
                })
            }
            what @ ("add" | "remove") => {
                let fits = |c: char| c.is_ascii_alphanumeric() || "-_/.".contains(c);
                let word = to.strip_prefix(['#', '^']);
                if !word.is_some_and(|m| !m.is_empty() && m.chars().all(fits)) {
                    return Err(No::Wrong(w.bad_mark.to_owned()));
                }
                self.each(&book, v, |d, src, span| match d.kind {
                    Kind::Transaction { .. } if what == "add" => {
                        marks::mark(src, span, &[to]).into_iter().collect()
                    }
                    Kind::Transaction { .. } => marks::unmark(src, span, to),
                    _ => Vec::new(),
                })
            }
            _ => Err(No::NotThere),
        }
    }

    /// The same change to each of the entries named, all of them or none. `change` gives an entry's edits.
    pub fn each(
        &self,
        book: &Book,
        v: &Value,
        change: impl Fn(&Directive, &str, Range<usize>) -> Vec<TextEdit>,
    ) -> Done {
        let mut files: Vec<(&str, Vec<TextEdit>)> = Vec::new();
        let mut seen = Vec::new();
        let mut changed = 0;
        for e in v["entries"].as_array().into_iter().flatten() {
            let (i, file, span) = self.entry(book, e)?;
            if seen.contains(&i) {
                continue;
            }
            seen.push(i);
            let src = source(book, file).ok_or(No::NotThere)?;
            let edits = change(&book.ledger.directives[i], src, span);
            changed += usize::from(!edits.is_empty());
            match files.iter_mut().find(|(f, _)| *f == file) {
                Some((_, all)) => all.extend(edits),
                None => files.push((file, edits)),
            }
        }
        files.retain(|(_, edits)| !edits.is_empty());
        if files.is_empty() {
            return Err(No::Wrong(self.w().nothing_to_change.to_owned()));
        }
        let now = files.into_iter().map(|(file, mut edits)| {
            edits.sort_by_key(|e| e.range.start);
            let src = source(book, file).ok_or(No::NotThere)?;
            Ok((file.to_owned(), apply(src, &edits)))
        });
        let now = now.collect::<Result<_, No>>()?;
        let mut done = self.write(book, now, Some(v["force"] == true))?;
        done["changed"] = changed.into();
        Ok(done)
    }

    /// The ledger's files with new entries in them, in the order given: in `file`, or without one each where it goes.
    pub fn put(
        &self,
        book: &Book,
        file: &str,
        entries: &[(Date, String, Vec<String>)],
    ) -> Result<Vec<Put>, No> {
        self.put_with(book, file, entries, Vec::new())
    }

    /// [`Self::put`], and `more` edits within lines of the ledger's files, which may be the same ones.
    pub fn put_with(
        &self,
        book: &Book,
        file: &str,
        entries: &[(Date, String, Vec<String>)],
        more: Vec<(String, TextEdit)>,
    ) -> Result<Vec<Put>, No> {
        /// The edits before a line, and the entries that go in by their date.
        type Into<'a> = (Vec<TextEdit>, Vec<(Date, &'a str)>);
        let mut files: Vec<(String, Into)> = Vec::new();
        let mut counts: HashMap<String, usize> = HashMap::new();
        let (shared, file_given) = (book.shared(), !file.is_empty());
        for (date, text, accounts) in entries {
            let (file, line) = if file.is_empty() {
                self.place(book, &shared, *date, text, accounts)?
            } else {
                (file.to_owned(), None)
            };
            let new = |f: &str| text_of(book, f, !file_given);
            let src = new(&file).ok_or(No::NotThere)?;
            let i = files
                .iter()
                .position(|(f, _)| *f == file)
                .unwrap_or_else(|| {
                    files.push((file, Into::default()));
                    files.len() - 1
                });
            *counts.entry(files[i].0.clone()).or_default() += 1;
            let (_, (before, dated)) = &mut files[i];
            match line {
                Some(line) => {
                    let at = src.match_indices('\n').nth(line.saturating_sub(2));
                    let at = at.filter(|_| line > 1).map_or(0, |(i, _)| i + 1);
                    let text = in_endings_of(src, &format!("{text}\n"));
                    match before.iter_mut().find(|e| e.range.start == at) {
                        Some(e) => e.text.push_str(&text),
                        None => before.push(TextEdit::insert(at, text)),
                    }
                }
                None => dated.push((*date, text)),
            }
        }
        for (file, edit) in more {
            match files.iter_mut().find(|(f, _)| *f == file) {
                Some((_, (before, _))) => before.push(edit),
                None => files.push((file, (vec![edit], Vec::new()))),
            }
        }
        let each = files.into_iter().map(|(file, (mut before, dated))| {
            let src = text_of(book, &file, !file_given).ok_or(No::NotThere)?;
            let entries = counts.get(&file).copied().unwrap_or(0);
            before.sort_by_key(|e| e.range.start);
            let now = adzuki_import::run::insert(&apply(src, &before), dated);
            Ok(Put { file, now, entries })
        });
        each.collect()
    }

    /// One of the ledger's files as the editor has it.
    pub fn read_source(&self, file: &str) -> Done {
        let book = self.book();
        let src = source(&book, file).ok_or(No::NotThere)?;
        Ok(json!({"text": plain(src), "was": mark(src)}))
    }

    /// A whole file. Its errors are the writer's to see to: it is saved with them.
    pub fn save_source(&self, v: &Value) -> Done {
        let book = self.book();
        let file = text(v, "file");
        let src = source(&book, file).ok_or(No::NotThere)?;
        if mark(src) != text(v, "was") {
            return Err(No::Changed(short(&book, file)));
        }
        let new = v["text"].as_str().ok_or(No::NotThere)?;
        let now = edit_to(src, new).map_or_else(|| src.to_owned(), |e| apply(src, &[e]));
        let mut done = self.write(&book, vec![(file.to_owned(), now.clone())], Some(true))?;
        done["was"] = mark(&now).into();
        Ok(done)
    }

    /// Files a fix changes besides the one in the editor: each with its edits, by line and UTF-16 column.
    pub fn save_others(&self, v: &Value) -> Done {
        let book = self.book();
        let mut new = Vec::new();
        for o in v["files"].as_array().into_iter().flatten() {
            let file = text(o, "file");
            let src = source(&book, file).ok_or(No::NotThere)?;
            if mark(src) != text(o, "was") {
                return Err(No::Changed(short(&book, file)));
            }
            let edits = crate::editor::edits_of(src, &o["edits"]).ok_or(No::NotThere)?;
            new.push((file.to_owned(), apply(src, &edits)));
        }
        self.write(&book, new, Some(true))
    }

    /// The last transaction with a payee, to fill the form from.
    pub fn last_of(&self, payee: &str) -> Value {
        let book = self.book();
        let found = book.ledger.directives.iter().rev().find(|d| {
            matches!(&d.kind, Kind::Transaction { payee: Some(p), .. } if p == payee && !payee.is_empty())
        });
        let Some(Kind::Transaction {
            narration,
            postings,
            ..
        }) = found.map(|d| &d.kind)
        else {
            return Value::Null;
        };
        let written = |p: &adzuki_core::data::Posting| {
            let amount = p.units.as_ref().and_then(crate::journal::parts);
            let amount = amount.map_or(String::new(), |(n, c)| format!("{n} {c}"));
            json!({"account": p.account, "amount": amount})
        };
        json!({"narration": narration, "postings": postings.iter().map(written).collect::<Vec<_>>()})
    }

    /// A document put in an account's folder, and named by an entry's metadata if one is given.
    pub fn upload(&self, query: &str, body: &[u8]) -> Done {
        let get = |k| url::get(query, k);
        let book = self.book();
        let date = Some(get("date")).filter(|d| crate::import::iso_date(d));
        let date = date.unwrap_or_else(|| self.today.to_string());
        let to = self.document_path(&book, &get("folder"), &get("account"), &get("name"), &date)?;
        let entry = json!({"id": get("id"), "was": get("was")});
        let with_entry = !get("id").is_empty();
        if with_entry {
            self.entry(&book, &entry)?;
        }
        let mut done = self.create(&book, &to, body);
        if done.is_ok() && with_entry {
            done = self.name_document(&entry, &to);
            if done.is_err() {
                // it is this upload's own file: nothing else had the name
                let _ = std::fs::remove_file(&to);
            }
        }
        let mut done = done?;
        done["file"] = short(&book, &to).into();
        Ok(done)
    }

    /// A new file; one that is there already is never written over.
    pub fn create(&self, book: &Book, to: &str, body: &[u8]) -> Done {
        let io = |e: std::io::Error| No::Wrong(format!("{}: {e}", short(book, to)));
        std::fs::create_dir_all(path::dirname(to)).map_err(io)?;
        let mut f = std::fs::File::create_new(to).map_err(|e| self.taken(book, to, &e))?;
        let written = std::io::Write::write_all(&mut f, body).map_err(io);
        drop(f);
        if let Err(e) = written {
            let _ = std::fs::remove_file(to);
            return Err(e);
        }
        let version = self.version();
        Ok(json!({"version": version, "file": short(book, to)}))
    }

    fn taken(&self, book: &Book, to: &str, e: &std::io::Error) -> No {
        No::Wrong(if e.kind() == std::io::ErrorKind::AlreadyExists {
            format!("{} {}", self.w().file_exists, short(book, to))
        } else {
            format!("{}: {e}", short(book, to))
        })
    }

    /// `document: "NAME"` on the entry, as short as it is still found by.
    fn name_document(&self, entry: &Value, document: &str) -> Done {
        let book = self.book();
        let (i, file, span) = self.entry(&book, entry)?;
        let d = &book.ledger.directives[i];
        let accounts = accounts_of(d);
        let name = document.rsplit('/').next().unwrap_or("");
        let name = if book.document(name, file, &accounts) == Some(document) {
            name.to_owned()
        } else {
            path::relative(document, path::dirname(file))
        };
        let src = source(&book, file).ok_or(No::NotThere)?;
        let edit = intent::add_metadata(src, span, "document", &name);
        let now = apply(src, &[edit]);
        let mut done = self.write(&book, vec![(file.to_owned(), now)], Some(false))?;
        // it is another entry now: its page is at another address
        let new = self.book();
        let mut written = new.ledger.directives.iter().zip(&new.ids);
        let id = written.find_map(|(x, id)| {
            let here = x.meta.file == d.meta.file && x.meta.line == d.meta.line;
            id.filter(|_| here)
        });
        let was = id.and_then(|id| Some(mark(&entry_source(&new, id)?.3)));
        done["id"] = id.map(|id| id.0.to_string()).into();
        done["was"] = was.into();
        Ok(done)
    }

    /// A document of the ledger named in the entry it belongs to.
    pub fn link_document(&self, v: &Value) -> Done {
        let book = self.book();
        let document = text(v, "file");
        if !book.documents.iter().any(|(_, f)| f == document) {
            return Err(No::NotThere);
        }
        self.name_document(v, document)
    }

    /// A document under another name or in another account's folder. One an entry names stays: the entry would lose it.
    pub fn move_document(&self, v: &Value) -> Done {
        let book = self.book();
        let from = text(v, "file");
        let known = book.documents.iter().any(|(_, f)| f == from);
        if !known && !crate::import::files(&book).iter().any(|f| f == from) {
            return Err(No::NotThere);
        }
        if let Some(d) = named_by(&book, from) {
            let place = format!("{}:{}", short(&book, &d.meta.file), d.meta.line);
            return Err(No::Wrong(format!("{} {place}", self.w().named_by)));
        }
        let old = from.rsplit('/').next().unwrap_or("");
        let asked = Some(text(v, "date")).filter(|d| crate::import::iso_date(d));
        let today = self.today.to_string();
        let date = crate::import::dated(old).or(asked).unwrap_or(&today);
        let to = self.document_path(
            &book,
            text(v, "folder"),
            text(v, "account"),
            text(v, "name"),
            date,
        )?;
        let io = |e: std::io::Error| No::Wrong(format!("{}: {e}", short(&book, &to)));
        std::fs::create_dir_all(path::dirname(&to)).map_err(io)?;
        // unlike a rename, a link is never made over another file
        match std::fs::hard_link(from, &to) {
            // another disk: a copy, then
            Err(e) if e.kind() == std::io::ErrorKind::CrossesDevices => {
                let body = std::fs::read(from).map_err(io)?;
                self.create(&book, &to, &body)?;
            }
            done => done.map_err(|e| self.taken(&book, &to, &e))?,
        }
        std::fs::remove_file(from).map_err(io)?;
        let version = self.version();
        Ok(json!({"version": version, "file": short(&book, &to)}))
    }

    /// A name for a file, with nothing in it that would lead elsewhere.
    pub fn file_name(&self, name: &str) -> Result<String, No> {
        let safe = |c: char| {
            if c == '/' || c == '\\' || c.is_control() {
                ' '
            } else {
                c
            }
        };
        let name: String = name.chars().map(safe).collect();
        let name = name.trim().trim_start_matches('.');
        if name.is_empty() {
            return Err(No::Wrong(self.w().no_name.to_owned()));
        }
        Ok(name.to_owned())
    }

    fn document_path(
        &self,
        book: &Book,
        folder: &str,
        account: &str,
        name: &str,
        date: &str,
    ) -> Result<String, No> {
        let w = self.w();
        let folders = document_folders(book);
        let folder = folders.iter().find(|f| folder.is_empty() || *f == folder);
        let folder = folder.ok_or_else(|| No::Wrong(w.no_folder.to_owned()))?;
        if !book.accounts.contains(account) {
            return Err(No::Wrong(format!("{} {account}", w.no_account)));
        }
        let name = self.file_name(name)?;
        // Beancount finds a document by the date its name starts with
        let dated = crate::import::dated(&name).is_some() && name.len() > 11;
        let name = if dated {
            name
        } else {
            format!("{date} {name}")
        };
        let top = path::normalize(&path::join(path::dirname(&self.root()), folder));
        let below = account.replace(':', "/");
        let to = path::normalize(&format!("{top}/{below}/{name}"));
        // nothing in the date, the account or the name may lead out of the folder
        if !to.starts_with(&format!("{}/", top.trim_end_matches('/'))) {
            return Err(No::Wrong(w.no_name.to_owned()));
        }
        Ok(to)
    }
}

/// The folders of the `documents` option, as it names them.
pub fn document_folders(book: &Book) -> Vec<String> {
    match book.ledger.options.get("documents") {
        Some(OptValue::List(v)) => v
            .iter()
            .filter_map(|d| match d {
                OptValue::Str(s) => Some(s.clone()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

pub fn accounts_of(d: &Directive) -> Vec<&str> {
    match &d.kind {
        Kind::Transaction { postings, .. } => postings.iter().map(|p| &*p.account).collect(),
        Kind::Open { account, .. }
        | Kind::Close { account }
        | Kind::Balance { account, .. }
        | Kind::Pad { account, .. }
        | Kind::Note { account, .. }
        | Kind::Document { account, .. } => vec![account],
        _ => Vec::new(),
    }
}

/// The one other entry with a refund's link of entry `i`, and that link: with several, the others still need it.
fn paired(book: &Book, i: usize) -> Vec<(usize, String)> {
    let links = |d: &Directive| match &d.kind {
        Kind::Transaction { links, .. } => links.iter().cloned().collect(),
        _ => Vec::new(),
    };
    let mine: Vec<String> = links(&book.ledger.directives[i]);
    let mine = mine.into_iter().filter(|l| crate::again::is_refund(l));
    let pair = mine.filter_map(|l| {
        let all = book.ledger.directives.iter().enumerate();
        let mut others = all.filter(|(j, d)| *j != i && links(d).contains(&l));
        let (j, _) = others.next()?;
        others.next().is_none().then_some((j, format!("^{l}")))
    });
    pair.collect()
}

/// The entry written in a file that names a document: a `document` directive, or metadata.
fn named_by<'a>(book: &'a Book, document: &str) -> Option<&'a Directive> {
    let written = book.ledger.directives.iter().zip(&book.ids);
    let written = written.filter(|(_, id)| id.is_some()).map(|(d, _)| &**d);
    written.into_iter().find(|d| {
        if matches!(&d.kind, Kind::Document { filename, .. } if filename == document) {
            return true;
        }
        let accounts = accounts_of(d);
        let names = |m: &adzuki_core::data::Meta| {
            m.entries.iter().any(|(k, v)| {
                k.starts_with("document")
                    && matches!(v, adzuki_core::data::MetaValue::Str(s)
                        if book.document(s, &d.meta.file, &accounts) == Some(document))
            })
        };
        let of_postings = match &d.kind {
            Kind::Transaction { postings, .. } => {
                postings.iter().filter_map(|p| p.meta.as_ref()).any(names)
            }
            _ => false,
        };
        names(&d.meta) || of_postings
    })
}

/// The text of one of the ledger's files, or none yet of a new one.
fn text_of<'a>(book: &'a Book, file: &str, new: bool) -> Option<&'a str> {
    source(book, file).or(new.then_some(""))
}

impl Desk<'_> {
    /// Where an entry goes: the file the shared settings name for it, which may be a new one. Else before the latest
    /// earlier `insert-entry` option matching its last account (else the one before that…), else in `default-file`.
    /// Else with others of its kind if there are shared settings, or in the file of the transaction before it.
    fn place(
        &self,
        book: &Book,
        shared: &Settings,
        date: Date,
        text: &str,
        accounts: &[String],
    ) -> Result<(String, Option<usize>), No> {
        let (day, kind) = (date.to_string(), layout::kind(text));
        let set = kind.and_then(|k| shared.file_for(k, &day, accounts));
        if let Some(set) = set {
            let bad = |f: &str| No::Wrong(format!("{} {f}", self.w().bad_layout));
            let file = set.map_err(|f| bad(&f))?;
            // one that is there and isn't the ledger's is something else's
            if source(book, &file).is_none() && std::fs::symlink_metadata(&file).is_ok() {
                return Err(bad(&short(book, &file)));
            }
            return Ok((file, None));
        }
        let mut options: Vec<_> = book
            .fava
            .insert_entry
            .iter()
            .filter(|o| o.date < date)
            .collect();
        options.sort_by_key(|o| std::cmp::Reverse(o.date));
        for a in accounts.iter().rev() {
            let fits = options.iter().find(|o| {
                Regex::new(&format!("^(?:{})", o.pattern)).is_ok_and(|re| re.is_match(a))
            });
            if let Some(o) = fits.filter(|o| source(book, &o.file).is_some()) {
                return Ok((o.file.clone(), Some(o.line as usize)));
            }
        }
        let default = book.fava.default_file.clone();
        if let Some(f) = default.filter(|f| source(book, f).is_some()) {
            return Ok((f, None));
        }
        if shared.there()
            && let Some(word) = layout::word(text)
            && let Some(f) = crate::shared::usual(book, shared, word, &day, accounts)
        {
            return Ok((f, None));
        }
        let mut written = book.ledger.directives.iter().zip(&book.ids).rev();
        let near = written.find(|(d, id)| {
            id.is_some() && d.date <= date && matches!(d.kind, Kind::Transaction { .. })
        });
        let near = near.map(|(d, _)| d.meta.file.to_string());
        let near = near.filter(|f| source(book, f).is_some());
        Ok((near.unwrap_or_else(|| self.root()), None))
    }
}

/// An entry from the form, as it is written.
struct New {
    date: Date,
    text: String,
    accounts: Vec<String>,
}

impl New {
    /// With it an account it needs opened first, and the text that does.
    fn read(book: &Book, v: &Value, w: &Words) -> Result<(Self, Option<(String, String)>), String> {
        let style = style(book);
        if !no_line(v) {
            return Err(w.not_an_entry.to_owned());
        }
        let field = |k| text(v, k).trim();
        let date =
            parse_date(field("date")).and_then(|(y, m, d)| Date::new(y.into(), m.into(), d.into()));
        let date = date.ok_or(w.bad_date)?;
        let account = field("account").to_owned();
        let of = |t: &NewTxn| t.postings.iter().map(|p| p.account.clone()).collect();
        let mut open = None;
        let (written, accounts) = match field("kind") {
            _ if let Some(made) = crate::quick::read(book, v, date, w) => {
                let txn;
                (txn, open) = made?;
                (intent::render(&txn, style), of(&txn))
            }
            "balance" => (
                format!("{date} balance {account} {}\n", field("amount")),
                vec![account],
            ),
            "event" => {
                let (sort, what) = (field("type"), field("comment"));
                if sort.is_empty() || what.is_empty() {
                    return Err(w.not_an_entry.to_owned());
                }
                let said = format!("{date} event {} {}\n", quoted(sort), quoted(what));
                (said, Vec::new())
            }
            "note" => (
                format!("{date} note {account} {}\n", quoted(field("comment"))),
                vec![account],
            ),
            _ => {
                let mut postings = Vec::new();
                for p in v["postings"].as_array().into_iter().flatten() {
                    let (account, amount) = (text(p, "account").trim(), text(p, "amount").trim());
                    if !account.is_empty() {
                        postings.push(posting(account, amount));
                    } else if !amount.is_empty() {
                        return Err(format!("{} {amount}", w.no_account));
                    }
                }
                let (links, tags): (Vec<&str>, Vec<&str>) = field("marks")
                    .split_whitespace()
                    .partition(|m| m.starts_with('^'));
                let bare = |all: Vec<&str>| {
                    all.into_iter()
                        .map(|m| m.trim_start_matches(['^', '#']).to_owned())
                        .collect()
                };
                let txn = NewTxn {
                    flag: if field("flag") == "!" { '!' } else { '*' },
                    payee: Some(field("payee").to_owned()).filter(|p| !p.is_empty()),
                    tags: bare(tags),
                    links: bare(links),
                    postings,
                    ..NewTxn::new(date, field("narration"))
                };
                (intent::render(&txn, style), of(&txn))
            }
        };
        let new = Self {
            date,
            text: adzuki_edit::format(&written, style),
            accounts,
        };
        new.check(w)?;
        Ok((new, open))
    }

    /// The text must read back as the one entry asked for.
    fn check(&self, w: &Words) -> Result<(), String> {
        let read = parse(FileId(0), "", &self.text);
        // the ledger may name its root accounts otherwise: the load with it tells
        let mut wrong = read
            .errors
            .iter()
            .filter(|e| !e.message.starts_with("Invalid account name"));
        if let Some(e) = wrong.next() {
            return Err(format!("{}: {}", w.not_an_entry, e.message));
        }
        let sorted = |mut v: Vec<String>| {
            v.sort();
            v
        };
        match read.directives.as_slice() {
            [d] if d.date == self.date
                && sorted(accounts_of(d).into_iter().map(str::to_owned).collect())
                    == sorted(self.accounts.clone()) =>
            {
                Ok(())
            }
            _ => Err(w.not_an_entry.to_owned()),
        }
    }
}

/// A plain amount is a number and a currency, which the order of the postings goes by; anything else is as written.
fn posting(account: &str, amount: &str) -> NewPosting {
    let plain = || {
        let (number, rest) = amount.split_once(char::is_whitespace)?;
        let (currency, rest) = rest
            .trim_start()
            .split_once(' ')
            .unwrap_or((rest.trim(), ""));
        let (neg, digits) = number
            .strip_prefix('-')
            .map_or((false, number), |d| (true, d));
        let n = Decimal::from_literal(digits)?;
        let named = currency.starts_with(|c: char| c.is_ascii_uppercase() || c == '/');
        named.then(|| {
            (
                (if neg { -n } else { n }, currency.to_owned()),
                rest.to_owned(),
            )
        })
    };
    let (units, rest) = match plain() {
        Some((u, rest)) => (Some(u), rest),
        None => (None, amount.to_owned()),
    };
    NewPosting {
        account: account.to_owned(),
        units,
        rest,
        ..NewPosting::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_saved_as_it_was_keeps_every_byte() {
        for src in [
            "",
            "a\n",
            "a\nb",
            "a\r\nb\r\n",
            "a\r\nb\nc\rd\r\n",
            "\u{feff}a\n",
            "\n\n a\n\n",
            "\r\n\r\na",
        ] {
            assert_eq!(edit_to(src, &plain(src)), None, "{src:?}");
        }
    }

    #[test]
    fn a_changed_line_leaves_the_others_bytes() {
        let to = |src: &str, new: &str| {
            edit_to(src, new).map_or_else(|| src.to_owned(), |e| apply(src, &[e]))
        };
        assert_eq!(to("a\r\nb\nc\r\n", "a\nX\nc\n"), "a\r\nX\r\nc\r\n");
        assert_eq!(to("\u{feff}a\nb\n", "a\nb\nc\n"), "\u{feff}a\nb\nc\n");
        assert_eq!(to("a\r\nb", "a\nb\nc"), "a\r\nb\r\nc");
        assert_eq!(to("a\na\na\n", "a\na\n"), "a\na\n");
        assert_eq!(to("a\n", ""), "");
        assert_eq!(to("", "a\n"), "a\n");
        for (src, new) in [
            ("a\r\nb\r\nc", "c\na\nb\n"),
            ("x\ny\n", "\ny\n\n"),
            ("\r", "\n\n"),
        ] {
            assert_eq!(plain(&to(src, new)), new, "{src:?}");
        }
    }
}
