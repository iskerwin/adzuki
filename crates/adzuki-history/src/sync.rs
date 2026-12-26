//! What a ledger's repository has to send, and sending it: the files chosen are committed and pushed, the remote's
//! commits brought in where that needs no merge. Nothing is ever merged, forced or taken back.
//!
//! Unlike the rest of this crate it runs git as its user has set it up: with their hooks, signing and credentials.

use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::git::{Repo, git, text};

/// How long git may take: the network's part, or a hook's.
const PATIENCE: Duration = Duration::from_secs(120);

/// One at a time, whichever ledger asks: two may be in one repository.
static BUSY: Mutex<()> = Mutex::new(());

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Added,
    Changed,
    Deleted,
}

/// A file that isn't as the last commit has it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Open {
    /// As git names it, from the repository's top.
    pub name: String,
    pub kind: Kind,
    /// Whether the last commit has it, and whether the index does.
    head: bool,
    index: bool,
}

/// What the current branch is pushed to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Upstream {
    pub remote: String,
    /// The branch's full name there.
    branch: String,
    /// As people write it: `origin/main`.
    pub name: String,
    /// Commits here and not there, and the other way round, as of the last time the remote was asked. Nothing when
    /// the branch isn't there yet.
    pub ahead: usize,
    pub behind: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    /// Nothing when a commit is checked out instead of a branch.
    pub branch: Option<String>,
    pub upstream: Option<Upstream>,
    pub files: Vec<Open>,
    /// A merge, rebase or the like isn't finished, or files are in conflict.
    pub unfinished: bool,
}

/// Why nothing was done, or not all of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stopped {
    /// Something is under way in the repository, or no branch is checked out.
    Unfinished,
    /// The remote has commits that aren't here: they come first.
    Behind,
    /// Both have commits the other hasn't.
    Apart,
    /// A file isn't as it was shown.
    Changed(String),
    /// Committed, but not sent; what git said.
    NotSent(String),
    /// What git said.
    Git(String),
}

fn config(top: &str, key: &str) -> Option<String> {
    let out = text(top, &["config", "--get", key]).ok()?;
    Some(out.trim_end_matches('\n').to_owned()).filter(|v| !v.is_empty())
}

/// `git status --porcelain=v2 -z` without renames.
fn read(out: &str) -> Status {
    let mut s = Status::default();
    for line in out.split('\0') {
        let (mark, rest) = line.split_once(' ').unwrap_or((line, ""));
        match mark {
            "#" => {
                if let Some(b) = rest.strip_prefix("branch.head ") {
                    s.branch = Some(b.to_owned()).filter(|b| b != "(detached)");
                }
            }
            // XY sub mH mI mW hH hI path
            "1" => {
                let f: Vec<&str> = rest.splitn(8, ' ').collect();
                let &[xy, _, was, _, now, _, _, name] = &f[..] else {
                    continue;
                };
                let none = "000000";
                let kind = match (was == none, now == none) {
                    // staged and gone again: no different from the last commit
                    (true, true) => continue,
                    (true, false) => Kind::Added,
                    (false, true) => Kind::Deleted,
                    _ => Kind::Changed,
                };
                s.files.push(Open {
                    name: name.to_owned(),
                    kind,
                    head: was != none,
                    index: !xy.starts_with('D'),
                });
            }
            "u" => {
                s.unfinished = true;
                if let Some(name) = rest.splitn(10, ' ').nth(9) {
                    s.files.push(Open {
                        name: name.to_owned(),
                        kind: Kind::Changed,
                        head: true,
                        index: true,
                    });
                }
            }
            "?" => match s.files.iter_mut().find(|o| o.name == rest) {
                // out of the index and still on the disk
                Some(o) => o.kind = Kind::Changed,
                // another repository in this one isn't its file
                None if rest.ends_with('/') => {}
                None => s.files.push(Open {
                    name: rest.to_owned(),
                    kind: Kind::Added,
                    head: false,
                    index: false,
                }),
            },
            _ => {}
        }
    }
    s
}

