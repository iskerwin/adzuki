//! An account under another name, or put together with one there is: every entry of it and of those under it, and what
//! else goes by the name (docs/accounts.md). One change, taken back as one.

use std::collections::{BTreeMap, HashMap};
use std::io::Read;

use adzuki_core::FileId;
use adzuki_core::path;
use adzuki_dues::accounts::{self as terms, Account};
use adzuki_edit::{TextEdit, apply, intent};
use adzuki_engine::write::Write;
use adzuki_import::run;
use adzuki_settings::{FILE, list, set, within};
use adzuki_syntax::{TokenKind, lex};
use serde_json::{Map, Value, json};

use crate::accounts::opens;
use crate::book::Book;
use crate::edit::{Desk, Done, More, No, document_folders, entry_source, short, style, text};
use crate::import::config_path;
use crate::page::account_path;

/// The old name and the new one.
#[derive(Clone, Copy)]
struct Names<'a> {
    old: &'a str,
    new: &'a str,
}

impl Names<'_> {
    /// The account's name from now on, when it is the one or under it.
    fn of(&self, account: &str) -> Option<String> {
        let rest = account.strip_prefix(self.old)?;
        (rest.is_empty() || rest.starts_with(':')).then(|| format!("{}{rest}", self.new))
    }

    fn put(&self, account: &str) -> String {
        self.of(account).unwrap_or_else(|| account.to_owned())
    }

    /// Where the old name is in a text, as a word of its own.
    fn found(&self, text: &str) -> Vec<usize> {
        let part = |c: char| c.is_alphanumeric() || c == '-';
        let whole = |i: &usize| {
            let before = text[..*i].chars().next_back();
            let after = text[i + self.old.len()..].chars().next();
            // the new name may begin with the old one
            let is_new = self.new.len() > self.old.len() && text[*i..].starts_with(self.new);
            !before.is_some_and(|c| part(c) || c == ':') && !after.is_some_and(part) && !is_new
        };
        let all = text.match_indices(self.old).map(|(i, _)| i);
        all.filter(whole).collect()
    }

    fn said(&self, text: &str) -> String {
        let edits = self.found(text).into_iter();
        let edits = edits.map(|i| TextEdit::replace(i..i + self.old.len(), self.new));
        apply(text, &edits.collect::<Vec<_>>())
    }
}

/// Texts that are the account's name and nothing else, where a text stands for one: a `custom` entry's values and
/// metadata. With them the paths of documents that move.
fn in_texts(src: &str, names: Names, moved: &HashMap<String, String>) -> Vec<TextEdit> {
    let (mut custom, mut document, mut key) = (false, false, false);
    let mut out = Vec::new();
    for t in lex(FileId(0), src) {
        match t.kind {
            TokenKind::Date => (custom, document, key) = (false, false, false),
            TokenKind::Custom => custom = true,
            TokenKind::Document => document = true,
            TokenKind::Key => (custom, document, key) = (false, false, true),
            TokenKind::Eol => (custom, document, key) = (false, false, false),
            TokenKind::String if custom || document || key => {
                let r = t.span.range();
                let inside = r.start + 1..r.end.saturating_sub(1).max(r.start + 1);
                let Some(s) = src.get(inside.clone()) else {
                    continue;
                };
                let ends = std::iter::once(0).chain(s.match_indices('/').map(|(i, _)| i + 1));
                let path = ends.map(|i| (i, moved.get(&s[i..])));
                let path = path.into_iter().find_map(|(i, to)| Some((i, to?)));
                if let Some((i, to)) = path.filter(|_| !custom) {
                    out.push(TextEdit::replace(inside.start + i..inside.end, to.clone()));
                } else if let Some(now) = names.of(s).filter(|_| !document) {
                    out.push(TextEdit::replace(inside, now));
                }
            }
            _ => {}
        }
    }
    out
}

