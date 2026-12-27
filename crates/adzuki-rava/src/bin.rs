//! Documents taken away and brought back (docs/shared.md). One taken away is copied to a folder of adzuki's own first,
//! outside the ledger's, where neither git nor a backup picks it up; it stays there for thirty days, with what the
//! entries said of it.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use adzuki_core::data::{Directive, Kind, Meta, MetaValue};
use adzuki_core::{FileId, path};
use adzuki_edit::{TextEdit, apply, intent};
use adzuki_syntax::{TokenKind, lex, parse_date, unescape};
use serde_json::{Value, json};

use crate::book::Book;
use crate::edit::{Desk, Done, No, accounts_of, entry_source, short, source, text};

const DAYS: u64 = 30;
const DAY: u64 = 24 * 60 * 60;

pub struct Bin {
    dir: PathBuf,
}

/// One that can be brought back.
pub struct Gone {
    pub id: String,
    pub name: String,
    /// The days left.
    pub days: u64,
}

fn seconds(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO)
        .as_secs()
}

impl Bin {
    /// The user's: in `$ADZUKI_DATA`, or `adzuki` where the system keeps programs' data.
    pub fn user() -> Option<Self> {
        let var = |n: &str| {
            std::env::var_os(n)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let dir = var("ADZUKI_DATA").or_else(|| {
            let home = var("HOME");
            let base = if cfg!(target_os = "macos") {
                home?.join("Library/Application Support")
            } else {
                var("XDG_DATA_HOME").or_else(|| Some(home?.join(".local/share")))?
            };
            Some(base.join("adzuki"))
        })?;
        Some(Self::at(&dir))
    }

    pub fn at(dir: &Path) -> Self {
        Self {
            dir: dir.join("documents"),
        }
    }

    /// What was taken from the ledger, the last first. What has been here too long goes.
    pub fn list(&self, root: &str) -> Vec<Gone> {
        let now = seconds(SystemTime::now());
        let mut all = Vec::new();
        for d in fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            let Some((id, v)) = d
                .file_name()
                .into_string()
                .ok()
                .and_then(|id| Some((self.read(&id)?, id)))
                .map(|(v, id)| (id, v))
            else {
                continue;
            };
            let age = now.saturating_sub(v["at"].as_u64().unwrap_or(now)) / DAY;
            if age >= DAYS {
                let _ = fs::remove_dir_all(d.path());
            } else if v["ledger"] == root {
                let name = text(&v, "path").rsplit('/').next().unwrap_or("").to_owned();
                all.push((
                    v["at"].as_u64(),
                    Gone {
                        id,
                        name,
                        days: DAYS - age,
                    },
                ));
            }
        }
        all.sort_by(|a, b| (b.0, &b.1.id).cmp(&(a.0, &a.1.id)));
        all.into_iter().map(|(_, g)| g).collect()
    }

    /// What is known of the one kept as `id`, a name this gave.
    fn read(&self, id: &str) -> Option<Value> {
        let own = !id.is_empty() && id.bytes().all(|b| b.is_ascii_hexdigit());
        let text = own.then(|| fs::read_to_string(self.dir.join(id).join("what.json")));
        serde_json::from_str(&text?.ok()?).ok()
    }

    /// Copies a file here, whole, before anything of it goes.
    fn keep(&self, root: &str, file: &str, said: &[Value]) -> io::Result<String> {
        let now = SystemTime::now();
        let id = format!(
            "{:x}",
            now.duration_since(UNIX_EPOCH)
                .unwrap_or(Duration::ZERO)
                .as_nanos()
        );
        make(&self.dir)?;
        let dir = self.dir.join(&id);
        fs::create_dir(&dir)?;
        let kept = (|| {
            let body = fs::read(file)?;
            fs::write(dir.join("file"), &body)?;
            if fs::read(dir.join("file"))? != body {
                return Err(io::Error::other("the copy differs"));
            }
            let what = json!({"ledger": root, "path": file, "at": seconds(now), "said": said});
            fs::write(dir.join("what.json"), what.to_string())
        })();
        if kept.is_err() {
            let _ = fs::remove_dir_all(&dir);
        }
        kept.map(|()| id)
    }

