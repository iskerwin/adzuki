//! A ledger as one zip file: every file it reads, the documents it names and its import configuration.

use std::collections::BTreeSet;
use std::io::{Cursor, Read, Seek, Write};

use adzuki_core::data::Kind;
use adzuki_core::path;
use adzuki_engine::Parsed;
use adzuki_report::options::FavaOptions;

pub struct Contents {
    /// The folder the names in the file start from.
    pub base: String,
    pub files: Vec<String>,
    /// What the ledger names and isn't there, or can't be read.
    pub missing: Vec<String>,
}

/// What a backup of the ledger has.
pub fn contents(ledger: &Parsed) -> Contents {
    let root = ledger.files.first().map_or("/", |f| f.path.as_str());
    let mut all: BTreeSet<String> = ledger.files.iter().map(|f| f.path.clone()).collect();
    for d in &ledger.directives {
        if let Kind::Document { filename, .. } = &d.kind {
            all.insert(path::normalize(filename));
        }
    }
    all.extend(adzuki_settings::find(root));
    all.extend(ledger.plugins.iter().map(|p| p.path.clone()));
    let fava = FavaOptions::new(ledger.directives.iter().map(|d| &**d));
    if let Some(c) = fava.import_config.filter(|c| !c.is_empty()) {
        let named = path::join(path::dirname(root), &c);
        // Rava takes the TOML file beside a Python one
        let toml = named.strip_suffix(".py").map(|s| format!("{s}.toml"));
        match toml.filter(|t| std::path::Path::new(t).is_file()) {
            Some(t) => {
                all.insert(t);
                if std::path::Path::new(&named).is_file() {
                    all.insert(named);
                }
            }
            None => {
                all.insert(named);
            }
        }
    }
    let mut missing = ledger.unread.clone();
    let mut files = Vec::new();
    for f in all {
        if std::path::Path::new(&f).is_file() {
            files.push(f);
        } else {
            missing.push(f);
        }
    }
    missing.sort();
    missing.dedup();
    let mut base = path::dirname(root).to_owned();
    while base != "/" && !files.iter().all(|f| f.starts_with(&format!("{base}/"))) {
        base = path::dirname(&base).to_owned();
    }
    Contents {
        base,
        files,
        missing,
    }
}

/// Writes the zip to `to`, then reads it back and compares every byte with what was put in.
pub fn write(c: &Contents, to: impl Read + Write + Seek) -> Result<(), String> {
    let mut zip = zip::ZipWriter::new(to);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .large_file(true)
        .unix_permissions(0o600);
    let base = c.base.trim_end_matches('/').len() + 1;
    let mut put = Vec::new();
    for f in &c.files {
        let bytes = std::fs::read(f).map_err(|e| format!("{f}: {e}"))?;
        let when = (std::fs::metadata(f).and_then(|m| m.modified()).ok()).and_then(stamp);
        let options = when.map_or(options, |w| options.last_modified_time(w));
        zip.start_file(&f[base..], options)
            .map_err(|e| format!("{f}: {e}"))?;
        zip.write_all(&bytes).map_err(|e| format!("{f}: {e}"))?;
        put.push((&f[base..], bytes));
    }
    let mut to = zip.finish().map_err(|e| e.to_string())?;
    to.flush().map_err(|e| e.to_string())?;
    let mut back = zip::ZipArchive::new(to).map_err(|e| e.to_string())?;
    if back.len() != put.len() {
        return Err("the backup doesn't have every file".into());
    }
    for (name, bytes) in put {
        let mut f = back.by_name(name).map_err(|e| format!("{name}: {e}"))?;
        let mut again = Vec::with_capacity(bytes.len());
        f.read_to_end(&mut again)
            .map_err(|e| format!("{name}: {e}"))?;
        if again != bytes {
            return Err(format!("{name} doesn't read back as it was"));
        }
    }
    Ok(())
}

/// The zip in memory.
pub fn bytes(c: &Contents) -> Result<Vec<u8>, String> {
    let mut out = Cursor::new(Vec::new());
    write(c, &mut out)?;
    Ok(out.into_inner())
}

/// A time as zip files have it: from 1980, to two seconds, here in UTC.
fn stamp(t: std::time::SystemTime) -> Option<zip::DateTime> {
    let s = t.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    let day = adzuki_core::Date::new(1970, 1, 1)?.add_days(i64::try_from(s / 86_400).ok()?)?;
    let (h, m, s) = (s / 3600 % 24, s / 60 % 60, s % 60);
    zip::DateTime::from_date_and_time(day.year, day.month, day.day, h as u8, m as u8, s as u8).ok()
}

/// Writes the backup to a new file `to`, readable by its owner only; nothing is left there if it fails.
pub fn create(c: &Contents, to: &std::path::Path) -> Result<(), String> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true).write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let file = options.open(to).map_err(|e| match e.kind() {
        std::io::ErrorKind::AlreadyExists => format!("{} exists already", to.display()),
        _ => format!("{}: {e}", to.display()),
    })?;
    write(c, file).inspect_err(|_| {
        let _ = std::fs::remove_file(to);
    })
}
