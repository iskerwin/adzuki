//! Small fictional repositories, made with a git that reads no one's settings.

use std::path::PathBuf;
use std::process::Command;

use adzuki_engine::{Stage, load};
use adzuki_history::{GitSource, Repo, Step, balances, blame, changes, history};

struct Made {
    dir: PathBuf,
}

impl Drop for Made {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Made {
    fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("adzuki-history-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let made = Self { dir };
        made.git(&["init", "-q", "-b", "main"]);
        made
    }

    fn git(&self, args: &[&str]) {
        let out = Command::new("git")
            .arg("-C")
            .arg(&self.dir)
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "Ann")
            .env("GIT_AUTHOR_EMAIL", "ann@example.com")
            .env("GIT_COMMITTER_NAME", "Ann")
            .env("GIT_COMMITTER_EMAIL", "ann@example.com")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn write(&self, name: &str, text: &str) {
        let to = self.dir.join(name);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::write(to, text).unwrap();
    }

    fn commit(&self, subject: &str, files: &[(&str, &str)]) {
        for (n, t) in files {
            self.write(n, t);
        }
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", subject]);
    }

    fn path(&self, name: &str) -> String {
        self.dir.join(name).to_string_lossy().into_owned()
    }

    fn repo(&self) -> Repo {
        Repo::of(&self.path("main.bean")).unwrap().0
    }

