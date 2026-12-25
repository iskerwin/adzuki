//! The sync page: what isn't committed or sent, file by file, and sending it ([`adzuki_history::sync`]). Programs
//! can't ask for it: it isn't in the API.

use std::collections::BTreeSet;

use adzuki_history::sync::{Kind, Open, Status, Stopped};
use adzuki_history::{Repo, backup};
use askama::Template;
use serde_json::{Value, json};

use crate::Response;
use crate::book::Book;
use crate::edit::{Desk, Done, No, text};
use crate::page::{Ask, Shell, html};
use crate::words::Words;

/// Lines shown of one file, and files whose lines are shown.
const LINES: usize = 400;
const FILES: usize = 60;

struct File {
    name: String,
    word: &'static str,
    class: &'static str,
    mark: String,
    /// Of the ledger: chosen to begin with, and its lines open.
    own: bool,
    lines: Vec<(&'static str, String)>,
    /// Lines left out.
    more: usize,
    binary: bool,
}

#[derive(Template)]
#[template(path = "sync.html")]
struct SyncPage<'a> {
    w: &'a Words,
    shell: Shell<'a>,
    problem: Option<&'a str>,
    branch: String,
    /// The branch it is sent to.
    to: Option<String>,
    ahead: usize,
    behind: usize,
    files: Vec<File>,
    history: String,
}

fn repo(book: &Book) -> Option<(Repo, String)> {
    let own = book.ledger.files.first().map_or("", |f| f.path.as_str());
    Repo::of(own).ok()
}

/// The ledger's own files, documents and import configuration, as git names them.
fn own_files(book: &Book, repo: &Repo) -> BTreeSet<String> {
    let c = backup::contents(&book.ledger);
    let name = |f: &String| {
        // the folder may be reached through a link
        let real = || std::fs::canonicalize(f).ok()?.to_str().map(str::to_owned);
        match repo.inside(f) {
            Some(n) => Some(n.to_owned()),
            None => Some(repo.inside(&real()?)?.to_owned()),
        }
    };
    c.files.iter().chain(&c.missing).filter_map(name).collect()
}