/// `git` as its user has set it up, waiting for no answer from anyone.
fn own(top: &str, args: &[&str]) -> Command {
    let mut c = Command::new("git");
    c.arg("-C")
        .arg(top)
        .args(["--no-pager", "--literal-pathspecs"]);
    c.args(args);
    for (name, _) in git(top).get_envs().filter(|(_, v)| v.is_none()) {
        c.env_remove(name);
    }
    c.env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_EDITOR", "true")
        .env("LC_ALL", "C")
        .stdin(Stdio::null());
    // ssh would ask on the terminal the server was started from, and wait
    if std::env::var_os("SSH_ASKPASS").is_none() {
        c.env("SSH_ASKPASS", "false")
            .env("SSH_ASKPASS_REQUIRE", "force");
    }
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut c, 0);
    c
}

/// Ends git and what it started: a hook, ssh. Asked first, so that it takes its lock files with it.
fn end(child: &mut Child) {
    #[cfg(unix)]
    for signal in ["-TERM", "-KILL"] {
        let group = format!("-{}", child.id());
        let _ = Command::new("kill")
            .args([signal, "--", &group])
            .stderr(Stdio::null())
            .status();
        for _ in 0..40 {
            if !matches!(child.try_wait(), Ok(None)) {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    #[cfg(not(unix))]
    let _ = child.kill();
    let _ = child.wait();
}

fn act(top: &str, args: &[&str], patience: Duration) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("git: {e}");
    // what is said goes to a file: a pipe stays open as long as anything git left behind does
    let mut said = tempfile::tempfile().map_err(failed)?;
    let both = said.try_clone().map_err(failed)?;
    let mut child = own(top, args)
        .stdout(both.try_clone().map_err(failed)?)
        .stderr(both)
        .spawn()
        .map_err(failed)?;
    let since = Instant::now();
    let mut wait = Duration::from_millis(2);
    let status = loop {
        if let Some(s) = child.try_wait().map_err(failed)? {
            break s;
        }
        if since.elapsed() > patience {
            end(&mut child);
            let name = args.iter().find(|a| !a.starts_with('-'));
            return Err(format!(
                "git {} took longer than {} s",
                name.unwrap_or(&""),
                patience.as_secs()
            ));
        }
        std::thread::sleep(wait);
        wait = (wait * 2).min(Duration::from_millis(50));
    };
    if status.success() {
        return Ok(());
    }
    use std::io::Seek;
    let mut all = Vec::new();
    said.rewind().map_err(failed)?;
    said.read_to_end(&mut all).map_err(failed)?;
    let all = String::from_utf8_lossy(&all);
    let all = all.trim();
    Err(match all {
        "" => "git didn't finish".to_owned(),
        _ => all.strip_prefix("fatal: ").unwrap_or(all).to_owned(),
    })
}

impl Repo {
    /// What isn't committed and what isn't sent, without asking the remote.
    pub fn status(&self) -> Result<Status, String> {
        let out = text(
            &self.top,
            &[
                "status",
                "--porcelain=v2",
                "-z",
                "--branch",
                "--no-renames",
                "--untracked-files=all",
                "--ignore-submodules=all",
            ],
        )?;
        let mut s = read(&out);
        s.files.sort_by(|a, b| a.name.cmp(&b.name));
        s.unfinished |= [
            "MERGE_HEAD",
            "CHERRY_PICK_HEAD",
            "REVERT_HEAD",
            "BISECT_LOG",
            "rebase-merge",
            "rebase-apply",
        ]
        .iter()
        .any(|n| {
            let at = text(&self.top, &["rev-parse", "--git-path", n]);
            at.is_ok_and(|p| {
                std::path::Path::new(&self.top)
                    .join(p.trim_end_matches('\n'))
                    .exists()
            })
        });
        s.upstream = s.branch.as_ref().and_then(|b| self.upstream(b));
        Ok(s)
    }

    fn upstream(&self, branch: &str) -> Option<Upstream> {
        let remote = config(&self.top, &format!("branch.{branch}.remote"))?;
        let there = config(&self.top, &format!("branch.{branch}.merge"))?;
        // `.` is this repository: there is nowhere to send to
        if remote == "." || remote.starts_with('-') || !there.starts_with("refs/heads/") {
            return None;
        }
        let name = format!("{remote}/{}", there.trim_start_matches("refs/heads/"));
        let count = |range: &str| {
            let n = text(&self.top, &["rev-list", "--count", range, "--"]);
            n.ok().and_then(|n| n.trim().parse().ok())
        };
        let ahead = count("@{upstream}..HEAD").or_else(|| count("HEAD"));
        Some(Upstream {
            remote,
            branch: there,
            name,
            ahead: ahead.unwrap_or(0),
            behind: count("HEAD..@{upstream}").unwrap_or(0),
        })
    }

    /// What committing `file` would change, as `git diff` has it; a file git doesn't know comes whole.
    pub fn diff(&self, file: &Open) -> Result<String, String> {
        let first = self.commit("HEAD").is_err();
        if first || !(file.head || file.index) {
            let args = [
                "diff",
                "--no-index",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                "--",
                "/dev/null",
                &file.name,
            ];
            // it says with a status of 1 that they differ
            let out = git(&self.top).args(args).output();
            let out = out.map_err(|e| format!("git: {e}"))?;
            return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
        }
        text(
            &self.top,
            &[
                "diff",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                "--no-renames",
                "--submodule=short",
                "HEAD",
                "--",
                &file.name,
            ],
        )
    }

    /// What each file is known by when it comes back to be committed: its bytes, or that there are none.
    pub fn marks(&self, files: &[&Open]) -> Result<Vec<String>, String> {
        let top = std::path::Path::new(&self.top);
        let mut out = Vec::with_capacity(files.len());
        let mut asked: Vec<(usize, &str)> = Vec::new();
        for (i, f) in files.iter().enumerate() {
            let at = top.join(&f.name);
            out.push(match f.kind {
                Kind::Deleted => "-".to_owned(),
                // a link is what it names, as git keeps it
                _ if at.is_symlink() => {
                    let to = std::fs::read_link(&at).map_err(|e| format!("{}: {e}", f.name))?;
                    format!("> {}", to.to_string_lossy())
                }
                _ => {
                    asked.push((i, &f.name));
                    String::new()
                }
            });
        }
        for part in asked.chunks(500) {
            let mut args = vec!["hash-object", "--no-filters", "--"];
            args.extend(part.iter().map(|(_, n)| *n));
            let ids = text(&self.top, &args)?;
            for ((i, _), id) in part.iter().zip(ids.lines()) {
                id.clone_into(&mut out[*i]);
            }
        }
        Ok(out)
    }

    /// Asks the remote what it has. Only git's own records change.
    pub fn fetch(&self) -> Result<Status, Stopped> {
        let _one = BUSY.lock().unwrap_or_else(PoisonError::into_inner);
        self.fetched()
    }

    fn fetched(&self) -> Result<Status, Stopped> {
        let s = self.status().map_err(Stopped::Git)?;
        let Some(u) = &s.upstream else {
            return Ok(s);
        };
        act(&self.top, &["fetch", "--quiet", "--", &u.remote], PATIENCE).map_err(Stopped::Git)?;
        self.status().map_err(Stopped::Git)
    }

    /// Commits the files chosen, each as its mark has it, and nothing else; then pushes. When the remote has moved on
    /// nothing is committed. Without files it sends what is committed already. True when something was sent.
    pub fn send(&self, chosen: &[(String, String)], message: &str) -> Result<bool, Stopped> {
        let _one = BUSY.lock().unwrap_or_else(PoisonError::into_inner);
        let ready = |s: &Status| !s.unfinished && s.branch.is_some();
        let s = self.status().map_err(Stopped::Git)?;
        if !ready(&s) {
            return Err(Stopped::Unfinished);
        }
        let s = self.fetched()?;
        if !ready(&s) {
            return Err(Stopped::Unfinished);
        }
        match &s.upstream {
            Some(u) if u.behind > 0 && u.ahead > 0 => return Err(Stopped::Apart),
            Some(u) if u.behind > 0 => return Err(Stopped::Behind),
            _ => {}
        }
        let mut new = Vec::new();
        for (name, mark) in chosen {
            let changed = || Stopped::Changed(name.clone());
            let open = s.files.iter().find(|o| o.name == *name);
            let open = open.ok_or_else(changed)?;
            if self.marks(&[open]).map_err(|_| changed())?[0] != *mark {
                return Err(changed());
            }
            if !open.index && open.kind != Kind::Deleted {
                new.push(&**name);
            }
        }
        if !chosen.is_empty() {
            self.commit_only(chosen, &new, message)?;
        }
        let Some(u) = &s.upstream else {
            return Ok(false);
        };
        if chosen.is_empty() && u.ahead == 0 {
            return Ok(false);
        }
        let to = format!("HEAD:{}", u.branch);
        act(
            &self.top,
            &["push", "--quiet", "--", &u.remote, &to],
            PATIENCE,
        )
        .map_err(|e| match chosen.is_empty() {
            true => Stopped::Git(e),
            false => Stopped::NotSent(e),
        })?;
        Ok(true)
    }

    /// What is staged besides stays staged and isn't committed.
    fn commit_only(
        &self,
        chosen: &[(String, String)],
        new: &[&str],
        message: &str,
    ) -> Result<(), Stopped> {
        let with =
            |first: &[&str], names: &[&str]| act(&self.top, &[first, names].concat(), PATIENCE);
        // git commits by name only what it knows
        if !new.is_empty() {
            with(&["add", "--intent-to-add", "--"], new).map_err(Stopped::Git)?;
        }
        let said = format!("--message={message}");
        let names: Vec<&str> = chosen.iter().map(|(n, _)| &**n).collect();
        with(&["commit", "--quiet", "--only", &said, "--"], &names).map_err(|e| {
            // a hook said no: they are new to git again
            if !new.is_empty() {
                let _ = with(&["rm", "--cached", "--quiet", "--force", "--"], new);
            }
            Stopped::Git(e)
        })
    }

    /// Brings in the remote's commits when that needs no merge; the commits before and after, or nothing when there
    /// were none. git refuses, leaving everything as it is, when they would overwrite a file changed here.
    pub fn pull(&self) -> Result<Option<(String, String)>, Stopped> {
        let _one = BUSY.lock().unwrap_or_else(PoisonError::into_inner);
        let s = self.fetched()?;
        if s.unfinished || s.branch.is_none() {
            return Err(Stopped::Unfinished);
        }
        let Some(u) = s.upstream.filter(|u| u.behind > 0) else {
            return Ok(None);
        };
        if u.ahead > 0 {
            return Err(Stopped::Apart);
        }
        let before = self.commit("HEAD").map_err(Stopped::Git)?;
        act(
            &self.top,
            &["merge", "--quiet", "--ff-only", "@{upstream}"],
            PATIENCE,
        )
        .map_err(Stopped::Git)?;
        let after = self.commit("HEAD").map_err(Stopped::Git)?;
        Ok(Some((before, after)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ends_what_takes_too_long() {
        let since = Instant::now();
        let args = ["-c", "alias.nap=!sleep 30", "nap"];
        let e = act("/", &args, Duration::from_millis(200)).unwrap_err();
        assert!(e.contains("took longer"), "{e}");
        assert!(since.elapsed() < Duration::from_secs(10));
    }
}
