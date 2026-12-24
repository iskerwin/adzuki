//! One entry through the commits: each change to it, back to where it was added; and the commit each entry of a file
//! was last touched by.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;

use adzuki_engine::FileSource;

use crate::compare::{Change, Entry, changes, entries, plain};
use crate::git::{self, Commit, Repo, run};
use crate::source::GitSource;

/// A change to the entry; `commit` is `None` for what isn't committed yet.
#[derive(Clone, Debug)]
pub struct Step {
    pub commit: Option<Commit>,
    pub change: Change,
}

/// The most commits looked through.
const MOST: usize = 5000;

type Files = [(String, String)];

fn texts(all: &Files) -> Vec<(&str, &str)> {
    all.iter().map(|(f, t)| (&**f, &**t)).collect()
}

/// How often `text`, whole lines, is in `all` as an entry of its own: not as the first lines of a longer one.
fn times(all: &str, text: &str) -> usize {
    let ends = |rest: &str| {
        let next = rest.lines().find(|l| !l.trim().is_empty());
        next.is_none_or(|l| !l.starts_with([' ', '\t']))
    };
    let at_start = |i: usize| i == 0 || all.as_bytes()[i - 1] == b'\n';
    all.match_indices(text)
        .filter(|(i, _)| at_start(*i) && ends(&all[i + text.len()..]))
        .count()
}

/// What became of `now` between two versions of some files.
enum Was {
    /// The same, perhaps elsewhere or formatted differently.
    Same(Entry),
    Changed(Box<Change>),
}

fn step(now: &Entry, old: &Files, new: &Files) -> Was {
    // as it was in its own file: the usual case, seen without parsing
    let count = |side: &Files| {
        let own = side.iter().find(|(f, _)| *f == now.file);
        own.map_or(0, |(_, t)| times(t, &now.text))
    };
    let n = count(new);
    if n > 0 && n == count(old) {
        return Was::Same(now.clone());
    }
    let key = plain(&now.text);
    let made = changes(&texts(old), &texts(new));
    let hit = made
        .into_iter()
        .find(|c| (c.after.as_ref()).is_some_and(|e| e.file == now.file && plain(&e.text) == key));
    if let Some(c) = hit {
        return Was::Changed(Box::new(c));
    }
    let was = old.iter().flat_map(|(f, t)| entries(f, t));
    let mut was: Vec<Entry> = was.filter(|e| plain(&e.text) == key).collect();
    // where it was before, if there are several: in the same file
    was.sort_by_key(|e| e.file != now.file);
    Was::Same(was.into_iter().next().unwrap_or_else(|| now.clone()))
}

/// The changes to the entry `line` of `file` is in, the latest first. `files` are the ledger's as they are on disk,
/// `(path, text)`, at the paths [`Repo::of`] gives.
pub fn history(
    repo: &Repo,
    files: &[(&str, &str)],
    file: &str,
    line: u32,
) -> Result<Vec<Step>, String> {
    let text = (files.iter().find(|(f, _)| *f == file)).map(|(_, t)| *t);
    let text = text.ok_or_else(|| format!("{file} is not a file of the ledger"))?;
    let mut now = (entries(file, text).into_iter())
        .find(|e| {
            let lines = u32::try_from(e.text.lines().count()).unwrap_or(u32::MAX);
            (e.line..e.line.saturating_add(lines)).contains(&line)
        })
        .ok_or_else(|| format!("no entry at {file}:{line}"))?;
    if repo.inside(file).is_none() {
        return Err(format!("{file} is outside the repository"));
    }
    let mut out = Vec::new();
    let mut names: BTreeSet<String> = files.iter().map(|(f, _)| (*f).to_owned()).collect();

    // what isn't committed yet
    let Ok(head) = repo.commit("HEAD") else {
        let change = Change {
            before: None,
            after: Some(now),
        };
        return Ok(vec![Step {
            commit: None,
            change,
        }]);
    };
    let at_head = GitSource::new(repo, &head)?;
    let gone = (at_head.names()).filter(|f| !names.contains(*f) && !Path::new(f).exists());
    // a file no longer there may be one renamed
    let old: Vec<(String, String)> = (names.iter().chain(gone))
        .filter_map(|f| Some((f.clone(), at_head.read(f).ok()?)))
        .collect();
    let new: Vec<(String, String)> = (files.iter())
        .map(|(f, t)| ((*f).to_owned(), (*t).to_owned()))
        .collect();
    match step(&now, &old, &new) {
        Was::Same(e) => now = e,
        Was::Changed(change) => {
            let before = change.before.clone();
            out.push(Step {
                commit: None,
                change: *change,
            });
            let Some(e) = before else { return Ok(out) };
            now = e;
        }
    }

    let mut objects = Texts::new(repo)?;
    let mut from = head;
    let mut left = MOST;
    'again: loop {
        names.insert(now.file.clone());
        let all: Vec<&str> = names.iter().map(String::as_str).collect();
        for c in repo.log_from(&from, &all, 0, left)? {
            left -= 1;
            if !c.files.contains(&now.file) {
                continue;
            }
            let parent = format!("{}^1", c.id);
            let mut was = step(
                &now,
                &objects.all(&parent, &c.files),
                &objects.all(&c.id, &c.files),
            );
            if matches!(&was, Was::Changed(change) if change.before.is_none()) {
                // new to the files the ledger has today: it may come from one it had
                let every = repo.changed(&c.id)?;
                was = step(
                    &now,
                    &objects.all(&parent, &every),
                    &objects.all(&c.id, &every),
                );
            }
            match was {
                Was::Same(e) => now = e,
                Was::Changed(change) => {
                    let before = change.before.clone();
                    out.push(Step {
                        commit: Some(c.clone()),
                        change: *change,
                    });
                    let Some(e) = before else { return Ok(out) };
                    now = e;
                }
            }
            if !names.contains(&now.file) {
                let Some(p) = repo.parent(&c.id) else {
                    return Ok(out);
                };
                from = p;
                continue 'again;
            }
        }
        return Ok(out);
    }
}

