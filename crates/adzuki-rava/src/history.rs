//! The history page (docs/planning.md): the commits that changed the ledger, what differs between two versions of it,
//! and the changes to one entry. Read with git, which writes nothing; the backup is made for the browser to keep.

use adzuki_engine::{EntryId, FsSource, Parsed, Stage};
use adzuki_history::{
    Change, Commit, Compared, Entry, Repo, backup, compare, history, lines, load_at,
};
use askama::Template;

use crate::Response;
use crate::book::Book;
use crate::edit::{entry_source, short};
use crate::forms::editor_href;
use crate::page::{Amount, Ask, Rows, Shell, html};
use crate::url;
use crate::words::Words;

pub const BACKUP: &str = "/backup.zip";
const PATH: &str = "/history/";
/// Commits to a page.
const PAGE: usize = 50;
/// The most entries shown of one comparison.
const MOST: usize = 500;
/// `before` when there is nothing before: the first commit's parent.
const NOTHING: &str = "-";

/// An entry that differs, its lines marked `-`, `+` or as in both.
struct Shown {
    word: &'static str,
    class: &'static str,
    place: String,
    href: Option<String>,
    lines: Vec<(&'static str, char, String)>,
}

struct Moved {
    account: String,
    href: Option<String>,
    before: Amount,
    after: Amount,
    by: String,
}

struct Version {
    href: String,
    date: String,
    author: String,
    subject: String,
    current: bool,
}

struct Stepped {
    commit: Option<(String, Commit)>,
    shown: Shown,
}

#[derive(Template)]
#[template(path = "history.html")]
struct HistoryPage<'a> {
    w: &'a Words,
    shell: Shell<'a>,
    /// Why there is no history.
    problem: Option<String>,
    /// One entry's changes, instead of the ledger's.
    steps: Option<Vec<Stepped>>,
    heading: String,
    /// What isn't committed yet, in the list of versions, and whether it is what is shown.
    open: Option<String>,
    open_now: bool,
    versions: Vec<Version>,
    newer: Option<String>,
    older: Option<String>,
    entries: Vec<Shown>,
    more: usize,
    balances: Option<Vec<Moved>>,
    unread: Vec<String>,
    /// Compares the commit shown with the files as they are.
    since: Option<String>,
    backup: String,
    missing: Vec<String>,
}

fn shown(book: &Book, w: &Words, c: &Change, ask: Option<&Ask>) -> Shown {
    let (word, class) = match (&c.before, &c.after) {
        (None, _) => (w.entry_added, "added"),
        (_, None) => (w.entry_deleted, "deleted"),
        _ => (w.entry_changed, "changed"),
    };
    let text = |e: &Option<Entry>| e.as_ref().map_or(String::new(), |e| e.text.clone());
    let (a, b) = (text(&c.before), text(&c.after));
    let e = c.after.as_ref().or(c.before.as_ref());
    // its place is where the editor finds it only in the files as they are
    let href = |a: &Ask| {
        Some(editor_href(
            book,
            a,
            &c.after.as_ref()?.file,
            c.after.as_ref()?.line,
        ))
    };
    Shown {
        word,
        class,
        place: e.map_or(String::new(), |e| {
            format!("{}:{}", short(book, &e.file), e.line)
        }),
        href: ask.and_then(href),
        lines: (lines(&a, &b).into_iter())
            .map(|(mark, l)| {
                let class = match mark {
                    '-' => "gone",
                    '+' => "new",
                    _ => "",
                };
                (class, mark, l.to_owned())
            })
            .collect(),
    }
}

/// What the address asks to compare: the two sides, and the commit chosen in the list.
struct Sides {
    before: Option<Parsed>,
    after: Option<Parsed>,
    commit: Option<Commit>,
}

