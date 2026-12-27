//! Writing new text into a ledger's files after checking it with the engine, as `add`, `import --write` and Rava do: a
//! file the ledger doesn't read yet gets an include in the main file, and what errors the change adds is told. A file
//! changed on disk since it was read is never overwritten.

use std::collections::HashMap;
use std::io::{ErrorKind, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

use adzuki_core::data::Error;
use adzuki_core::path;
use adzuki_edit::{TextEdit, apply};

use crate::{FsSource, Overlay, Parsed, Stage, load, load_parsed};

/// One file's new text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Write {
    pub path: String,
    /// The text the new one was made from; `None` when there was no file.
    pub was: Option<String>,
    pub now: String,
}

/// The files to write and the errors the change adds to the ledger.
pub struct Change {
    pub writes: Vec<Write>,
    pub added: Vec<Error>,
    /// The ledger as it is with the change.
    pub ledger: Parsed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WriteError {
    /// This file isn't as it was read.
    Changed(String),
    Io(String),
}

impl std::fmt::Display for WriteError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Self::Changed(p) => write!(f, "{p} was changed by something else meanwhile"),
            Self::Io(e) => f.write_str(e),
        }
    }
}

/// The text of `target` now; `None` when it doesn't exist yet.
pub fn read(target: &str) -> Result<Option<String>, String> {
    match std::fs::read_to_string(target) {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{target}: {e}")),
    }
}

/// A file of the ledger at `root`, named relative to the main file's folder.
pub fn target(root: &str, file: &str) -> String {
    path::normalize(&path::join(path::dirname(root), file))
}

/// `writes` checked against the ledger at `root`, with the includes the main file then needs.
pub fn prepare(root: &str, writes: Vec<Write>) -> Result<Change, String> {
    prepare_as(root, writes, &str::to_owned)
}

/// The same, where an error the ledger had may be told in other words after the change: `said` gives them.
pub fn prepare_as(
    root: &str,
    mut writes: Vec<Write>,
    said: &dyn Fn(&str) -> String,
) -> Result<Change, String> {
    let mut overlay = Overlay::new(&FsSource);
    for w in &writes {
        overlay.set(w.path.clone(), w.now.clone());
    }
    // a file the ledger doesn't read yet gets an include in the main file, unless a wildcard already reads it
    let known = load_parsed(root, &overlay).files;
    let unread = |w: &&Write| !known.iter().any(|f| f.path == w.path);
    let new: Vec<String> = writes
        .iter()
        .filter(unread)
        .map(|w| w.path.clone())
        .collect();
    if !new.is_empty() {
        let i = match writes.iter().position(|w| w.path == root) {
            Some(i) => i,
            None => {
                let was = read(root)?.ok_or_else(|| format!("{root}: no such file"))?;
                writes.push(Write {
                    path: root.to_owned(),
                    now: was.clone(),
                    was: Some(was),
                });
                writes.len() - 1
            }
        };
        let dir = path::dirname(root);
        for file in new {
            let main = &writes[i].now;
            let rel = path::relative(&file, dir);
            let line = format!("include {}\n", adzuki_edit::intent::quoted(&rel));
            let at = include_point(main);
            let lead = if at > 0 && !main[..at].ends_with('\n') {
                "\n"
            } else {
                ""
            };
            let line = adzuki_edit::text::in_endings_of(main, &format!("{lead}{line}"));
            writes[i].now = apply(main, &[TextEdit::insert(at, line)]);
        }
        overlay.set(root.to_owned(), writes[i].now.clone());
    }
    let mut seen = messages(&load(root, &FsSource, Stage::Full).errors, said);
    let ledger = load(root, &overlay, Stage::Full);
    let added = ledger
        .errors
        .iter()
        .filter(|e| match seen.get_mut(&e.message) {
            Some(n) if *n > 0 => {
                *n -= 1;
                false
            }
            _ => true,
        })
        .cloned()
        .collect();
    Ok(Change {
        writes,
        added,
        ledger,
    })
}

/// One writer at a time in this process, whichever ledger it writes: two may share a file.
static WRITING: Mutex<()> = Mutex::new(());