/// The accounts of the importers: quoted texts that are the name, whatever they are the value of.
fn in_toml(src: &str, names: Names) -> String {
    let edits = names.found(src).into_iter().filter_map(|i| {
        let quote = src[..i]
            .chars()
            .next_back()
            .filter(|c| matches!(c, '"' | '\''))?;
        let end = i + src[i..].find([quote, '\n'])?;
        let now = names.of(&src[i..end])?;
        let line = &src[src[..i].rfind('\n').map_or(0, |n| n + 1)..i];
        let whole = src[end..].starts_with(quote) && !line.trim_start().starts_with('#');
        whole.then(|| TextEdit::replace(i..end, now))
    });
    apply(src, &edits.collect::<Vec<_>>())
}

fn in_settings(all: &mut Map<String, Value>, names: Names) {
    let once = |l: &mut Vec<String>, f: &dyn Fn(&str) -> String| {
        let mut out: Vec<String> = Vec::new();
        for x in l.iter().map(|x| f(x)) {
            if !out.contains(&x) {
                out.push(x);
            }
        }
        *l = out;
    };
    let put = |a: &str| names.put(a);
    for key in ["receivable", "default_funding"] {
        if let Some(now) = all
            .get(key)
            .and_then(Value::as_str)
            .and_then(|a| names.of(a))
        {
            set(all, key, now.into());
        }
    }
    for key in ["networth_exclude", "balance_exclude"] {
        if all.contains_key(key) {
            list(all, key, |l| once(l, &put));
        }
    }
    // PAYEE|NARRATION|CATEGORY|CURRENCY
    let usual = |id: &str| {
        let mut parts: Vec<&str> = id.rsplitn(3, '|').collect();
        let now = parts.get(1).and_then(|a| names.of(a));
        if let (Some(now), 3) = (&now, parts.len()) {
            parts[1] = now;
        }
        parts.reverse();
        parts.join("|")
    };
    for key in ["templates_pinned", "templates_hidden"] {
        if all.contains_key(key) {
            list(all, key, |l| once(l, &usual));
        }
    }
    if let Some(Value::Array(rules)) = all.get_mut("rules") {
        for a in rules.iter_mut().filter_map(|r| r.get_mut("account")) {
            if let Some(now) = a.as_str().and_then(|a| names.of(a)) {
                *a = now.into();
            }
        }
    }
    if let Some(pay) = all.get_mut("payslips") {
        in_values(pay, names);
    }
    if all.contains_key("categories") {
        within(all, "categories", |c| {
            for part in ["icons", "titles", "colors"] {
                let Some(Value::Object(o)) = c.get_mut(part) else {
                    continue;
                };
                let theirs = std::mem::take(o).into_iter();
                let (old, kept): (Vec<_>, Vec<_>) =
                    theirs.partition(|(k, _)| names.of(k).is_some());
                o.extend(kept);
                for (k, v) in old {
                    // what the other account has stays
                    o.entry(names.put(&k)).or_insert(v);
                }
            }
            if c.contains_key("hidden") {
                list(c, "hidden", |l| once(l, &put));
            }
            if let Some(Value::Object(order)) = c.get_mut("order") {
                let roots: Vec<String> = order.keys().cloned().collect();
                for root in roots {
                    list(order, &root, |l| once(l, &put));
                }
            }
        });
    }
}