fn sides(
    repo: &Repo,
    root: &str,
    disk: &Parsed,
    query: &str,
    latest: Option<&Commit>,
) -> Result<(Sides, Compared), String> {
    let nothing = Parsed::default();
    let done = |s: Sides| {
        let before = s.before.as_ref().unwrap_or(&nothing);
        let c = compare(before, s.after.as_ref().unwrap_or(disk));
        (s, c)
    };
    // a commit before the ledger was there has nothing of it
    let at = |id: &str| load_at(repo, root, id).ok();
    let one = |c: &Commit| {
        done(Sides {
            before: repo.parent(&c.id).and_then(|p| at(&p)),
            after: Some(at(&c.id).unwrap_or_default()),
            commit: Some(c.clone()),
        })
    };
    let asked = url::get(query, "commit");
    if !asked.is_empty() {
        let id = repo.commit(&asked)?;
        let c = repo.log_one(&id)?;
        return Ok(one(&c));
    }
    let (before, after) = (url::get(query, "before"), url::get(query, "after"));
    if !before.is_empty() {
        let before = match &*before {
            NOTHING => None,
            b => at(&repo.commit(b)?),
        };
        let after = match &*after {
            "" => None,
            a => Some(at(&repo.commit(a)?).unwrap_or_default()),
        };
        return Ok(done(Sides {
            before,
            after,
            commit: None,
        }));
    }
    let Some(latest) = latest else {
        return Ok(done(Sides {
            before: None,
            after: None,
            commit: None,
        }));
    };
    // what isn't committed yet, or else the last commit
    let open = done(Sides {
        before: at("HEAD"),
        after: None,
        commit: None,
    });
    if open.1.entries.is_empty() && url::get(query, "files").is_empty() {
        return Ok(one(latest));
    }
    Ok(open)
}

/// The repository, the ledger's path in it, and the ledger as the disk has it if that is another path than the book's.
fn open(book: &Book) -> Result<(Repo, String, Option<Parsed>), String> {
    let own = book.ledger.files.first().map_or("", |f| f.path.as_str());
    let (repo, root) = Repo::of(own)?;
    let again = (root != own).then(|| adzuki_engine::load(&root, &FsSource, Stage::Full));
    Ok((repo, root, again))
}

pub fn render(book: &Book, w: &Words, shell: Shell, ask: &Ask, query: &str) -> Response {
    let kept = backup::contents(&book.ledger);
    let mut page = HistoryPage {
        w,
        shell,
        problem: None,
        steps: None,
        heading: String::new(),
        open: None,
        open_now: false,
        versions: Vec::new(),
        newer: None,
        older: None,
        entries: Vec::new(),
        more: 0,
        balances: None,
        unread: Vec::new(),
        since: None,
        backup: format!("{}{BACKUP}", ask.base),
        missing: kept.missing.iter().map(|m| short(book, m)).collect(),
    };
    let mut status = 200;
    let id = url::get(query, "entry");
    let filled = match open(book) {
        Err(_) => Err(w.no_history.to_owned()),
        Ok((repo, root, again)) => {
            let disk = again.as_ref().unwrap_or(&book.ledger);
            if id.is_empty() {
                fill(&mut page, book, ask, query, (&repo, &root, disk))
            } else {
                one_entry(&mut page, book, ask, &id, &repo, disk)
            }
        }
    };
    if let Err(e) = filled {
        status = if e == w.no_history { 200 } else { 400 };
        page.problem = Some(e);
    }
    html(status, &page)
}

fn link(ask: &Ask, more: &[(&str, &str)]) -> String {
    ask.link(PATH, more)
}

fn one_entry(
    page: &mut HistoryPage,
    book: &Book,
    ask: &Ask,
    id: &str,
    repo: &Repo,
    disk: &Parsed,
) -> Result<(), String> {
    let w = page.w;
    let found = id.parse().ok().map(EntryId);
    let found = found.and_then(|id| entry_source(book, id));
    let (i, file, ..) = found.ok_or("Not found")?;
    let line = book.ledger.directives[i].meta.line;
    // the same file, by its place among the ledger's, when its path is another
    let at = book.ledger.files.iter().position(|f| f.path == file);
    let file = at.and_then(|i| disk.files.get(i)).map_or(file, |f| &f.path);
    let files: Vec<(&str, &str)> = (disk.files.iter()).map(|f| (&*f.path, &*f.text)).collect();
    let steps = history(repo, &files, file, line)?;
    page.heading = format!("{}:{line}", short(book, file));
    page.steps = Some(
        (steps.into_iter())
            .map(|s| Stepped {
                shown: shown(book, w, &s.change, None),
                commit: s.commit.map(|c| (link(ask, &[("commit", &c.id)]), c)),
            })
            .collect(),
    );
    Ok(())
}

