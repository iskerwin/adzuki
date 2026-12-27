//! A document's text: a PDF's own, else what tesseract sees in its pages or in a picture.

use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// Files larger than this aren't read.
const LARGEST: u64 = 100 << 20;
/// The most pages of a scan looked at.
const PAGES: usize = 10;
/// The most text kept of one document.
const MOST: usize = 1 << 20;
const PATIENCE: Duration = Duration::from_secs(60);

/// Where the text comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum By {
    /// The file has it.
    Itself,
    /// Recognized in a picture, so with mistakes.
    Seen,
    /// It can't be read.
    Nothing,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Text {
    pub by: By,
    /// The text, or why there is none.
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failed {
    /// A program that isn't installed.
    Missing(&'static str),
    /// This file can't be read, now or later.
    File(String),
}

impl std::fmt::Display for Failed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing(p @ "tesseract") => write!(f, "{p} is needed to read pictures and scans"),
            Self::Missing(p) => write!(f, "{p} (from poppler) is needed to read PDF files"),
            Self::File(why) => f.write_str(why),
        }
    }
}

enum Kind {
    Pdf,
    Picture,
    /// A picture tesseract doesn't know, which macOS can turn into one it does.
    Heic,
    Plain,
}

fn kind(path: &str) -> Option<Kind> {
    let name = path.rsplit('/').next()?;
    let (_, end) = name.rsplit_once('.')?;
    Some(match &*end.to_ascii_lowercase() {
        "pdf" => Kind::Pdf,
        "png" | "jpg" | "jpeg" | "tif" | "tiff" | "webp" | "bmp" | "gif" => Kind::Picture,
        "heic" | "heif" => Kind::Heic,
        "txt" | "md" | "csv" => Kind::Plain,
        _ => return None,
    })
}

/// Whether there is text to look for in a file of this name.
pub fn readable(path: &str) -> bool {
    kind(path).is_some()
}

/// What `program` writes, given `input`; stopped when it takes too long.
fn run(program: &'static str, args: &[&str], input: Option<Vec<u8>>) -> Result<Vec<u8>, Failed> {
    let mut child = Command::new(program)
        .args(args)
        .env("OMP_THREAD_LIMIT", "1")
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => Failed::Missing(program),
            _ => Failed::File(format!("{program}: {e}")),
        })?;
    let writer = (child.stdin.take().zip(input))
        .map(|(mut to, bytes)| std::thread::spawn(move || drop(to.write_all(&bytes))));
    let mut from = child.stdout.take().expect("a piped stdout");
    let reader = std::thread::spawn(move || {
        let mut out = Vec::new();
        from.read_to_end(&mut out).map(|_| out)
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) if started.elapsed() < PATIENCE => {
                std::thread::sleep(Duration::from_millis(5));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    if let Some(w) = writer {
        let _ = w.join();
    }
    let out = reader.join().ok().and_then(Result::ok).unwrap_or_default();
    match status {
        Some(s) if s.success() => Ok(out),
        Some(_) => Err(Failed::File(format!("{program} can't read it"))),
        None => Err(Failed::File(format!("{program} took too long"))),
    }
}

/// The languages tesseract is asked to see: Chinese and English, those of them it has.
fn languages() -> Result<&'static str, Failed> {
    static FOUND: OnceLock<String> = OnceLock::new();
    if let Some(f) = FOUND.get() {
        return Ok(f);
    }
    let out = run("tesseract", &["--list-langs"], None)?;
    let out = String::from_utf8_lossy(&out);
    let has = |l: &&str| out.lines().any(|x| x.trim() == *l);
    let own: Vec<&str> = ["chi_sim", "chi_tra", "eng"]
        .into_iter()
        .filter(has)
        .collect();
    Ok(FOUND.get_or_init(|| own.join("+")))
}

fn see(picture: &str, bytes: Option<Vec<u8>>) -> Result<String, Failed> {
    let languages = languages()?;
    // finding which way is up fails on a page with little text: then as it is
    let mut out = String::new();
    for mode in ["1", "3"] {
        let args = [picture, "stdout", "-l", languages, "--psm", mode];
        match run("tesseract", &args, bytes.clone()) {
            Ok(b) => out = String::from_utf8_lossy(&b).into_owned(),
            Err(Failed::File(_)) if mode == "1" => {}
            Err(e) => return Err(e),
        }
        if !blank(&out) {
            break;
        }
    }
    Ok(out)
}

/// Whether there is next to nothing: a scan's PDF may have a stray mark for text.
fn blank(text: &str) -> bool {
    text.chars().filter(|c| c.is_alphanumeric()).count() < 8
}

