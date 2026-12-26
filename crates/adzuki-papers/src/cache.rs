//! The texts read before, in the user's cache folder: never in the ledger's, and readable by the user only.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::UNIX_EPOCH;

use crate::read::{self, By, Failed, Text};

/// Changes when reading does: what an older version read is read again.
const VERSION: &str = "adzuki-text 1";

#[derive(Clone, Debug)]
pub struct Cache {
    dir: PathBuf,
}

/// A file as it is now: another size or time, and it is read again.
struct Key {
    /// `VERSION`, the path, the size and the time, a line.
    line: String,
    name: String,
}

fn key(path: &str) -> Option<Key> {
    let m = fs::metadata(path).ok().filter(fs::Metadata::is_file)?;
    let t = m.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    let quoted = path.replace('\\', "\\\\").replace('\n', "\\n");
    let line = format!("{VERSION}\t{}\t{}\t{quoted}", m.len(), t.as_nanos());
    // FNV-1a, of the path alone: a changed file's text takes the old one's place
    let mut h = 0xcbf2_9ce4_8422_2325_u64;
    for b in path.bytes() {
        h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    Some(Key {
        line,
        name: format!("{h:016x}.txt"),
    })
}

impl Cache {
    /// The user's: `$ADZUKI_CACHE`, or `adzuki` in the system's cache folder.
    pub fn user() -> Option<Self> {
        let var = |n: &str| {
            std::env::var_os(n)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let dir = var("ADZUKI_CACHE").or_else(|| {
            let home = var("HOME");
            let base = if cfg!(target_os = "macos") {
                home?.join("Library/Caches")
            } else {
                var("XDG_CACHE_HOME").or_else(|| Some(home?.join(".cache")))?
            };
            Some(base.join("adzuki"))
        })?;
        Some(Self::at(&dir))
    }

    pub fn at(dir: &Path) -> Self {
        Self {
            dir: dir.join("text"),
        }
    }

    /// What was read from the file as it is now, if it was.
    pub fn get(&self, path: &str) -> Option<Text> {
        let k = key(path)?;
        let all = fs::read_to_string(self.dir.join(&k.name)).ok()?;
        let rest = all.strip_prefix(&k.line)?.strip_prefix('\n')?;
        let (by, text) = rest.split_once('\n')?;
        let by = match by {
            "itself" => By::Itself,
            "seen" => By::Seen,
            _ => By::Nothing,
        };
        Some(Text {
            by,
            text: text.to_owned(),
        })
    }

    /// The file's text, read now if it wasn't before. That one can't be read is kept too; that a program is missing
    /// isn't, as it may be installed.
    pub fn read(&self, path: &str) -> Result<Text, Failed> {
        if let Some(t) = self.get(path) {
            return Ok(t);
        }
        let k = key(path).ok_or_else(|| Failed::File("it isn't there".into()))?;
        self.make().map_err(|e| Failed::File(e.to_string()))?;
        let t = match read::text(path, &self.dir) {
            Ok(t) => t,
            Err(Failed::File(text)) => Text {
                by: By::Nothing,
                text,
            },
            Err(e) => return Err(e),
        };
        let by = match t.by {
            By::Itself => "itself",
            By::Seen => "seen",
            By::Nothing => "nothing",
        };
        // a cache that can't be written costs time only
        let _ = self.put(&k.name, &format!("{}\n{by}\n{}", k.line, t.text));
        Ok(t)
    }

    fn make(&self) -> std::io::Result<()> {
        let mut b = fs::DirBuilder::new();
        b.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
        b.create(&self.dir)
    }

    fn put(&self, name: &str, text: &str) -> std::io::Result<()> {
        // whole or not at all, whoever else reads or writes it
        static NTH: AtomicUsize = AtomicUsize::new(0);
        let n = NTH.fetch_add(1, Ordering::Relaxed);
        let part = (self.dir).join(format!("{name}.{}-{n}.part", std::process::id()));
        let mut o = fs::OpenOptions::new();
        o.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
        let written = (o.open(&part)).and_then(|mut f| f.write_all(text.as_bytes()));
        let done = written.and_then(|()| fs::rename(&part, self.dir.join(name)));
        if done.is_err() {
            let _ = fs::remove_file(&part);
        }
        done
    }

    /// The texts of files no longer there, taken out. How many.
    pub fn prune(&self) -> usize {
        self.remove(|path| !Path::new(path).exists())
    }

    /// Every text, taken out. How many.
    pub fn clear(&self) -> usize {
        self.remove(|_| true)
    }

    /// Only files this wrote are touched.
    fn remove(&self, which: impl Fn(&str) -> bool) -> usize {
        let mut n = 0;
        for e in fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            let Ok(all) = fs::read_to_string(e.path()) else {
                continue;
            };
            let first = all.lines().next().unwrap_or("");
            let Some(path) = first
                .strip_prefix("adzuki-text ")
                .and_then(|r| r.splitn(4, '\t').nth(3))
            else {
                continue;
            };
            let path = path.replace("\\n", "\n").replace("\\\\", "\\");
            if which(&path) && fs::remove_file(e.path()).is_ok() {
                n += 1;
            }
        }
        n
    }
}