/// The lines of a diff that say something: from the first `@@` on, as many as are shown.
fn lines(diff: &str) -> (Vec<(&'static str, String)>, usize) {
    let all = diff.lines().skip_while(|l| !l.starts_with("@@"));
    let mut out: Vec<(&'static str, String)> = Vec::new();
    let mut more = 0;
    for l in all {
        if out.len() == LINES {
            more += 1;
            continue;
        }
        let (class, l) = match l.as_bytes().first() {
            // where the lines are says nothing the next ones don't
            Some(b'@') if out.is_empty() => continue,
            Some(b'@') => ("apart", "⋯".to_owned()),
            Some(b'+') => ("new", format!("+ {}", &l[1..])),
            Some(b'-') => ("gone", format!("- {}", &l[1..])),
            Some(b'\\') => continue,
            _ => ("", format!("  {}", l.get(1..).unwrap_or(""))),
        };
        out.push((class, l));
    }
    (out, more)
}

fn files(book: &Book, w: &Words, repo: &Repo, s: &Status) -> Result<Vec<File>, String> {
    let own = own_files(book, repo);
    let mut all: Vec<&Open> = s.files.iter().collect();
    // the ledger's first
    all.sort_by_key(|f| !own.contains(&f.name));
    let marks = repo.marks(&all)?;
    let one = |(i, (f, mark)): (usize, (&Open, String))| {
        let diff = if i < FILES {
            repo.diff(f)?
        } else {
            String::new()
        };
        let (lines, more) = lines(&diff);
        let (word, class) = match f.kind {
            Kind::Added => (w.entry_added, "added"),
            Kind::Changed => (w.entry_changed, "changed"),
            Kind::Deleted => (w.entry_deleted, "deleted"),
        };
        Ok(File {
            own: own.contains(&f.name),
            name: f.name.clone(),
            word,
            class,
            mark,
            binary: lines.is_empty() && diff.contains("\nBinary files "),
            lines,
            more,
        })
    };
    all.into_iter().zip(marks).enumerate().map(one).collect()
}

pub fn render(book: &Book, w: &Words, shell: Shell, ask: &Ask) -> Response {
    let mut page = SyncPage {
        w,
        shell,
        problem: None,
        branch: String::new(),
        to: None,
        ahead: 0,
        behind: 0,
        files: Vec::new(),
        history: ask.link("/history/", &[("files", "1")]),
    };
    let Some((repo, _)) = repo(book) else {
        page.problem = Some(w.sync_no_git);
        return html(200, &page);
    };
    let read = repo.status().and_then(|s| {
        let files = files(book, w, &repo, &s)?;
        Ok((s, files))
    });
    let (s, files) = match read {
        Ok(r) => r,
        Err(e) => {
            page.problem = Some(&e);
            return html(500, &page);
        }
    };
    page.files = files;
    page.problem = match &s {
        s if s.unfinished => Some(w.sync_unfinished),
        s if s.branch.is_none() => Some(w.sync_no_branch),
        _ => None,
    };
    page.branch = s.branch.unwrap_or_default();
    if let Some(u) = s.upstream {
        page.to = Some(u.name);
        page.ahead = u.ahead;
        page.behind = u.behind;
    }
    html(200, &page)
}

impl Desk<'_> {
    pub fn sync(&self, v: &Value) -> Done {
        let w = self.w();
        let book = self.book();
        let (repo, _) = repo(&book).ok_or_else(|| No::Wrong(w.sync_no_git.to_owned()))?;
        let stopped = |s: Stopped| {
            No::Wrong(match s {
                Stopped::Unfinished => w.sync_unfinished.to_owned(),
                Stopped::Behind => w.sync_behind.to_owned(),
                Stopped::Apart => w.sync_apart.to_owned(),
                Stopped::Changed(f) => format!("{} {f}", w.sync_changed),
                Stopped::NotSent(e) => format!("{} {e}", w.sync_not_sent),
                Stopped::Git(e) => e,
            })
        };
        match text(v, "do") {
            "fetch" => {
                let s = repo.fetch().map_err(stopped)?;
                let u = s.upstream.map(|u| (u.ahead, u.behind)).unwrap_or_default();
                Ok(json!({"ahead": u.0, "behind": u.1}))
            }
            "pull" => {
                let r = repo.pull().map_err(stopped)?;
                let query = r.map(|(a, b)| format!("before={a}&after={b}"));
                Ok(json!({"query": query}))
            }
            "send" => {
                let none = Vec::new();
                let files = v["files"].as_array().unwrap_or(&none);
                let files: Vec<(String, String)> = (files.iter())
                    .map(|f| (text(f, "name").to_owned(), text(f, "mark").to_owned()))
                    .collect();
                let typed = text(v, "message").trim();
                let message = match (typed, &files[..]) {
                    ("", [(one, _)]) => format!("Update {one}"),
                    ("", all) => format!("Update {} files", all.len()),
                    (m, _) => m.to_owned(),
                };
                let sent = repo.send(&files, &message).map_err(stopped)?;
                Ok(json!({"sent": sent}))
            }
            _ => Err(No::NotThere),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::lines;

    #[test]
    fn a_diff_without_its_head() {
        let diff = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,2 +1,2 @@ x\n one\n-two\n+zwei\n\\ No newline at end of file\n@@ -9 +9 @@\n-é\n";
        let (all, more) = lines(diff);
        let told: Vec<&str> = all.iter().map(|(_, l)| &**l).collect();
        assert_eq!(told, ["  one", "- two", "+ zwei", "⋯", "- é"]);
        assert_eq!(more, 0);
        let long = format!("@@\n{}", "+x\n".repeat(500));
        assert_eq!(lines(&long).1, 100);
    }
}
