//! The files as a commit has them.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, ChildStdout, Stdio};
use std::sync::{Mutex, PoisonError};

use adzuki_core::path;
use adzuki_engine::{FileSource, SourceError, WalkDir};

use crate::git::{Repo, git, run};

/// `git cat-file --batch`, asked for one object after another.
pub(crate) struct Objects {
    child: Child,
    ask: Option<ChildStdin>,
    answers: BufReader<ChildStdout>,
}

impl Objects {
    pub fn new(repo: &Repo) -> Result<Self, String> {
        let mut child = git(&repo.top)
            .args(["cat-file", "--batch"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("git: {e}"))?;
        let ask = child.stdin.take();
        let answers = BufReader::new(child.stdout.take().expect("a piped stdout"));
        Ok(Self {
            child,
            ask,
            answers,
        })
    }

    pub fn get(&mut self, id: &str) -> std::io::Result<Vec<u8>> {
        let ask = self.ask.as_mut().ok_or(std::io::ErrorKind::BrokenPipe)?;
        writeln!(ask, "{id}")?;
        ask.flush()?;
        let mut head = String::new();
        self.answers.read_line(&mut head)?;
        // `ID KIND SIZE`, or `NAME missing`, whatever the name has
        let words: Vec<&str> = head.split_whitespace().collect();
        let [_, kind @ ("blob" | "tree" | "commit" | "tag"), size] = words[..] else {
            return Err(std::io::ErrorKind::NotFound.into());
        };
        let size: usize = size.parse().map_err(|_| std::io::ErrorKind::InvalidData)?;
        // read whatever it is, or the next answer would begin inside it
        let mut bytes = vec![0; size + 1];
        self.answers.read_exact(&mut bytes)?;
        if kind != "blob" {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        bytes.pop();
        Ok(bytes)
    }
}

impl Drop for Objects {
    fn drop(&mut self) {
        drop(self.ask.take());
        let _ = self.child.wait();
    }
}

enum Node {
    File(String),
    /// A link, by its object.
    Link(String),
}

/// A commit's files, at the paths they have on disk. Only what the commit has is there: a file outside the repository,
/// or one git doesn't keep, isn't.
pub struct GitSource {
    files: BTreeMap<String, Node>,
    folders: BTreeSet<String>,
    objects: Mutex<Objects>,
}

impl GitSource {
    pub fn new(repo: &Repo, commit: &str) -> Result<Self, String> {
        let list = run(&repo.top, &["ls-tree", "-r", "-z", "--full-tree", commit])?;
        let mut files = BTreeMap::new();
        let mut folders = BTreeSet::from([repo.top.clone()]);
        for line in list.split(|b| *b == 0) {
            let line = String::from_utf8_lossy(line);
            let Some((what, name)) = line.split_once('\t') else {
                continue;
            };
            let mut what = what.split(' ');
            let (mode, id) = (what.next().unwrap_or(""), what.nth(1).unwrap_or(""));
            let node = match mode {
                "100644" | "100755" | "100664" => Node::File(id.to_owned()),
                "120000" => Node::Link(id.to_owned()),
                _ => continue,
            };
            let whole = repo.outside(name);
            let mut up = path::dirname(&whole);
            while folders.insert(up.to_owned()) {
                up = path::dirname(up);
            }
            files.insert(whole, node);
        }
        Ok(Self {
            files,
            folders,
            objects: Mutex::new(Objects::new(repo)?),
        })
    }

    /// Every file and link of the commit.
    pub fn names(&self) -> impl Iterator<Item = &String> {
        self.files.keys()
    }

    fn bytes(&self, id: &str) -> Result<Vec<u8>, SourceError> {
        let mut o = self.objects.lock().unwrap_or_else(PoisonError::into_inner);
        o.get(id).map_err(|e| SourceError::Other(e.to_string()))
    }

    fn object(&self, id: &str) -> Result<String, SourceError> {
        String::from_utf8(self.bytes(id)?)
            .map_err(|_| SourceError::Other("stream did not contain valid UTF-8".into()))
    }

    /// The object at `path`, through the links there.
    fn find(&self, path: &str) -> Option<&str> {
        let mut at = path::normalize(path);
        for _ in 0..16 {
            match self.files.get(&at)? {
                Node::File(id) => return Some(id),
                Node::Link(id) => {
                    let to = self.object(id).ok()?;
                    at = path::normalize(&path::join(path::dirname(&at), &to));
                }
            }
        }
        None
    }
}

impl FileSource for GitSource {
    fn read(&self, path: &str) -> Result<String, SourceError> {
        self.object(self.find(path).ok_or(SourceError::NotFound)?)
    }

    fn read_bytes(&self, path: &str) -> Result<Vec<u8>, SourceError> {
        self.bytes(self.find(path).ok_or(SourceError::NotFound)?)
    }

    fn glob(&self, pattern: &str) -> Result<Vec<String>, SourceError> {
        let pattern = path::normalize(pattern);
        if !pattern.contains(['*', '?', '[']) {
            let there = self.exists(&pattern);
            return Ok(there.then_some(pattern).into_iter().collect());
        }
        let options = glob::MatchOptions {
            case_sensitive: true,
            require_literal_separator: true,
            require_literal_leading_dot: true,
        };
        let p = glob::Pattern::new(&pattern).map_err(|e| SourceError::Other(e.to_string()))?;
        let all: BTreeSet<&String> = self.files.keys().chain(&self.folders).collect();
        let found = all.into_iter().filter(|f| p.matches_with(f, options));
        Ok(found.cloned().collect())
    }

    fn exists(&self, path: &str) -> bool {
        self.folders.contains(&path::normalize(path)) || self.find(path).is_some()
    }

    fn walk(&self, top: &str) -> Result<Vec<WalkDir>, SourceError> {
        let mut out = Vec::new();
        self.walk_into(path::normalize(top), &mut out);
        Ok(out)
    }
}

impl GitSource {
    fn walk_into(&self, root: String, out: &mut Vec<WalkDir>) {
        if !self.folders.contains(&root) {
            return;
        }
        let base = format!("{}/", root.trim_end_matches('/'));
        let below = |p: &String| {
            let name = p.strip_prefix(&base)?;
            (!name.is_empty() && !name.contains('/')).then(|| name.to_owned())
        };
        let dirs: Vec<String> = self.folders.iter().filter_map(below).collect();
        let files = self.files.keys().filter_map(below).collect();
        let next: Vec<String> = dirs.iter().map(|d| format!("{base}{d}")).collect();
        out.push(WalkDir { root, dirs, files });
        for d in next {
            self.walk_into(d, out);
        }
    }
}
