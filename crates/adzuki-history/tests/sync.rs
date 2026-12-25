//! Sending and bringing in, between fictional repositories on this disk.

use std::path::{Path, PathBuf};
use std::process::Command;

use adzuki_history::Repo;
use adzuki_history::sync::{Kind, Status, Stopped};

struct Made {
    dir: PathBuf,
}

impl Drop for Made {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "git {args:?}: {said}");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// A remote `there.git`, and `here` and `other` cloned from it, each with a name of its own.
fn made(name: &str) -> Made {
    let dir = std::env::temp_dir().join(format!("adzuki-sync-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q", "--bare", "-b", "main", "there.git"]);
    for who in ["here", "other"] {
        git(&dir, &["clone", "-q", "there.git", who]);
        let at = dir.join(who);
        for (k, v) in [
            ("user.name", "Ann"),
            ("user.email", "ann@example.com"),
            ("commit.gpgsign", "false"),
            ("core.hooksPath", ".git/hooks"),
            ("core.autocrlf", "false"),
        ] {
            git(&at, &["config", k, v]);
        }
        if who == "here" {
            write(&at, "main.bean", "one\n");
            write(&at, "old.bean", "old\n");
            git(&at, &["checkout", "-q", "-B", "main"]);
            git(&at, &["add", "-A"]);
            git(&at, &["commit", "-q", "-m", "First"]);
            git(&at, &["push", "-q", "-u", "origin", "main"]);
        }
    }
    Made { dir }
}

fn write(at: &Path, name: &str, text: &str) {
    let to = at.join(name);
    std::fs::create_dir_all(to.parent().unwrap()).unwrap();
    std::fs::write(to, text).unwrap();
}

impl Made {
    fn at(&self, who: &str) -> PathBuf {
        self.dir.join(who)
    }

    fn repo(&self) -> Repo {
        Repo::of(self.at("here").join("main.bean").to_str().unwrap())
            .unwrap()
            .0
    }

    fn there(&self, args: &[&str]) -> String {
        git(&self.at("there.git"), args)
    }

    /// Something new from the other one.
    fn meanwhile(&self, name: &str) {
        let at = self.at("other");
        git(&at, &["pull", "-q", "--ff-only"]);
        write(&at, name, "theirs\n");
        git(&at, &["add", "-A"]);
        git(&at, &["commit", "-q", "-m", "Theirs"]);
        git(&at, &["push", "-q"]);
    }
}

fn told(s: &Status) -> Vec<(&str, Kind)> {
    s.files.iter().map(|f| (&*f.name, f.kind)).collect()
}

fn chosen(repo: &Repo, names: &[&str]) -> Vec<(String, String)> {
    let s = repo.status().unwrap();
    let files = s.files.iter().filter(|f| names.contains(&&*f.name));
    let all: Vec<_> = files
        .map(|f| (f.name.clone(), repo.marks(&[f]).unwrap().remove(0)))
        .collect();
    assert_eq!(all.len(), names.len());
    all
}