impl Change {
    /// Writes every file, or none: nothing when one isn't as it was read, and those written are put back when a later
    /// one can't be.
    pub fn commit(self) -> Result<(), WriteError> {
        commit(&self.writes)
    }
}

/// Writes files that aren't the ledger's own, as [`Change::commit`] does.
pub fn others(writes: &[Write]) -> Result<(), WriteError> {
    commit(writes)
}

/// Takes back what was written: the files as they were, and those that weren't there gone. Nothing is when one isn't as
/// it was left.
pub fn revert(writes: &[Write]) -> Result<(), WriteError> {
    let (new, old): (Vec<_>, Vec<_>) = writes.iter().partition(|w| w.was.is_none());
    let _one = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    let back = old.into_iter().map(|w| Write {
        path: w.path.clone(),
        was: Some(w.now.clone()),
        now: w.was.clone().unwrap_or_default(),
    });
    let left = |w: &Write| {
        check(&Write {
            was: Some(w.now.clone()),
            ..w.clone()
        })
    };
    for w in &new {
        left(w)?;
    }
    // what includes a new file is put back before the file goes
    put(&back.collect::<Vec<_>>())?;
    for w in new {
        left(w)?;
        std::fs::remove_file(&w.path).map_err(|e| WriteError::Io(format!("{}: {e}", w.path)))?;
    }
    Ok(())
}

fn commit(writes: &[Write]) -> Result<(), WriteError> {
    let _one = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    put(writes)
}

/// By the one writer.
fn put(writes: &[Write]) -> Result<(), WriteError> {
    for w in writes {
        check(w)?;
    }
    for (i, w) in writes.iter().enumerate() {
        // again just before: writing the others took time
        if let Err(e) = check(w).and_then(|()| replace(w)) {
            for done in writes[..i].iter().rev() {
                undo(done);
            }
            return Err(e);
        }
    }
    Ok(())
}

fn check(w: &Write) -> Result<(), WriteError> {
    if read(&w.path).map_err(WriteError::Io)? == w.was {
        Ok(())
    } else {
        Err(WriteError::Changed(w.path.clone()))
    }
}

fn undo(w: &Write) {
    match &w.was {
        Some(was) => {
            let _ = replace(&Write {
                path: w.path.clone(),
                was: Some(w.now.clone()),
                now: was.clone(),
            });
        }
        None => {
            let _ = std::fs::remove_file(&w.path);
        }
    }
}

/// Puts the new text in place at once: a reader finds the old file or the new one, never half of one.
fn replace(w: &Write) -> Result<(), WriteError> {
    let io = |p: &Path, e: std::io::Error| WriteError::Io(format!("{}: {e}", p.display()));
    // a link stays one: what it leads to is written
    // (in a browser there are no links, process ids or permissions)
    let path = if w.was.is_some() && cfg!(not(target_family = "wasm")) {
        std::fs::canonicalize(&w.path).map_err(|e| io(Path::new(&w.path), e))?
    } else {
        PathBuf::from(&w.path)
    };
    let dir = path.parent().unwrap_or(Path::new("/"));
    std::fs::create_dir_all(dir).map_err(|e| io(dir, e))?;
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let id = if cfg!(target_family = "wasm") {
        0
    } else {
        std::process::id()
    };
    let temporary = dir.join(format!(".adzuki-{id}-{n}.tmp"));
    let written = (|| {
        let mut f = std::fs::File::create_new(&temporary)?;
        f.write_all(w.now.as_bytes())?;
        if w.was.is_some() && cfg!(not(target_family = "wasm")) {
            f.set_permissions(std::fs::metadata(&path)?.permissions())?;
        }
        f.sync_all()?;
        drop(f);
        if w.was.is_some() {
            std::fs::rename(&temporary, &path)
        } else {
            // unlike a rename, this fails when the file is there by now
            std::fs::hard_link(&temporary, &path)?;
            std::fs::remove_file(&temporary)
        }
    })();
    written.map_err(|e| {
        let _ = std::fs::remove_file(&temporary);
        if w.was.is_none() && e.kind() == ErrorKind::AlreadyExists {
            WriteError::Changed(w.path.clone())
        } else {
            io(&path, e)
        }
    })
}

