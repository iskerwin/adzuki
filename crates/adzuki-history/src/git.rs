//! The `git` command, kept to reading: no locks taken, nothing fetched, and no program a repository's settings name
//! is run to compare or to page.

use std::process::{Command, Stdio};

use adzuki_core::path;

/// A repository a ledger is in.
#[derive(Clone, Debug)]
pub struct Repo {
    /// Its top folder, written as the ledger's own path has it.
    pub top: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Commit {
    pub id: String,
    pub author: String,
    /// The author's day, YYYY-MM-DD.
    pub date: String,
    pub subject: String,
    /// The ledger files it changed, against its first parent.
    pub files: Vec<String>,
}

impl Commit {
    /// Enough of the id to know it by.
    pub fn short(&self) -> &str {
        &self.id[..self.id.len().min(10)]
    }
}

pub(crate) fn git(top: &str) -> Command {
    let mut c = Command::new("git");
    c.arg("-C").arg(top).args([
        "--no-pager",
        "--literal-pathspecs",
        "--no-replace-objects",
        "-c",
        "core.fsmonitor=false",
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "core.quotePath=false",
        "-c",
        "log.showSignature=false",
        "-c",
        "log.mailmap=true",
        "-c",
        "blame.ignoreRevsFile=",
    ]);
    // a repository named by the environment isn't the ledger's
    for name in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_EXTERNAL_DIFF",
        "GIT_OBJECT_DIRECTORY",
        "GIT_COMMON_DIR",
        "GIT_NAMESPACE",
    ] {
        c.env_remove(name);
    }
    c.env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .stdin(Stdio::null());
    c
}

pub(crate) fn run(top: &str, args: &[&str]) -> Result<Vec<u8>, String> {
    let out = git(top)
        .args(args)
        .output()
        .map_err(|e| format!("git is needed to read the history: {e}"))?;
    if out.status.success() {
        return Ok(out.stdout);
    }
    let said = String::from_utf8_lossy(&out.stderr);
    let said = said.trim();
    Err(said.strip_prefix("fatal: ").unwrap_or(said).to_owned())
}

pub(crate) fn text(top: &str, args: &[&str]) -> Result<String, String> {
    Ok(String::from_utf8_lossy(&run(top, args)?).into_owned())
}

impl Repo {
    /// The repository the ledger at `root` is in, and the ledger's path in it: the same, unless a link leads there.
    pub fn of(root: &str) -> Result<(Self, String), String> {
        if let Ok(top) = top_of(root) {
            return Ok((Self { top }, root.to_owned()));
        }
        let real = std::fs::canonicalize(root).map_err(|e| format!("{root}: {e}"))?;
        let real = real.to_string_lossy().into_owned();
        Ok((
            Self {
                top: top_of(&real)?,
            },
            real,
        ))
    }

    /// The commit a name stands for.
    pub fn commit(&self, name: &str) -> Result<String, String> {
        let asked = format!("{name}^{{commit}}");
        let args = [
            "rev-parse",
            "--verify",
            "--quiet",
            "--end-of-options",
            &asked,
        ];
        let id = text(&self.top, &args).map_err(|_| format!("{name:?} is not a commit"))?;
        Ok(id.trim().to_owned())
    }

    /// The first parent, if the commit has one.
    pub fn parent(&self, commit: &str) -> Option<String> {
        self.commit(&format!("{commit}^1")).ok()
    }

    /// `path` as git names it; nothing for a file outside the repository.
    pub fn inside<'a>(&self, path: &'a str) -> Option<&'a str> {
        let rest = path.strip_prefix(self.top.trim_end_matches('/'))?;
        rest.strip_prefix('/').filter(|r| !r.is_empty())
    }

    /// One commit, by its id.
    pub fn log_one(&self, id: &str) -> Result<Commit, String> {
        let format = "--format=%aN%x02%as%x02%s";
        let out = text(
            &self.top,
            &["log", "--no-walk", "--no-color", "--no-patch", format, id],
        )?;
        let mut f = out.trim_end_matches('\n').splitn(3, '\u{2}');
        let mut next = || f.next().unwrap_or("").to_owned();
        Ok(Commit {
            id: id.to_owned(),
            author: next(),
            date: next(),
            subject: next(),
            files: self.changed(id)?,
        })
    }

    /// Every file the commit changed against its first parent.
    pub fn changed(&self, commit: &str) -> Result<Vec<String>, String> {
        let args = [
            "diff-tree",
            "-r",
            "--root",
            "-m",
            "--first-parent",
            "--no-commit-id",
            "--no-renames",
            "--no-ext-diff",
            "--name-only",
            "-z",
            commit,
        ];
        let out = text(&self.top, &args)?;
        let names = out.split('\0').filter(|n| !n.is_empty());
        Ok(names.map(|n| self.outside(n)).collect())
    }

    pub(crate) fn outside(&self, name: &str) -> String {
        format!("{}/{name}", self.top.trim_end_matches('/'))
    }

    /// The commits that changed any of `files`, the latest first, along the first parents: what a merge brought in is
    /// the merge's.
    pub fn log(&self, files: &[&str], skip: usize, most: usize) -> Result<Vec<Commit>, String> {
        self.log_from("HEAD", files, skip, most)
    }

    pub(crate) fn log_from(
        &self,
        from: &str,
        files: &[&str],
        skip: usize,
        most: usize,
    ) -> Result<Vec<Commit>, String> {
        let names: Vec<&str> = files.iter().filter_map(|f| self.inside(f)).collect();
        // without a name git would list every commit
        if names.is_empty() || self.commit(from).is_err() {
            return Ok(Vec::new());
        }
        let (skip, most) = (format!("--skip={skip}"), format!("--max-count={most}"));
        let mut args = vec![
            "log",
            "--first-parent",
            "--diff-merges=first-parent",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            "--no-color",
            "--name-only",
            "-z",
            "--format=%x01%H%x02%aN%x02%as%x02%s%x02",
            &skip,
            &most,
            from,
            "--",
        ];
        args.extend(names);
        let out = text(&self.top, &args)?;
        let one = |part: &str| {
            let mut f = part.splitn(5, '\u{2}');
            let mut next = || f.next().unwrap_or("").to_owned();
            let (id, author, date, subject) = (next(), next(), next(), next());
            let files = next();
            let files = files.split(['\0', '\n']).filter(|n| !n.is_empty());
            Commit {
                files: files.map(|n| self.outside(n)).collect(),
                id,
                author,
                date,
                subject,
            }
        };
        Ok(out.split('\u{1}').skip(1).map(one).collect())
    }
}

fn top_of(root: &str) -> Result<String, String> {
    let dir = path::dirname(root);
    let prefix = text(dir, &["rev-parse", "--show-prefix"])?;
    let prefix = prefix.trim_end_matches('\n').trim_end_matches('/');
    if prefix.is_empty() {
        return Ok(dir.to_owned());
    }
    dir.strip_suffix(prefix)
        .and_then(|t| t.strip_suffix('/'))
        .map(|t| if t.is_empty() { "/" } else { t }.to_owned())
        .ok_or_else(|| format!("{root} is not where its repository has it"))
}