fn fill(
    page: &mut HistoryPage,
    book: &Book,
    ask: &Ask,
    query: &str,
    (repo, root, disk): (&Repo, &str, &Parsed),
) -> Result<(), String> {
    let w = page.w;
    let files: Vec<&str> = disk.files.iter().map(|f| &*f.path).collect();
    let skip = ask.page.max(1) - 1;
    let mut log = repo.log(&files, skip * PAGE, PAGE + 1)?;
    let more = log.len() > PAGE;
    log.truncate(PAGE);
    let (sides, d) = sides(repo, root, disk, query, log.first())?;
    let own = sides.commit.as_ref().map(|c| c.id.clone());
    page.heading = match &sides.commit {
        Some(c) => c.subject.clone(),
        None if sides.after.is_none() && url::get(query, "before").is_empty() => {
            w.uncommitted.to_owned()
        }
        None => w.between_versions.to_owned(),
    };
    let here = |n: usize| {
        let n = n.to_string();
        let mut more = vec![("page", n.as_str())];
        more.extend(own.as_deref().map(|c| ("commit", c)));
        link(ask, &more)
    };
    page.newer = (skip > 0).then(|| here(skip));
    page.older = more.then(|| here(skip + 2));
    let at = (skip + 1).to_string();
    page.open = (skip == 0).then(|| link(ask, &[("files", "1")]));
    page.open_now = own.is_none() && sides.after.is_none() && url::get(query, "before").is_empty();
    page.since = own.as_deref().map(|c| link(ask, &[("before", c)]));
    page.versions = (log.iter())
        .map(|c| Version {
            href: link(ask, &[("page", &at), ("commit", &c.id)]),
            date: c.date.clone(),
            author: c.author.clone(),
            subject: c.subject.clone(),
            current: own.as_ref() == Some(&c.id),
        })
        .collect();
    page.more = d.entries.len().saturating_sub(MOST);
    let on_disk = sides.after.is_none().then_some(ask);
    page.entries = (d.entries.iter().take(MOST))
        .map(|c| shown(book, w, c, on_disk))
        .collect();
    let mut unread: Vec<String> = d.unread.concat();
    unread.sort();
    unread.dedup();
    page.unread = unread.iter().map(|f| short(book, f)).collect();
    let rows = Rows::plain(book, w, ask);
    page.balances = d.balances.map(|all| {
        (all.into_iter())
            .map(|b| {
                let turn = rows.turned(rows.credit(&b.account));
                let n = |n: adzuki_core::Decimal| if turn { -n } else { n };
                Moved {
                    href: rows.href(&b.account),
                    before: rows.amount(n(b.before), &b.currency),
                    after: rows.amount(n(b.after), &b.currency),
                    by: rows.signed(n(b.after - b.before), &b.currency),
                    account: b.account,
                }
            })
            .collect()
    });
    Ok(())
}

/// The ledger as a zip file to keep.
pub fn download(book: &Book, today: adzuki_core::Date) -> Response {
    let c = backup::contents(&book.ledger);
    let root = book.ledger.files.first().map_or("", |f| f.path.as_str());
    let name = root.rsplit('/').next().unwrap_or("ledger");
    let name = name.rsplit_once('.').map_or(name, |(n, _)| n);
    match backup::bytes(&c) {
        Ok(b) => Response::new(200, "application/zip", b).named(&format!("{name}-{today}.zip")),
        Err(e) => Response::text(500, &e),
    }
}