fn messages(errors: &[Error], said: &dyn Fn(&str) -> String) -> HashMap<String, usize> {
    let mut m = HashMap::new();
    for e in errors {
        *m.entry(said(&e.message)).or_default() += 1;
    }
    m
}

/// After the main file's last `include` line, or at its end.
fn include_point(main: &str) -> usize {
    let mut at = None;
    let mut pos = 0;
    for line in main.split_inclusive('\n') {
        pos += line.len();
        if line.starts_with("include ") {
            at = Some(pos);
        }
    }
    at.unwrap_or(main.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);
    impl Folder {
        fn new(name: &str) -> Self {
            let d =
                std::env::temp_dir().join(format!("adzuki-write-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Self(d)
        }
        fn file(&self, name: &str) -> String {
            self.0.join(name).to_str().unwrap().to_owned()
        }
        fn names(&self) -> Vec<String> {
            let all = std::fs::read_dir(&self.0).unwrap();
            let mut all: Vec<String> = all
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect();
            all.sort();
            all
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn write(path: &str, was: Option<&str>, now: &str) -> Write {
        Write {
            path: path.to_owned(),
            was: was.map(str::to_owned),
            now: now.to_owned(),
        }
    }

    #[test]
    fn a_file_changed_meanwhile_stays_and_so_do_the_others() {
        let d = Folder::new("changed");
        let (a, b) = (d.file("a"), d.file("b"));
        std::fs::write(&a, "a").unwrap();
        std::fs::write(&b, "theirs").unwrap();
        let both = vec![write(&a, Some("a"), "A"), write(&b, Some("b"), "B")];
        assert_eq!(commit(&both), Err(WriteError::Changed(b.clone())));
        let there = vec![write(&b, None, "B")];
        assert_eq!(commit(&there), Err(WriteError::Changed(b.clone())));
        assert_eq!(read(&a).unwrap().unwrap(), "a");
        assert_eq!(read(&b).unwrap().unwrap(), "theirs");
        assert_eq!(d.names(), ["a", "b"]);
    }

    #[cfg(unix)]
    #[test]
    fn what_was_written_is_put_back_when_the_next_cant_be() {
        use std::os::unix::fs::PermissionsExt;
        let d = Folder::new("back");
        let (a, new) = (d.file("a"), d.file("new"));
        std::fs::write(&a, "a").unwrap();
        let shut = d.0.join("shut");
        std::fs::create_dir(&shut).unwrap();
        std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o500)).unwrap();
        let all = vec![
            write(&a, Some("a"), "A"),
            write(&new, None, "N"),
            write(&d.file("shut/in"), None, "X"),
        ];
        assert!(commit(&all).is_err());
        assert_eq!(read(&a).unwrap().unwrap(), "a");
        assert_eq!(d.names(), ["a", "shut"]);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_and_the_permissions_stay() {
        use std::os::unix::fs::PermissionsExt;
        let d = Folder::new("link");
        let (a, l) = (d.file("a"), d.file("l"));
        std::fs::write(&a, "a").unwrap();
        std::fs::set_permissions(&a, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::os::unix::fs::symlink(&a, &l).unwrap();
        commit(&[write(&l, Some("a"), "b")]).unwrap();
        assert!(std::fs::symlink_metadata(&l).unwrap().is_symlink());
        assert_eq!(read(&a).unwrap().unwrap(), "b");
        let mode = std::fs::metadata(&a).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn a_new_file_gets_an_include_in_the_main_files_endings() {
        let d = Folder::new("include");
        let (main, new) = (d.file("main.bean"), d.file("y/2021.bean"));
        let old = "option \"title\" \"x\"\r\n2020-01-01 open Assets:A\r\n";
        std::fs::write(&main, old).unwrap();
        let c = prepare(&main, vec![write(&new, None, "2021-01-01 open Assets:B\n")]).unwrap();
        assert!(c.added.is_empty());
        c.commit().unwrap();
        let now = read(&main).unwrap().unwrap();
        assert_eq!(now, format!("{old}include \"y/2021.bean\"\r\n"));
        let c = prepare(
            &main,
            vec![write(&new, Some("x"), "2021-01-01 open Assets:A\n")],
        )
        .unwrap();
        assert_eq!(c.added.len(), 1);
    }
}
