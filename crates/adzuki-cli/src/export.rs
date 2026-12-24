//! `adzuki export`: a ledger as plain Beancount (docs/extensions.md).

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use adzuki_core::data::{Directive, Error, ErrorKind, Kind, Meta, MetaValue};
use adzuki_core::{FileId, Span, path};
use adzuki_engine::ops::wasm::{extended, is_wasm};
use adzuki_engine::{FsSource, Parsed, Stage, load, load_parsed};
use adzuki_syntax::{TokenKind, lex, python_value};

#[derive(clap::Args)]
pub struct Args {
    ledger: String,
    /// The folder to make, which must not exist yet.
    #[arg(long)]
    to: PathBuf,
}

pub fn run(a: &Args) -> ExitCode {
    let Some(ledger) = crate::load_whole(&a.ledger, "adzuki export") else {
        return ExitCode::FAILURE;
    };
    match export(&ledger, &a.to) {
        Ok(done) => {
            for e in done.told {
                eprintln!("{}:{}: {}", e.file, e.line, e.message);
            }
            println!("{}", done.main.display());
            ExitCode::SUCCESS
        }
        Err(why) => {
            eprintln!("adzuki export: {why}");
            eprintln!("adzuki export: nothing was written");
            ExitCode::FAILURE
        }
    }
}

struct Done {
    main: PathBuf,
    /// What plugins reported, which a plain ledger can't say.
    told: Vec<Error>,
}

/// A place in a file, and what goes there instead.
type Edit = (Range<usize>, String);

fn export(ledger: &Parsed, to: &Path) -> Result<Done, String> {
    if let Some(p) = ledger.plugins.iter().find(|p| !p.done) {
        return Err(format!("the plugin {} failed, see `adzuki check`", p.path));
    }
    let to = std::path::absolute(to).map_err(|e| e.to_string())?;
    if to.symlink_metadata().is_ok() {
        return Err(format!("{} exists", to.display()));
    }
    let (Some(parent), Some(name)) = (to.parent(), to.file_name()) else {
        return Err(format!("{} can't be made", to.display()));
    };
    let root = &ledger.files[0].path;
    let contents = adzuki_history::backup::contents(ledger);
    let base = contents.base.trim_end_matches('/').to_owned();

    let made = Changes::of(ledger);
    let mut out: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    for f in &contents.files {
        if ledger.plugins.iter().any(|p| p.path == *f) {
            continue;
        }
        let bytes = match ledger.files.iter().find(|l| l.path == *f) {
            Some(l) => file(ledger, l, &made)?.into_bytes(),
            None => std::fs::read(f).map_err(|e| format!("{f}: {e}"))?,
        };
        let name = plain_name(&f[base.len() + 1..]);
        if out.insert(name.clone(), bytes).is_some() {
            return Err(format!("two files would be {name}"));
        }
    }
    let folder = path::dirname(root)[base.len()..].trim_start_matches('/');
    let main = plain_name(&root[base.len() + 1..]);
    if !made.added.is_empty() {
        let free = |n: &String| !out.contains_key(&at(folder, n));
        let name = std::iter::once("plugins.beancount".to_owned())
            .chain((2..).map(|n| format!("plugins-{n}.beancount")))
            .find(free)
            .expect("some number is free");
        let added: Vec<Directive> = made
            .added
            .iter()
            .map(|d| near(d, path::dirname(root)))
            .collect();
        let text = adzuki_edit::print::ledger(&added);
        out.insert(at(folder, &name), text.trim_start_matches('\n').into());
        let text = out.get_mut(&main).expect("the main file is there");
        if !text.is_empty() && !text.ends_with(b"\n") {
            text.push(b'\n');
        }
        text.extend(format!("\ninclude \"{name}\"\n").bytes());
    }

    // beside the folder to be, under another name until it is known to be right
    let temporary = parent.join(format!(
        "{}.partial-{}",
        name.to_string_lossy(),
        std::process::id()
    ));
    std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    std::fs::create_dir(&temporary).map_err(|e| format!("{}: {e}", temporary.display()))?;
    let done = write(&temporary, &out, ledger, &base)
        .and_then(|()| check(&temporary, &main, ledger, &base))
        .and_then(|()| {
            std::fs::rename(&temporary, &to).map_err(|e| format!("{}: {e}", to.display()))
        });
    if let Err(why) = done {
        // made just above, with nothing in it but what this wrote
        let _ = std::fs::remove_dir_all(&temporary);
        return Err(why);
    }
    Ok(Done {
        main: to.join(main),
        told: (ledger.errors.iter())
            .filter(|e| e.kind == ErrorKind::PluginError)
            .cloned()
            .collect(),
    })
}

fn at(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_owned()
    } else {
        format!("{folder}/{name}")
    }
}

fn plain_name(name: &str) -> String {
    name.strip_suffix(".adzuki")
        .map_or_else(|| name.to_owned(), |n| format!("{n}.beancount"))
}

