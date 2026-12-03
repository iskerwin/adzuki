//! Files `--output` writes: never over an existing one.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// Writes `bytes` to `path`, which must not exist: first to a new temporary file beside it, then linked to `path`
/// in one step that fails if anything is there, so an existing file is never touched and `path` never holds part
/// of the output. The temporary file is removed either way.
pub fn publish(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if fs::symlink_metadata(path).is_ok() {
        return Err(exists(path));
    }
    let temp = temporary(path)?;
    let written = (|| {
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        fs::hard_link(&temp, path).map_err(|e| {
            if e.kind() == io::ErrorKind::AlreadyExists {
                exists(path)
            } else {
                e
            }
        })
    })();
    let _ = fs::remove_file(&temp);
    written
}

fn exists(path: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::AlreadyExists,
        format!(
            "{} already exists; adzuki doesn't replace files, so name a new one",
            path.display()
        ),
    )
}

/// A name for the temporary file, in the same directory as `path` so linking it there doesn't cross file systems.
fn temporary(path: &Path) -> io::Result<PathBuf> {
    let name = path.file_name().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} names no file", path.display()),
        )
    })?;
    let mut temp = name.to_os_string();
    temp.push(format!(".{}.adzuki-tmp", std::process::id()));
    Ok(path.with_file_name(format!(".{}", temp.to_string_lossy())))
}