#[test]
fn sends_what_was_chosen_and_nothing_else() {
    let m = made("chosen");
    let (here, repo) = (m.at("here"), m.repo());
    write(&here, "main.bean", "two\n");
    write(&here, "票 [1].txt", "paper\n");
    write(&here, "staged.txt", "mine\n");
    write(&here, "left.txt", "left\n");
    std::fs::remove_file(here.join("old.bean")).unwrap();
    git(&here, &["add", "staged.txt"]);
    let s = repo.status().unwrap();
    assert_eq!(
        told(&s),
        [
            ("left.txt", Kind::Added),
            ("main.bean", Kind::Changed),
            ("old.bean", Kind::Deleted),
            ("staged.txt", Kind::Added),
            ("票 [1].txt", Kind::Added)
        ]
    );
    let u = s.upstream.as_ref().unwrap();
    assert_eq!((&*u.name, u.ahead, u.behind), ("origin/main", 0, 0));
    let diff = |n: &str| {
        let f = s.files.iter().find(|f| f.name == n).unwrap();
        repo.diff(f).unwrap()
    };
    assert!(diff("main.bean").ends_with("-one\n+two\n"));
    assert!(diff("票 [1].txt").ends_with("+paper\n"));
    assert!(diff("staged.txt").ends_with("+mine\n"));
    assert!(diff("old.bean").ends_with("-old\n"));

    let all = chosen(&repo, &["main.bean", "old.bean", "票 [1].txt"]);
    assert!(repo.send(&all, "-m \"Lunch\"\n\n# more").unwrap());
    let quoted = "core.quotePath=false";
    let sent = m.there(&["-c", quoted, "show", "--name-status", "--format=%B", "main"]);
    assert_eq!(
        sent,
        "-m \"Lunch\"\n\n# more\n\n\nM\tmain.bean\nD\told.bean\nA\t票 [1].txt\n"
    );
    let s = repo.status().unwrap();
    assert_eq!(
        told(&s),
        [("left.txt", Kind::Added), ("staged.txt", Kind::Added)]
    );
    assert_eq!(
        git(&here, &["diff", "--cached", "--name-only"]),
        "staged.txt\n"
    );
    assert!(!repo.send(&[], "").unwrap());
}

#[test]
fn a_file_changed_since_it_was_shown_stops_it() {
    let m = made("since");
    let (here, repo) = (m.at("here"), m.repo());
    write(&here, "main.bean", "two\n");
    let all = chosen(&repo, &["main.bean"]);
    write(&here, "main.bean", "three\n");
    let head = git(&here, &["rev-parse", "HEAD"]);
    let changed = Err(Stopped::Changed("main.bean".into()));
    assert_eq!(repo.send(&all, "x"), changed);
    write(&here, "main.bean", "one\n");
    assert_eq!(repo.send(&all, "x"), changed);
    assert_eq!(git(&here, &["rev-parse", "HEAD"]), head);
}

#[test]
fn the_remotes_commits_come_first() {
    let m = made("behind");
    let (here, repo) = (m.at("here"), m.repo());
    m.meanwhile("theirs.bean");
    write(&here, "main.bean", "two\n");
    let all = chosen(&repo, &["main.bean"]);
    assert_eq!(repo.send(&all, "x"), Err(Stopped::Behind));
    assert_eq!(repo.status().unwrap().upstream.unwrap().behind, 1);
    let (before, after) = repo.pull().unwrap().unwrap();
    assert_ne!(before, after);
    // what was changed here is still there, and goes out now
    assert_eq!(
        std::fs::read_to_string(here.join("main.bean")).unwrap(),
        "two\n"
    );
    assert!(repo.send(&all, "x").unwrap());
    assert_eq!(repo.pull(), Ok(None));

    // both have something new: nothing is done
    m.meanwhile("again.bean");
    write(&here, "main.bean", "three\n");
    git(&here, &["commit", "-qam", "Mine"]);
    let head = git(&here, &["rev-parse", "HEAD"]);
    assert_eq!(repo.pull(), Err(Stopped::Apart));
    assert_eq!(repo.send(&[], ""), Err(Stopped::Apart));
    assert_eq!(git(&here, &["rev-parse", "HEAD"]), head);
}

#[test]
fn a_file_changed_here_is_not_pulled_over() {
    let m = made("over");
    let (here, repo) = (m.at("here"), m.repo());
    m.meanwhile("main.bean");
    write(&here, "main.bean", "mine\n");
    assert!(matches!(repo.pull(), Err(Stopped::Git(_))));
    assert_eq!(
        std::fs::read_to_string(here.join("main.bean")).unwrap(),
        "mine\n"
    );
}

