//! Writing new text into a ledger's file after checking it with the engine, as `add` and `import --write` do: a file
//! the ledger doesn't read yet gets an include in the main file, and the change is refused when it adds errors.

use std::collections::HashMap;

use adzuki_core::data::Error;
use adzuki_core::path;
use adzuki_edit::{TextEdit, apply};
use adzuki_engine::{FsSource, Overlay, Stage, load, load_parsed};

/// The files to write and the errors the change adds to the ledger at `root`.
pub struct Change {
    pub writes: Vec<(String, String)>,
    pub added: Vec<Error>,
}

/// `target`'s text made `new`, with the include the main file `root` then needs, checked against the ledger.
pub fn prepare(root: &str, target: &str, new: String) -> Result<Change, String> {
    let dir = root.rsplit_once('/').map_or("", |(d, _)| d);
    let mut writes = vec![(target.to_owned(), new.clone())];
    let mut overlay = Overlay::new(&FsSource);
    overlay.set(target.to_owned(), new);
    // a file the ledger doesn't read yet gets an include in the main file, unless a wildcard already reads it
    if !load_parsed(root, &overlay)
        .files
        .iter()
        .any(|f| f.path == target)
    {
        let main = std::fs::read_to_string(root).map_err(|e| format!("{root}: {e}"))?;
        let rel = target.strip_prefix(&format!("{dir}/")).unwrap_or(target);
        let line = format!("include {}\n", adzuki_edit::intent::quoted(rel));
        let at = include_point(&main);
        let lead = if at > 0 && !main[..at].ends_with('\n') {
            "\n"
        } else {
            ""
        };
        let main = apply(&main, &[TextEdit::insert(at, format!("{lead}{line}"))]);
        overlay.set(root.to_owned(), main.clone());
        writes.push((root.to_owned(), main));
    }
    let mut seen = messages(&load(root, &FsSource, Stage::Full).errors);
    let added = load(root, &overlay, Stage::Full)
        .errors
        .into_iter()
        .filter(|e| match seen.get_mut(&e.message) {
            Some(n) if *n > 0 => {
                *n -= 1;
                false
            }
            _ => true,
        })
        .collect();
    Ok(Change { writes, added })
}

/// The text of `target` now; empty when it doesn't exist yet.
pub fn read(target: &str) -> Result<String, String> {
    match std::fs::read_to_string(target) {
        Ok(t) => Ok(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(format!("{target}: {e}")),
    }
}

/// `target` normalized: an absolute path, or relative to the main file's folder.
pub fn target(root: &str, file: &str) -> String {
    let dir = root.rsplit_once('/').map_or("", |(d, _)| d);
    if file.starts_with('/') {
        path::normalize(file)
    } else {
        path::normalize(&format!("{dir}/{file}"))
    }
}

impl Change {
    pub fn commit(self) -> Result<(), String> {
        for (p, t) in self.writes {
            if let Some((d, _)) = p.rsplit_once('/') {
                std::fs::create_dir_all(d).map_err(|e| format!("{d}: {e}"))?;
            }
            std::fs::write(&p, t).map_err(|e| format!("{p}: {e}"))?;
        }
        Ok(())
    }
}

fn messages(errors: &[Error]) -> HashMap<String, usize> {
    let mut m = HashMap::new();
    for e in errors {
        *m.entry(e.message.clone()).or_default() += 1;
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