/// Files' texts at commits, through one process.
pub struct Texts {
    repo: Repo,
    objects: crate::source::Objects,
}

impl Texts {
    pub fn new(repo: &Repo) -> Result<Self, String> {
        Ok(Self {
            repo: repo.clone(),
            objects: crate::source::Objects::new(repo)?,
        })
    }

    /// Those of `files` the commit has, as text.
    fn all(&mut self, commit: &str, files: &[String]) -> Vec<(String, String)> {
        (files.iter())
            .filter_map(|f| Some((f.clone(), self.get(commit, f)?)))
            .collect()
    }

    pub fn get(&mut self, commit: &str, file: &str) -> Option<String> {
        let name = self.repo.inside(file)?;
        // the process reads a name to the end of the line
        if name.contains('\n') {
            return None;
        }
        String::from_utf8(self.objects.get(&format!("{commit}:{name}")).ok()?).ok()
    }
}

/// An entry and the commit that last touched one of its lines; `None` for one with a line not committed yet.
#[derive(Clone, Debug)]
pub struct Blamed {
    pub entry: Entry,
    pub commit: Option<Commit>,
}

/// Every entry of `file` as it is on disk, with who touched it last.
pub fn blame(repo: &Repo, file: &str, text: &str) -> Result<Vec<Blamed>, String> {
    let name = (repo.inside(file)).ok_or_else(|| format!("{file} is outside the repository"))?;
    if repo.commit("HEAD").is_err() || Texts::new(repo)?.get("HEAD", file).is_none() {
        let none = |entry| Blamed {
            entry,
            commit: None,
        };
        return Ok(entries(file, text).into_iter().map(none).collect());
    }
    let args = [
        "blame",
        "--porcelain",
        "-w",
        "--no-textconv",
        "--no-progress",
        "--",
        name,
    ];
    let out = run(&repo.top, &args)?;
    let out = String::from_utf8_lossy(&out);
    let mut commits: HashMap<String, (i64, Commit)> = HashMap::new();
    let mut lines: Vec<String> = Vec::new();
    let mut id = String::new();
    for l in out.lines() {
        if l.starts_with('\t') {
            lines.push(id.clone());
            continue;
        }
        let (key, value) = l.split_once(' ').unwrap_or((l, ""));
        if key.len() >= 40 && key.bytes().all(|b| b.is_ascii_hexdigit()) {
            id = key.to_owned();
            continue;
        }
        let (when, c) = commits.entry(id.clone()).or_insert_with(|| {
            let c = Commit {
                id: id.clone(),
                author: String::new(),
                date: String::new(),
                subject: String::new(),
                files: Vec::new(),
            };
            (0, c)
        });
        match key {
            "author" => c.author = value.to_owned(),
            "summary" => c.subject = value.to_owned(),
            "author-time" => *when = value.parse().unwrap_or(0),
            "author-tz" => c.date = local_day(*when, value),
            _ => {}
        }
    }
    // by their order, not their dates, which a rebase or a wrong clock leaves out of order
    let order = git::text(&repo.top, &["rev-list", "--topo-order", "HEAD"])?;
    let place: HashMap<&str, usize> = order.lines().enumerate().map(|(i, id)| (id, i)).collect();
    let of = |e: &Entry| {
        let from = e.line.saturating_sub(1) as usize;
        let own = lines.iter().skip(from).take(e.text.lines().count());
        let own: Vec<&String> = own.collect();
        if own.is_empty() || own.iter().any(|id| id.bytes().all(|b| b == b'0')) {
            return None;
        }
        let last = own.into_iter().filter_map(|id| commits.get(id));
        last.min_by_key(|(_, c)| place.get(&*c.id))
            .map(|(_, c)| c.clone())
    };
    Ok(entries(file, text)
        .into_iter()
        .map(|entry| Blamed {
            commit: of(&entry),
            entry,
        })
        .collect())
}

/// The day of a time in the zone it was written in, `+0800`.
fn local_day(when: i64, zone: &str) -> String {
    let n: i64 = zone.parse().unwrap_or(0);
    let off = (n / 100 * 60 + n % 100) * 60;
    let epoch = adzuki_core::Date::new(1970, 1, 1).expect("a date");
    let day = epoch.add_days((when + off).div_euclid(86_400));
    day.map_or_else(String::new, |d| d.to_string())
}