    fn drop(&self, id: &str) {
        let _ = fs::remove_dir_all(self.dir.join(id));
    }
}

/// The folder, for the user's eyes only.
fn make(dir: &Path) -> io::Result<()> {
    let mut b = fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(dir)
}

fn metas(d: &Directive) -> impl Iterator<Item = &Meta> {
    let of_postings = match &d.kind {
        Kind::Transaction { postings, .. } => postings.as_slice(),
        _ => &[],
    };
    std::iter::once(&d.meta).chain(of_postings.iter().filter_map(|p| p.meta.as_ref()))
}

/// The documents entries name in their metadata: those can be taken out of them.
pub fn named(book: &Book) -> HashSet<String> {
    let written = book.ledger.directives.iter().zip(&book.ids);
    let mut all = HashSet::new();
    for (d, _) in written.filter(|(_, id)| id.is_some()) {
        for (k, v) in metas(d).flat_map(|m| &m.entries) {
            if let (true, MetaValue::Str(s)) = (k.starts_with("document"), v) {
                let found = book.document(s, &d.meta.file, &accounts_of(d));
                all.extend(found.map(str::to_owned));
            }
        }
    }
    all
}

/// An entry's text without the metadata that names `document`; the lines go whole.
fn without(book: &Book, d: &Directive, was: &str, document: &str) -> String {
    let mut tokens = lex(FileId(0), was);
    tokens.retain(|t| t.kind != TokenKind::Whitespace);
    let accounts = accounts_of(d);
    let mut edits = Vec::new();
    for pair in tokens.windows(3) {
        let [key, _, value] = pair else { continue };
        if key.kind != TokenKind::Key || value.kind != TokenKind::String {
            continue;
        }
        let s = value.text(was);
        let s = unescape(s);
        if key.text(was).starts_with("document")
            && book.document(&s, &d.meta.file, &accounts) == Some(document)
        {
            let start = was[..key.span.start as usize]
                .rfind('\n')
                .map_or(0, |i| i + 1);
            let end = value.span.end as usize;
            let end = was[end..].find('\n').map_or(was.len(), |i| end + i + 1);
            edits.push(TextEdit::replace(start..end, ""));
        }
    }
    apply(was, &edits)
}

/// The ledger's files as they will be, and what was said in them.
type Unsaid = (Vec<(String, String)>, Vec<Value>);

/// Takes a document out of the entries that name it; `whole` ones, written for it alone, go too.
fn unsay(book: &Book, document: &str, whole: bool) -> Result<Unsaid, No> {
    let mut files: Vec<(&str, Vec<TextEdit>)> = Vec::new();
    let mut said = Vec::new();
    let written = book.ledger.directives.iter().zip(&book.ids);
    for (d, id) in written.filter_map(|(d, id)| Some((d, (*id)?))) {
        let own = matches!(&d.kind, Kind::Document { filename, .. } if filename == document);
        let (_, file, span, was) = entry_source(book, id).ok_or(No::NotThere)?;
        let src = source(book, file).ok_or(No::NotThere)?;
        let (now, edit) = if own && whole {
            (String::new(), intent::delete(src, span))
        } else {
            let now = without(book, d, &was, document);
            if now == was {
                continue;
            }
            let edit = intent::change(src, span, &now);
            (now, edit)
        };
        said.push(json!({"file": file, "date": d.date.to_string(), "was": was, "now": now}));
        match files.iter_mut().find(|(f, _)| *f == file) {
            Some((_, all)) => all.push(edit),
            None => files.push((file, vec![edit])),
        }
    }
    let mut out = Vec::new();
    for (file, mut edits) in files {
        edits.sort_by_key(|e| e.range.start);
        let src = source(book, file).ok_or(No::NotThere)?;
        out.push((file.to_owned(), apply(src, &edits)));
    }
    Ok((out, said))
}