/// An entry of a file that plugins changed: its file and bytes, as booked, and what it is in the end.
type Placed = (FileId, Range<usize>, Arc<Directive>, Option<Arc<Directive>>);

/// What the plugins did, together.
struct Changes {
    placed: Vec<Placed>,
    added: Vec<Arc<Directive>>,
}

impl Changes {
    fn of(ledger: &Parsed) -> Self {
        // what is written at each place: a plugin's entry may have the span of the one it was made from
        let written = load_parsed(&ledger.files[0].path, &FsSource);
        let kinds: HashMap<(&str, u32), &str> = (written.directives.iter())
            .map(|d| ((&*d.meta.file, d.span.start), d.type_name()))
            .collect();
        let mut c = Self {
            placed: Vec::new(),
            added: Vec::new(),
        };
        for (old, new) in ledger.plugins.iter().flat_map(|p| &p.made) {
            let Some(old) = old else {
                c.added.extend(new.clone());
                continue;
            };
            if let Some(i) = c.added.iter().position(|a| Arc::ptr_eq(a, old)) {
                match new {
                    Some(n) => c.added[i] = n.clone(),
                    None => drop(c.added.remove(i)),
                }
                continue;
            }
            let (id, r) = (old.span.file, old.span.range());
            // an entry another plugin made has no place: the check at the end tells if that matters
            let kind = kinds.get(&(&*old.meta.file, old.span.start));
            if r.is_empty() || kind != Some(&old.type_name()) {
                continue;
            }
            match c.placed.iter_mut().find(|p| p.0 == id && p.1 == r) {
                Some(p) => p.3 = new.clone(),
                None => c.placed.push((id, r, old.clone(), new.clone())),
            }
        }
        c
    }
}

/// The entry with a document's path as `folder`'s files would write it.
fn near(d: &Directive, folder: &str) -> Directive {
    let mut d = d.clone();
    if let Kind::Document { filename, .. } = &mut d.kind
        && let Some(rest) = filename.strip_prefix(&format!("{}/", folder.trim_end_matches('/')))
    {
        *filename = rest.to_owned();
    }
    d
}

/// A ledger file's text in the plain ledger.
fn file(ledger: &Parsed, f: &adzuki_engine::SourceFile, made: &Changes) -> Result<String, String> {
    let text = &*f.text;
    let mut edits: Vec<Edit> = Vec::new();
    for (_, r, old, new) in made.placed.iter().filter(|p| p.0 == f.id) {
        if new.as_ref().is_some_and(|n| n == old) {
            continue;
        }
        edits.push(match new {
            None => (whole_lines(text, r), String::new()),
            Some(new) => rewritten(text, r, old, &near(new, path::dirname(&f.path))),
        });
    }
    let main = f.id == ledger.files[0].id;
    let tokens: Vec<_> = lex(FileId(0), text)
        .into_iter()
        .filter(|t| !t.kind.is_trivia())
        .collect();
    for w in tokens.windows(2) {
        if w[1].kind != TokenKind::String {
            continue;
        }
        let r = w[1].span.range();
        let name = named(&w[1], text);
        match w[0].kind {
            TokenKind::Include if name.starts_with('/') => {
                return Err(format!(
                    "{} includes {name:?} by its whole path, which would still be the old file",
                    f.path
                ));
            }
            TokenKind::Include if extended(&name) => {
                // before the closing quote
                let end = r.end - 1;
                edits.push((end - ".adzuki".len()..end, ".beancount".into()));
            }
            TokenKind::Plugin if main && extended(&f.path) && is_wasm(&name) => {
                let start = w[0].span.range().start;
                let config = tokens
                    .iter()
                    .find(|t| t.span.range().start >= r.end)
                    .filter(|t| t.kind == TokenKind::String);
                let end = config.map_or(r.end, |t| t.span.range().end);
                for (i, _) in text[start..end].match_indices('\n') {
                    edits.push((start + i + 1..start + i + 1, "; ".into()));
                }
                edits.push((start..start, "; ".into()));
            }
            _ => {}
        }
    }
    edits.sort_by_key(|e| std::cmp::Reverse(e.0.start));
    let mut out = text.to_owned();
    let mut before = usize::MAX;
    for (r, with) in edits {
        if r.end > before {
            return Err(format!("{}: two entries on one line", f.path));
        }
        before = r.start;
        out.replace_range(r, &with);
    }
    Ok(out)
}

fn named(t: &adzuki_syntax::Token, text: &str) -> String {
    python_value(t.kind, t.text(text)).unwrap_or_default()
}

/// The entry's lines, with the last one's end.
fn whole_lines(text: &str, r: &Range<usize>) -> Range<usize> {
    let end = text[r.end..]
        .find('\n')
        .map_or(text.len(), |i| r.end + i + 1);
    r.start..if text[..r.end].ends_with('\n') {
        r.end
    } else {
        end
    }
}