/// The text of the file at `path`, which is absolute. `scratch` is a folder for a picture on its way.
pub(crate) fn text(path: &str, scratch: &Path) -> Result<Text, Failed> {
    let kind = kind(path).ok_or_else(|| Failed::File("not a kind of file with text".into()))?;
    let size = std::fs::metadata(path).map_err(|e| Failed::File(e.to_string()))?;
    if size.len() > LARGEST {
        return Err(Failed::File("too large".into()));
    }
    let (by, mut text) = match kind {
        Kind::Plain => {
            let bytes = std::fs::read(path).map_err(|e| Failed::File(e.to_string()))?;
            (By::Itself, String::from_utf8_lossy(&bytes).into_owned())
        }
        Kind::Pdf => pdf(path)?,
        Kind::Picture => (By::Seen, see(path, None)?),
        Kind::Heic => {
            static NTH: AtomicUsize = AtomicUsize::new(0);
            let n = NTH.fetch_add(1, Ordering::Relaxed);
            let to = scratch.join(format!("picture-{}-{n}.png", std::process::id()));
            let name = to.to_string_lossy().into_owned();
            let done = run("sips", &["-s", "format", "png", path, "--out", &name], None);
            let seen = match done {
                Ok(_) => see(&name, None),
                Err(_) => Err(Failed::File(
                    "this kind of picture can't be read here".into(),
                )),
            };
            let _ = std::fs::remove_file(&to);
            (By::Seen, seen?)
        }
    };
    if text.len() > MOST {
        let end = (0..=MOST).rev().find(|i| text.is_char_boundary(*i));
        text.truncate(end.unwrap_or(0));
    }
    Ok(Text { by, text })
}

fn pdf(path: &str) -> Result<(By, String), Failed> {
    let own = run("pdftotext", &["-layout", "-enc", "UTF-8", path, "-"], None)?;
    let own = String::from_utf8_lossy(&own).into_owned();
    if !blank(&own) {
        return Ok((By::Itself, own));
    }
    let mut all = String::new();
    for page in 1..=PAGES {
        let n = page.to_string();
        let args = ["-r", "200", "-gray", "-png", "-f", &n, "-l", &n, path];
        let picture = match run("pdftoppm", &args, None) {
            Ok(p) if !p.is_empty() => p,
            // past the last page
            Ok(_) | Err(Failed::File(_)) if page > 1 => break,
            Ok(_) => return Err(Failed::File("it has no page".into())),
            Err(e) => return Err(e),
        };
        all += &see("stdin", Some(picture))?;
        all.push('\n');
    }
    Ok((By::Seen, all))
}

/// The most pages of a document shown as pictures.
const SHOWN: usize = 60;

/// How many pictures show a document that a browser doesn't show as one itself.
pub fn pages(path: &str) -> Result<usize, Failed> {
    let no = |why: &str| Err(Failed::File(why.to_owned()));
    if cfg!(target_family = "wasm") {
        return no("no program to show it with");
    }
    match kind(path) {
        Some(Kind::Pdf) => {
            let out = run("pdfinfo", &[path], None)?;
            let out = String::from_utf8_lossy(&out);
            let n = out.lines().find_map(|l| l.strip_prefix("Pages:"));
            match n.and_then(|n| n.trim().parse().ok()) {
                Some(n @ 1..=SHOWN) => Ok(n),
                Some(0) | None => no("it has no page"),
                Some(_) => no("it has too many pages"),
            }
        }
        Some(Kind::Picture | Kind::Heic) if std::fs::metadata(path).is_ok() => Ok(1),
        _ => no("it can't be shown as a picture"),
    }
}

/// A page of a document as a JPEG, large enough to print.
pub fn page(path: &str, page: usize) -> Result<Vec<u8>, Failed> {
    // no programs there, and asking for this one's number ends it
    if cfg!(target_family = "wasm") {
        return Err(Failed::File("no program to show it with".into()));
    }
    let n = page.to_string();
    if let Some(Kind::Pdf) = kind(path) {
        let args = [
            "-jpeg",
            "-scale-to",
            "1900",
            "-f",
            &n,
            "-l",
            &n,
            "-singlefile",
            path,
        ];
        return run("pdftoppm", &args, None);
    }
    static NTH: AtomicUsize = AtomicUsize::new(0);
    let nth = NTH.fetch_add(1, Ordering::Relaxed);
    let name = format!("adzuki-page-{}-{nth}.jpg", std::process::id());
    let to = std::env::temp_dir().join(name);
    let args = [
        "-s",
        "format",
        "jpeg",
        "-Z",
        "1900",
        path,
        "--out",
        &to.to_string_lossy(),
    ];
    let done = run("sips", &args, None)
        .and_then(|_| std::fs::read(&to).map_err(|e| Failed::File(e.to_string())));
    let _ = std::fs::remove_file(&to);
    done
}