/// `src` with the entry back as it was, if what it became is there, once.
fn say_again(src: &str, v: &Value) -> Option<String> {
    let (was, now) = (text(v, "was"), text(v, "now"));
    if now.is_empty() {
        let (y, m, d) = parse_date(text(v, "date"))?;
        let date = adzuki_core::Date::new(y.into(), m.into(), d.into())?;
        return Some(apply(src, &intent::place_dated(src, date, was).edits));
    }
    // the file's last line may have no end
    let whole = format!("{src}\n");
    let whole = if src.ends_with('\n') { src } else { &whole };
    let starts = |i: &usize| *i == 0 || whole.as_bytes()[i - 1] == b'\n';
    let mut at = whole.match_indices(now).map(|(i, _)| i).filter(starts);
    match (at.next(), at.next()) {
        (Some(i), None) => Some(format!("{}{was}{}", &whole[..i], &whole[i + now.len()..])),
        _ => None,
    }
}

impl Desk<'_> {
    fn known<'a>(&self, book: &'a Book, v: &Value) -> Result<&'a str, No> {
        let file = text(v, "file");
        let mut all = book.documents.iter().map(|(_, f)| f.as_str());
        all.find(|f| *f == file).ok_or(No::NotThere)
    }

    /// A document taken out of the entries that name it; the file stays.
    pub fn unlink_document(&self, v: &Value) -> Done {
        let book = self.book();
        let (new, said) = unsay(&book, self.known(&book, v)?, false)?;
        if said.is_empty() {
            return Err(No::NotThere);
        }
        self.write(&book, new, Some(false))
    }

    /// A document taken away, and what names it. The copy is made first, the file goes last.
    pub fn discard_document(&self, bin: Option<&Bin>, v: &Value) -> Done {
        let bin = bin.ok_or(No::NotThere)?;
        let book = self.book();
        let file = self.known(&book, v)?;
        let io = |e: io::Error| No::Wrong(format!("{}: {e}", short(&book, file)));
        let (new, said) = unsay(&book, file, true)?;
        let id = bin.keep(&self.root(), file, &said).map_err(io)?;
        if !new.is_empty() {
            self.write(&book, new, Some(false))
                .inspect_err(|_| bin.drop(&id))?;
        }
        fs::remove_file(file).map_err(io)?;
        Ok(json!({"version": self.version()}))
    }

    /// A document brought back where it was, and in the entries that named it if they are as they were left.
    pub fn restore_document(&self, bin: Option<&Bin>, v: &Value) -> Done {
        let bin = bin.ok_or(No::NotThere)?;
        let id = text(v, "id");
        let kept = bin.read(id).filter(|k| k["ledger"] == *self.root());
        let kept = kept.ok_or(No::NotThere)?;
        let to = text(&kept, "path");
        let book = self.book();
        let io = |e: io::Error| No::Wrong(format!("{}: {e}", short(&book, to)));
        let body = fs::read(bin.dir.join(id).join("file")).map_err(io)?;
        fs::create_dir_all(path::dirname(to)).map_err(io)?;
        self.create(&book, to, &body)?;
        let book = self.book();
        let mut files: Vec<(String, String)> = Vec::new();
        let mut left = false;
        for s in kept["said"].as_array().into_iter().flatten() {
            let file = text(s, "file");
            let at = files.iter().position(|(f, _)| f == file);
            let src = at.map_or_else(|| source(&book, file), |i| Some(&files[i].1));
            match (src.and_then(|src| say_again(src, s)), at) {
                (Some(new), Some(i)) => files[i].1 = new,
                (Some(new), None) => files.push((file.to_owned(), new)),
                (None, _) => left = true,
            }
        }
        if !files.is_empty() && self.write(&book, files, Some(false)).is_err() {
            left = true;
        }
        bin.drop(id);
        let said = left.then(|| self.w().not_named_again);
        Ok(json!({"version": self.version(), "said": said}))
    }
}
