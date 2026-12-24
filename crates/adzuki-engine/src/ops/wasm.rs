//! WASM plugins (docs/extensions.md), as the engine sees them: what runs them is a [`Host`], which a program registers.
//! The engine itself has none, so that the apps don't carry one.

use std::sync::{Arc, OnceLock};

use adzuki_core::data::{Directive, Error, ErrorKind, Kind};
use adzuki_core::path;
use adzuki_syntax::options::Options;

use super::{Context, Entries, load_error};

/// One change a plugin makes to the entries it was given.
#[derive(Clone, Debug)]
pub enum Change {
    Add(Directive),
    /// The entry at this place becomes another.
    Replace(usize, Directive),
    Remove(usize),
}

/// What a plugin gives back. No entry is changed twice, and every place is of an entry there.
#[derive(Clone, Debug, Default)]
pub struct Outcome {
    pub changes: Vec<Change>,
    /// Messages, each with the place of the entry it is about.
    pub problems: Vec<(Option<usize>, String)>,
}

/// Runs a plugin: `wasm` is its file, `path` where that is.
pub trait Host: Send + Sync {
    fn run(
        &self,
        path: &str,
        wasm: &[u8],
        entries: &[Arc<Directive>],
        options: &Options,
        config: Option<&str>,
    ) -> Result<Outcome, String>;
}

static HOST: OnceLock<&'static dyn Host> = OnceLock::new();

/// From here on every load of this process runs WASM plugins with `host`. The first one registered stays.
pub fn register(host: &'static dyn Host) {
    let _ = HOST.set(host);
}

/// An entry before and after.
pub type Made = (Option<Arc<Directive>>, Option<Arc<Directive>>);

/// A plugin that ran, or was to.
#[derive(Clone, Debug)]
pub struct Ran {
    /// Its file, absolute.
    pub path: String,
    /// Whether it did what it is for; otherwise an error says why not.
    pub done: bool,
    /// What it made of the entries: each one before, unless it is new, and after, unless it is gone.
    pub made: Vec<Made>,
}

/// Whether a file may have adzuki's extensions.
pub fn extended(file: &str) -> bool {
    file.ends_with(".adzuki")
}

pub fn is_wasm(plugin: &str) -> bool {
    plugin.ends_with(".wasm")
}

pub(super) fn run(
    name: &str,
    config: Option<&str>,
    entries: Entries,
    errors: &mut Vec<Error>,
    ctx: &Context,
) -> (Entries, Ran) {
    let at = path::normalize(&path::join(path::dirname(ctx.filename), name));
    let mut ran = Ran {
        path: at.clone(),
        done: false,
        made: Vec::new(),
    };
    let wasm = ctx.fs.read_bytes(&at).map_err(|e| e.to_string());
    let outcome = wasm.and_then(|wasm| {
        let host = HOST.get().ok_or("this build of adzuki runs no plugins")?;
        host.run(&at, &wasm, &entries, ctx.options, config)
    });
    let outcome = match outcome {
        Ok(o) => o,
        Err(why) => {
            errors.push(load_error(format!(
                "Error applying plugin \"{name}\": {why}"
            )));
            return (entries, ran);
        }
    };
    ran.done = true;
    for (place, message) in outcome.problems {
        let of = place.and_then(|i| entries.get(i)).map(|d| &d.meta);
        errors.push(Error {
            kind: ErrorKind::PluginError,
            file: of.map_or(&*at, |m| &*m.file).to_owned(),
            line: of.map_or(0, |m| m.line),
            message,
        });
    }
    let from: Arc<str> = format!("<{}>", at.rsplit('/').next().unwrap_or(name)).into();
    let mut added = 0;
    let mut out: Vec<Option<Arc<Directive>>> = entries.into_iter().map(Some).collect();
    for c in outcome.changes {
        match c {
            Change::Add(mut d) => {
                // no two have one place, which is what a query's `id` is made from
                added += 1;
                (d.meta.file, d.meta.line) = (from.clone(), added);
                if let Kind::Transaction { postings, .. } = &mut d.kind {
                    for m in postings.iter_mut().filter_map(|p| p.meta.as_mut()) {
                        (m.file, m.line) = (from.clone(), added);
                    }
                }
                let d = Arc::new(d);
                ran.made.push((None, Some(d.clone())));
                out.push(Some(d));
            }
            Change::Replace(i, d) => {
                let d = Arc::new(d);
                let old = out[i].replace(d.clone());
                ran.made.push((old, Some(d)));
            }
            Change::Remove(i) => ran.made.push((out[i].take(), None)),
        }
    }
    (out.into_iter().flatten().collect(), ran)
}

#[cfg(test)]
mod tests {
    use crate::{FileSource, SourceError, Stage, WalkDir, load};

    struct Files(&'static str);

    impl FileSource for Files {
        fn read(&self, _: &str) -> Result<String, SourceError> {
            Ok(self.0.into())
        }
        fn read_bytes(&self, _: &str) -> Result<Vec<u8>, SourceError> {
            Ok(b"\0asm\x01\0\0\0".to_vec())
        }
        fn glob(&self, _: &str) -> Result<Vec<String>, SourceError> {
            Ok(Vec::new())
        }
        fn exists(&self, _: &str) -> bool {
            true
        }
        fn walk(&self, _: &str) -> Result<Vec<WalkDir>, SourceError> {
            Ok(Vec::new())
        }
    }

    const LEDGER: &str = "plugin \"p.wasm\"\n2024-01-01 open Assets:A\n";

    /// Ledger X's build: a plugin is an error, never passed over.
    #[test]
    fn without_a_host_a_plugin_is_an_error() {
        let l = load("/l/main.adzuki", &Files(LEDGER), Stage::Full);
        assert_eq!(l.directives.len(), 1);
        let all: Vec<&str> = l.errors.iter().map(|e| &*e.message).collect();
        let want = "Error applying plugin \"p.wasm\": this build of adzuki runs no plugins";
        assert_eq!(all, [want]);
        assert!(!l.plugins[0].done);
    }

    #[test]
    fn a_plain_file_has_no_extensions() {
        let l = load("/l/main.beancount", &Files(LEDGER), Stage::Full);
        let all: Vec<&str> = l.errors.iter().map(|e| &*e.message).collect();
        assert_eq!(
            all,
            ["Error importing \"p.wasm\": adzuki runs no Python plugins"]
        );
        assert!(l.plugins.is_empty());
    }
}