#[cfg(unix)]
#[test]
fn a_hook_that_says_no_leaves_all_as_it_was() {
    use std::os::unix::fs::PermissionsExt;
    let m = made("hook");
    let (here, repo) = (m.at("here"), m.repo());
    let hook = here.join(".git/hooks/pre-commit");
    write(
        &here,
        ".git/hooks/pre-commit",
        "#!/bin/sh\necho not today >&2\nexit 1\n",
    );
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    write(&here, "main.bean", "two\n");
    write(&here, "new.bean", "new\n");
    let was = git(&here, &["status", "--porcelain"]);
    let all = chosen(&repo, &["main.bean", "new.bean"]);
    assert_eq!(repo.send(&all, "x"), Err(Stopped::Git("not today".into())));
    assert_eq!(git(&here, &["status", "--porcelain"]), was);
}

#[cfg(unix)]
#[test]
fn a_push_that_fails_keeps_the_commit_and_goes_out_later() {
    use std::os::unix::fs::PermissionsExt;
    let m = made("push");
    let (here, repo) = (m.at("here"), m.repo());
    let hook = m.at("there.git").join("hooks/pre-receive");
    write(
        &m.at("there.git"),
        "hooks/pre-receive",
        "#!/bin/sh\nexit 1\n",
    );
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    git(&m.at("there.git"), &["config", "core.hooksPath", "hooks"]);
    write(&here, "main.bean", "two\n");
    let all = chosen(&repo, &["main.bean"]);
    assert!(matches!(repo.send(&all, "x"), Err(Stopped::NotSent(_))));
    let s = repo.status().unwrap();
    assert!(s.files.is_empty());
    assert_eq!(s.upstream.unwrap().ahead, 1);
    std::fs::remove_file(hook).unwrap();
    assert!(repo.send(&[], "").unwrap());
    assert_eq!(repo.status().unwrap().upstream.unwrap().ahead, 0);
}

#[test]
fn what_is_out_of_the_index_and_still_there() {
    let m = made("index");
    let (here, repo) = (m.at("here"), m.repo());
    git(&here, &["rm", "-q", "--cached", "old.bean"]);
    write(&here, "old.bean", "older\n");
    let s = repo.status().unwrap();
    assert_eq!(told(&s), [("old.bean", Kind::Changed)]);
    assert!(repo.diff(&s.files[0]).unwrap().contains("old"));
    assert!(repo.send(&chosen(&repo, &["old.bean"]), "x").unwrap());
    assert_eq!(m.there(&["show", "main:old.bean"]), "older\n");
    // staged as deleted
    git(&here, &["rm", "-q", "old.bean"]);
    assert!(repo.send(&chosen(&repo, &["old.bean"]), "x").unwrap());
    assert_eq!(m.there(&["ls-tree", "--name-only", "main"]), "main.bean\n");
}

#[test]
fn no_branch_no_remote_and_a_merge_under_way() {
    let m = made("odd");
    let (here, repo) = (m.at("here"), m.repo());
    // without a remote it only commits
    git(&here, &["checkout", "-qb", "alone"]);
    write(&here, "main.bean", "two\n");
    assert_eq!(repo.status().unwrap().upstream, None);
    let all = chosen(&repo, &["main.bean"]);
    assert_eq!(repo.send(&all, "Alone"), Ok(false));
    assert_eq!(git(&here, &["log", "-1", "--format=%s"]), "Alone\n");
    assert_eq!(repo.pull(), Ok(None));
    // in conflict
    git(&here, &["checkout", "-q", "main"]);
    write(&here, "main.bean", "three\n");
    git(&here, &["commit", "-qam", "Mine"]);
    let out = Command::new("git")
        .arg("-C")
        .arg(&here)
        .args(["merge", "-q", "alone"])
        .output();
    assert!(!out.unwrap().status.success());
    let s = repo.status().unwrap();
    assert!(s.unfinished);
    assert_eq!(told(&s), [("main.bean", Kind::Changed)]);
    let all = chosen(&repo, &["main.bean"]);
    assert_eq!(repo.send(&all, "x"), Err(Stopped::Unfinished));
    git(&here, &["merge", "--abort"]);
    // no branch
    git(&here, &["checkout", "-q", "--detach"]);
    assert_eq!(repo.status().unwrap().branch, None);
    assert_eq!(repo.send(&[], ""), Err(Stopped::Unfinished));
}