    /// Each step's commit and first lines before and after.
    fn steps(&self, files: &[&str], file: &str, line: u32) -> Vec<Step> {
        let all: Vec<(String, String)> = (files.iter())
            .map(|f| (self.path(f), std::fs::read_to_string(self.path(f)).unwrap()))
            .collect();
        let all: Vec<(&str, &str)> = all.iter().map(|(f, t)| (&**f, &**t)).collect();
        history(&self.repo(), &all, &self.path(file), line).unwrap()
    }
}

/// `subject: added|changed`, `*` for what isn't committed.
fn told(steps: &[Step]) -> Vec<String> {
    (steps.iter())
        .map(|s| {
            let who = s.commit.as_ref().map_or("*", |c| &c.subject);
            let what = if s.change.before.is_some() {
                "changed"
            } else {
                "added"
            };
            format!("{who}: {what}")
        })
        .collect()
}

const LUNCH: &str = "2026-01-05 * \"Lunch\"\n  Expenses:Food  5 USD\n  Assets:Cash\n";
const RENT: &str = "2026-01-01 * \"Rent\"\n  Expenses:Rent  900 USD\n  Assets:Cash\n";

#[test]
fn a_change_is_seen_a_move_or_a_format_is_not() {
    let m = Made::new("change");
    m.commit("one", &[("main.bean", &format!("{RENT}\n{LUNCH}"))]);
    let six = LUNCH.replace("5 USD", "6 USD");
    m.commit("two", &[("main.bean", &format!("{RENT}\n{six}"))]);
    // elsewhere in the file, and aligned
    let wide = six.replace("  6 USD", "        6 USD");
    m.commit("three", &[("main.bean", &format!("{wide}\n{RENT}"))]);
    assert_eq!(
        told(&m.steps(&["main.bean"], "main.bean", 2)),
        ["two: changed", "one: added"]
    );
    assert_eq!(
        told(&m.steps(&["main.bean"], "main.bean", 5)),
        ["one: added"]
    );
    let seven = wide.replace("6 USD", "7 USD");
    m.write("main.bean", &format!("{seven}\n{RENT}"));
    let steps = m.steps(&["main.bean"], "main.bean", 1);
    assert_eq!(told(&steps), ["*: changed", "two: changed", "one: added"]);
}

#[test]
fn a_last_line_removed_is_a_change() {
    let m = Made::new("last");
    m.commit(
        "one",
        &[("main.bean", &format!("{LUNCH}  note: \"x\"\n\n{RENT}"))],
    );
    m.commit("two", &[("main.bean", &format!("{LUNCH}\n{RENT}"))]);
    assert_eq!(
        told(&m.steps(&["main.bean"], "main.bean", 1)),
        ["two: changed", "one: added"]
    );
}

#[test]
fn an_entry_is_followed_through_files() {
    let m = Made::new("files");
    m.commit("one", &[("old name.bean", LUNCH), ("main.bean", RENT)]);
    m.commit(
        "two",
        &[("old name.bean", &LUNCH.replace("5 USD", "6 USD"))],
    );
    // renamed: the ledger of today never had the old name
    m.git(&["mv", "old name.bean", "2026.bean"]);
    m.commit("three", &[]);
    // then into another file of the ledger
    m.commit(
        "four",
        &[
            ("2026.bean", ""),
            (
                "main.bean",
                &format!("{RENT}\n{}", LUNCH.replace("5 USD", "6 USD")),
            ),
        ],
    );
    let steps = m.steps(&["main.bean", "2026.bean"], "main.bean", 5);
    assert_eq!(told(&steps), ["two: changed", "one: added"]);
    // renamed and not committed
    std::fs::rename(m.path("main.bean"), m.path("all.bean")).unwrap();
    std::fs::write(m.path("main.bean"), "").unwrap();
    let steps = m.steps(&["main.bean", "all.bean"], "all.bean", 5);
    assert_eq!(told(&steps), ["two: changed", "one: added"]);
}

#[test]
fn a_merge_brings_what_its_branch_had() {
    let m = Made::new("merge");
    m.commit("one", &[("main.bean", RENT)]);
    m.git(&["switch", "-q", "-c", "side"]);
    m.commit("side", &[("side.bean", LUNCH)]);
    m.git(&["switch", "-q", "main"]);
    m.commit("two", &[("main.bean", &RENT.replace("900", "950"))]);
    m.git(&["merge", "-q", "--no-ff", "-m", "merged", "side"]);
    let files = ["main.bean", "side.bean"];
    assert_eq!(told(&m.steps(&files, "side.bean", 1)), ["merged: added"]);
    assert_eq!(
        told(&m.steps(&files, "main.bean", 1)),
        ["two: changed", "one: added"]
    );
}

#[test]
fn twins_and_what_was_never_committed() {
    let m = Made::new("twins");
    m.write("main.bean", LUNCH);
    // no commit at all
    assert_eq!(told(&m.steps(&["main.bean"], "main.bean", 1)), ["*: added"]);
    let who = |m: &Made, f: &str| -> Vec<Option<String>> {
        let text = std::fs::read_to_string(m.path(f)).unwrap();
        let all = blame(&m.repo(), &m.path(f), &text).unwrap();
        all.into_iter()
            .map(|b| b.commit.map(|c| c.subject))
            .collect()
    };
    assert_eq!(who(&m, "main.bean"), [None]);
    m.commit("one", &[]);
    m.commit("two", &[("main.bean", &format!("{LUNCH}\n{LUNCH}"))]);
    m.write("main.bean", &format!("{LUNCH}\n{LUNCH}\n{RENT}"));
    m.write("new.bean", RENT);
    let one = |s: &str| Some(s.to_owned());
    assert_eq!(who(&m, "main.bean"), [one("one"), one("two"), None]);
    assert_eq!(who(&m, "new.bean"), [None]);
}

#[test]
fn two_versions_compared() {
    let m = Made::new("compare");
    let opens = "2020-01-01 open Assets:Cash\n2020-01-01 open Expenses:Food\n2020-01-01 open Expenses:Rent\n";
    let main = format!("include \"*/*.bean\"\n{opens}");
    m.commit(
        "one",
        &[
            ("main.bean", &main),
            ("y/a.bean", LUNCH),
            ("y/b.bean", RENT),
        ],
    );
    // the same number written differently is no change
    let after = LUNCH.replace("5 USD", "5.00 USD");
    m.commit(
        "two",
        &[
            ("y/a.bean", &after),
            ("y/b.bean", &RENT.replace("900", "950")),
        ],
    );
    let repo = m.repo();
    let at = |name: &str| {
        let id = repo.commit(name).unwrap();
        load(
            &m.path("main.bean"),
            &GitSource::new(&repo, &id).unwrap(),
            Stage::Full,
        )
    };
    let (a, b) = (at("HEAD^"), at("HEAD"));
    assert!(a.unread.is_empty() && a.errors.is_empty(), "{:?}", a.errors);
    let got: Vec<String> = (balances(&a, &b).iter())
        .map(|b| format!("{} {} {} {}", b.account, b.before, b.after, b.currency))
        .collect();
    assert_eq!(
        got,
        ["Assets:Cash -905 -955.00 USD", "Expenses:Rent 900 950 USD"]
    );
    let texts = |l: &adzuki_engine::Parsed| -> Vec<(String, String)> {
        l.files
            .iter()
            .map(|f| (f.path.clone(), f.text.to_string()))
            .collect()
    };
    let (a, b) = (texts(&a), texts(&b));
    let a: Vec<(&str, &str)> = a.iter().map(|(f, t)| (&**f, &**t)).collect();
    let b: Vec<(&str, &str)> = b.iter().map(|(f, t)| (&**f, &**t)).collect();
    let made = changes(&a, &b);
    assert_eq!(made.len(), 2);
    assert!(made.iter().all(|c| c.before.is_some() && c.after.is_some()));
    assert!(repo.commit("--all").is_err() && repo.commit("nothing").is_err());
}