fn in_values(v: &mut Value, names: Names) {
    match v {
        Value::String(s) => {
            if let Some(now) = names.of(s) {
                *s = now;
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|v| in_values(v, names)),
        Value::Object(o) => o.values_mut().for_each(|v| in_values(v, names)),
        _ => {}
    }
}

/// Where documents are and will be.
struct Papers {
    moves: Vec<(String, String)>,
    /// What their paths end with, from the account on.
    ends: HashMap<String, String>,
    count: usize,
}

impl Desk<'_> {
    /// Files belong to an account by the folder they are in.
    fn papers(&self, book: &Book, names: Names) -> Result<Papers, No> {
        let (from, to) = (names.old.replace(':', "/"), names.new.replace(':', "/"));
        let mut out = Papers {
            moves: Vec::new(),
            ends: HashMap::new(),
            count: 0,
        };
        for folder in document_folders(book) {
            let top = path::normalize(&path::join(path::dirname(&self.root()), &folder));
            let (old, new) = (format!("{top}/{from}"), format!("{top}/{to}"));
            let mine = book.documents.iter().map(|(_, f)| f);
            let mine: Vec<(&String, &str)> = mine
                .filter_map(|f| Some((f, f.strip_prefix(&old)?)))
                .filter(|(_, rest)| rest.starts_with('/'))
                .collect();
            if mine.is_empty() || out.moves.iter().any(|(f, _)| *f == old) {
                continue;
            }
            // a disk that takes `BANK` and `Bank` for one: the folder itself gets the other name
            let real = |p: &str| std::fs::canonicalize(p).ok();
            let one = cfg!(not(target_family = "wasm"))
                && real(&new).is_some()
                && real(&new) == real(&old);
            if one && path::dirname(&old) != path::dirname(&new) {
                return Err(No::Wrong(format!(
                    "{} {}",
                    self.w().file_there,
                    short(book, &new)
                )));
            }
            if one {
                out.moves.push((old, new));
            }
            for (file, rest) in mine {
                let at = format!("{top}/{to}{rest}");
                if out
                    .ends
                    .insert(format!("{from}{rest}"), format!("{to}{rest}"))
                    .is_none()
                    || !one
                {
                    out.count += 1;
                }
                if one || out.moves.iter().any(|(f, _)| f == file) {
                    continue;
                }
                if std::fs::symlink_metadata(&at).is_ok() {
                    return Err(No::Wrong(format!(
                        "{} {}",
                        self.w().file_there,
                        short(book, &at)
                    )));
                }
                out.moves.push((file.clone(), at));
            }
        }
        // in a browser some may not be there yet: all that are needed are asked for at once
        let mut missing = None;
        for (f, _) in &out.moves {
            let read = std::fs::metadata(f).and_then(|m| {
                if m.is_file() && m.len() > 0 {
                    std::fs::File::open(f)?.read_exact(&mut [0])?;
                }
                Ok(())
            });
            missing = missing.or(read.err().map(|e| format!("{}: {e}", short(book, f))));
        }
        missing.map_or(Ok(out), |e| Err(No::Wrong(e)))
    }

    pub fn rename(&self, v: &Value) -> Done {
        let (book, w) = (self.book(), self.w());
        let names = Names {
            old: text(v, "account"),
            new: text(v, "to").trim(),
        };
        let all = terms::accounts(&book.ledger.directives);
        let known = |a: &str| all.iter().find(|x| x.name == a);
        if known(names.old).is_none() {
            return Err(No::NotThere);
        }
        if names.old == names.new {
            return Err(No::Wrong(w.nothing_to_change.to_owned()));
        }
        let roots = book.ledger.options.root_names();
        let below = |r: &&str| names.new.strip_prefix(*r).is_some_and(|x| x.len() > 1);
        if !roots.iter().any(below)
            || !opens(&format!("2020-01-01 open {}\n", names.new), names.new)
        {
            return Err(No::Wrong(w.bad_account.to_owned()));
        }
        let children = |a: &String| {
            a.strip_prefix(names.old)
                .is_some_and(|r| r.starts_with(':'))
        };
        if names.of(names.new).is_some() && book.accounts.iter().any(children) {
            // each of those under it would go one further down too
            return Err(No::Wrong(w.under_itself.to_owned()));
        }

        // of two that become one, the other's `open` stays, from the first day either has
        let mut edits: BTreeMap<usize, Vec<TextEdit>> = BTreeMap::new();
        let mut merged = Vec::new();
        let at = |i: usize| {
            let (_, file, span, _) = entry_source(&book, book.ids[i]?)?;
            let n = book.ledger.files.iter().position(|f| f.path == file)?;
            Some((n, span))
        };
        for mine in &all {
            let Some(theirs) = names.of(mine.name).filter(|n| names.of(n).is_none()) else {
                continue;
            };
            let Some(theirs) = known(&theirs) else {
                continue;
            };
            merged.push(theirs.name);
            let gone = |a: &Account| [Some(a.entry), a.closed.map(|(i, _)| i)];
            for i in gone(mine).into_iter().flatten() {
                let (n, span) = at(i).ok_or(No::NotThere)?;
                let src = &book.ledger.files[n].text;
                edits.entry(n).or_default().push(intent::delete(src, span));
            }
            if mine.opened < theirs.opened {
                let (n, span) = at(theirs.entry).ok_or(No::NotThere)?;
                let src = &book.ledger.files[n].text;
                let len = src[span.start..]
                    .find(char::is_whitespace)
                    .ok_or(No::NotThere)?;
                let day = TextEdit::replace(span.start..span.start + len, mine.opened.to_string());
                edits.entry(n).or_default().push(day);
            }
        }

        let papers = self.papers(&book, names)?;
        let (mut new, mut places) = (Vec::new(), 0);
        let mut left = Vec::new();
        for (n, f) in book.ledger.files.iter().enumerate() {
            let first = edits.remove(&n).unwrap_or_default();
            places += first.len();
            let mut now = apply(&f.text, &first);
            let texts = in_texts(&now, names, &papers.ends);
            places += texts.len();
            now = apply(&now, &texts);
            let lines = intent::rename_account(&now, names.old, names.new, style(&book));
            places += lines.len();
            now = apply(&now, &lines);
            // texts that say more than the name aren't touched
            for t in lex(FileId(0), &now) {
                if t.kind == TokenKind::String && !names.found(t.text(&now)).is_empty() {
                    let line = now[..t.span.start as usize].matches('\n').count() + 1;
                    left.push(format!("{}:{line}", short(&book, &f.path)));
                }
            }
            if *now != *f.text {
                new.push((f.path.clone(), now));
            }
        }

        let mut beside = Vec::new();
        let shared = book.shared();
        if let Some(why) = &shared.broken {
            return Err(No::Wrong(format!("{} {why}", w.bad_settings)));
        }
        if let Some(now) = shared.changed(|all| in_settings(all, names)) {
            if !names.found(&now).is_empty() {
                left.push(FILE.to_owned());
            }
            beside.push(Write {
                path: shared.path.clone(),
                was: shared.text.clone(),
                now,
            });
        } else if shared
            .text
            .as_ref()
            .is_some_and(|t| !names.found(t).is_empty())
        {
            left.push(FILE.to_owned());
        }
        if let Some(file) = config_path(&book)
            && let Ok(was) = std::fs::read_to_string(&file)
        {
            let now = in_toml(&was, names);
            if !names.found(&now).is_empty() {
                left.push(short(&book, &file));
            }
            if now != was {
                if run::parse(&was).is_ok() {
                    run::parse(&now)
                        .map_err(|e| No::Wrong(format!("{}: {e}", short(&book, &file))))?;
                }
                beside.push(Write {
                    path: file,
                    was: Some(was),
                    now,
                });
            }
        }

        if v["look"] == true {
            let count = |s: &str, n: &[usize]| {
                n.iter()
                    .fold(s.to_owned(), |s, n| s.replacen("{}", &n.to_string(), 1))
            };
            let mut said = Vec::new();
            if !merged.is_empty() {
                said.push(format!("{} {}", w.will_merge, merged.join(", ")));
            }
            said.push(count(w.places_change, &[places, new.len()]));
            if papers.count > 0 {
                said.push(count(w.documents_move, &[papers.count]));
            }
            if !beside.is_empty() {
                let all: Vec<String> = beside.iter().map(|b| short(&book, &b.path)).collect();
                said.push(format!("{} {}", w.also_change, all.join(", ")));
            }
            if !left.is_empty() {
                left.dedup();
                said.push(format!("{} {}", w.name_stays, left.join(", ")));
            }
            return Ok(json!({"said": said, "merge": !merged.is_empty()}));
        }
        let more = More {
            beside,
            moves: papers.moves,
            said: &|m| names.said(m),
        };
        let mut done = self.write_more(&book, new, Some(v["force"] == true), more)?;
        done["to"] = account_path(names.new).into();
        Ok(done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const N: Names = Names {
        old: "Assets:Bank",
        new: "Assets:Bank:Main",
    };

    #[test]
    fn a_name_is_a_word_of_its_own() {
        let t =
            "Assets:Bank Assets:Bank2 Assets:Bank:X XAssets:Bank Assets:Bank:Main 'Assets:Bank'";
        assert_eq!(N.found(t), [0, 25, 70]);
        assert_eq!(N.said("no 'Assets:Bank'"), "no 'Assets:Bank:Main'");
        assert_eq!(N.of("Assets:Bank-2"), None);
    }

    #[test]
    fn texts_that_are_the_name() {
        let src = "2026-01-01 custom \"x\" \"Assets:Bank\" \"see Assets:Bank\"\n  from: \"Assets:Bank:A\"\n  paper: \"p/Assets/Bank/a.pdf\"\n2026-01-02 * \"Assets:Bank\"\n2026-01-03 document Assets:Bank \"Assets/Bank/a.pdf\"\n";
        let moved = HashMap::from([("Assets/Bank/a.pdf".into(), "Assets/Bank/Main/a.pdf".into())]);
        assert_eq!(
            apply(src, &in_texts(src, N, &moved)),
            "2026-01-01 custom \"x\" \"Assets:Bank:Main\" \"see Assets:Bank\"\n  from: \"Assets:Bank:Main:A\"\n  paper: \"p/Assets/Bank/Main/a.pdf\"\n2026-01-02 * \"Assets:Bank\"\n2026-01-03 document Assets:Bank \"Assets/Bank/Main/a.pdf\"\n"
        );
    }

    #[test]
    fn importers_and_settings() {
        let toml = "# \"Assets:Bank\"\naccount = \"Assets:Bank\" # Assets:Bank\nset = { account = 'Assets:Bank:A', to = \"in Assets:Bank\" }\n";
        assert_eq!(
            in_toml(toml, N),
            "# \"Assets:Bank\"\naccount = \"Assets:Bank:Main\" # Assets:Bank\nset = { account = 'Assets:Bank:Main:A', to = \"in Assets:Bank\" }\n"
        );
        let n = Names {
            old: "Expenses:Eat",
            new: "Expenses:Food",
        };
        let Value::Object(mut all) = json!({
            "rules": [{"account": "Expenses:Eat:Out", "file": "x"}],
            "templates_pinned": ["a|b|c|Expenses:Eat|CNY", "Expenses:Eat|x"],
            "balance_exclude": ["Expenses:Eat", "Expenses:Food"],
            "categories": {"icons": {"Expenses:Eat": "a", "Expenses:Food": "b", "Expenses:Eat:Out": "c"}, "order": {"Expenses": ["Expenses:Food", "Expenses:Eat"]}},
            "own": "Expenses:Eat",
        }) else {
            unreachable!()
        };
        in_settings(&mut all, n);
        assert_eq!(
            Value::Object(all),
            json!({
                "rules": [{"account": "Expenses:Food:Out", "file": "x"}],
                "templates_pinned": ["a|b|c|Expenses:Food|CNY", "Expenses:Eat|x"],
                "balance_exclude": ["Expenses:Food"],
                "categories": {"icons": {"Expenses:Food": "b", "Expenses:Food:Out": "c"}, "order": {"Expenses": ["Expenses:Food"]}},
                "own": "Expenses:Eat",
            })
        );
    }
}