/// What to write for an entry a plugin changed: only what stands before the postings when they are the same, so
/// that they stay as they were written.
fn rewritten(text: &str, r: &Range<usize>, old: &Directive, new: &Directive) -> Edit {
    let print = |d: &Directive| {
        let t = adzuki_edit::print::ledger([d]);
        t.trim_start_matches('\n').to_owned()
    };
    if let (Kind::Transaction { postings: was, .. }, Kind::Transaction { postings, .. }) =
        (&old.kind, &new.kind)
        && was == postings
        && let Some(first) = was
            .iter()
            .map(|p| p.span.range().start)
            .filter(|&s| r.contains(&s))
            .min()
        && let Some(line) = text[..first].rfind('\n').filter(|&n| n > r.start)
    {
        let mut head = new.clone();
        if let Kind::Transaction { postings, .. } = &mut head.kind {
            postings.clear();
        }
        return (r.start..line + 1, print(&head));
    }
    let lines = whole_lines(text, r);
    let mut t = print(new);
    if !text[lines.clone()].ends_with('\n') {
        t.truncate(t.trim_end().len());
    }
    (lines, t)
}

fn write(
    folder: &Path,
    files: &BTreeMap<String, Vec<u8>>,
    ledger: &Parsed,
    base: &str,
) -> Result<(), String> {
    let failed = |p: &Path, e: std::io::Error| format!("{}: {e}", p.display());
    for (name, bytes) in files {
        let p = folder.join(name);
        let up = p.parent().unwrap_or(folder);
        std::fs::create_dir_all(up).map_err(|e| failed(up, e))?;
        std::fs::write(&p, bytes).map_err(|e| failed(&p, e))?;
    }
    // a documents folder with nothing in it is still one
    let root = path::dirname(&ledger.files[0].path);
    if let Some(adzuki_syntax::options::OptValue::List(all)) = ledger.options.get("documents") {
        for d in all {
            if let adzuki_syntax::options::OptValue::Str(d) = d
                && let at = path::normalize(&path::join(root, d))
                && let Some(inside) = at.strip_prefix(&format!("{base}/"))
                && Path::new(&at).is_dir()
            {
                let p = folder.join(inside);
                std::fs::create_dir_all(&p).map_err(|e| failed(&p, e))?;
            }
        }
    }
    Ok(())
}

/// Loads what was written and compares it with the ledger, which must also still find the same files.
fn check(folder: &Path, main: &str, ledger: &Parsed, base: &str) -> Result<(), String> {
    let root = &ledger.files[0].path;
    if load_parsed(root, &FsSource).sorted_paths() != ledger.sorted_paths() {
        return Err("the ledger would include the new folder's files too: put it elsewhere".into());
    }
    let new_root = folder.join(main).to_string_lossy().into_owned();
    let plain = load(&new_root, &FsSource, Stage::Full);
    let new_base = folder.to_string_lossy().into_owned();
    let (mut was, mut is) = (seen(ledger, base), seen(&plain, &new_base));
    was.sort();
    is.sort();
    if was == is {
        return Ok(());
    }
    let missing = was.iter().find(|x| is.binary_search(x).is_err());
    let extra = is.iter().find(|x| was.binary_search(x).is_err());
    let mut why = String::from("the plain ledger isn't the same");
    if let Some(m) = missing {
        why += &format!("; it lacks\n{}", m.1);
    }
    if let Some(e) = extra {
        why += &format!("\nit has\n{}", e.1);
    }
    if missing.is_none() && extra.is_none() {
        why += ": something is there more or fewer times";
    }
    Err(why)
}

/// Every entry and error, without where it is.
fn seen(ledger: &Parsed, base: &str) -> Vec<(String, String)> {
    let inside = |s: &str| {
        s.replace(&format!("{base}/"), "")
            .replace(".adzuki", ".beancount")
    };
    let entries = ledger.directives.iter().map(|d| {
        let mut d = (**d).clone();
        d.span = Span::new(FileId(0), 0, 0);
        bare(&mut d.meta);
        match &mut d.kind {
            Kind::Transaction { postings, .. } => {
                for p in postings {
                    p.span = d.span;
                    bare(p.meta.get_or_insert_default());
                }
            }
            Kind::Document { filename, .. } => *filename = inside(filename),
            _ => {}
        }
        // everything it has, and how to show it
        (
            format!("{d:?}"),
            adzuki_edit::print::ledger([&d]).trim().to_owned(),
        )
    });
    let errors = (ledger.errors.iter())
        .filter(|e| e.kind != ErrorKind::PluginError)
        .map(|e| {
            let shown = format!("{}: {}", e.kind.name(), inside(&e.message));
            (shown.clone(), shown)
        });
    entries.chain(errors).collect()
}

/// Only what the user wrote, in one order.
fn bare(m: &mut Meta) {
    (m.file, m.line) = ("".into(), 0);
    m.entries.retain(|(k, _)| !k.starts_with("__"));
    for (_, v) in &mut m.entries {
        // printed as text, and to Beancount both are
        if let MetaValue::Account(s) = v {
            *v = MetaValue::Str(std::mem::take(s));
        }
    }
    m.entries.sort_by(|a, b| a.0.cmp(&b.0));
}
