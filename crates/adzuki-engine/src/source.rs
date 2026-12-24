use std::fmt;

/// Where ledger text comes from. Paths are absolute, `/`-separated and
/// already normalized (see [`crate::path`]); what they map to is up to the
/// implementation: the local disk, an app sandbox, a Git tree in memory.
pub trait FileSource: Send + Sync {
    fn read(&self, path: &str) -> Result<String, SourceError>;

    /// A file that isn't text: a plugin. A source that has none need not say how.
    fn read_bytes(&self, _path: &str) -> Result<Vec<u8>, SourceError> {
        Err(SourceError::Other("plugins can't be read here".into()))
    }

    /// Paths matching a glob pattern, as Python's `glob.glob(pattern,
    /// recursive=True)` returns them:
    /// - `*`, `?` and `[...]` match within one path component, `**` across any number;
    /// - wildcards never match a name starting with `.` (so `._x.bean` and
    ///   `.git/` are skipped), and `**` does not enter hidden directories;
    /// - a pattern without wildcards matches itself if the file exists;
    /// - the result is sorted.
    ///
    /// Every include is resolved through this, literal paths included.
    fn glob(&self, pattern: &str) -> Result<Vec<String>, SourceError>;

    /// `os.path.exists`: a file or directory is there (document files need
    /// not be text).
    fn exists(&self, path: &str) -> bool;

    /// `os.walk(top, followlinks=True)` as `beancount.core.account.walk`
    /// runs it: top-down, each directory's subdirectories and files sorted,
    /// and subdirectories visited in that order. Hidden names are included.
    /// Empty when `top` is not a directory.
    fn walk(&self, top: &str) -> Result<Vec<WalkDir>, SourceError>;
}

/// One directory of a [`FileSource::walk`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WalkDir {
    /// `top` itself, then `root + "/" + dir` below it.
    pub root: String,
    pub dirs: Vec<String>,
    pub files: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourceError {
    NotFound,
    Other(String),
}

impl fmt::Display for SourceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => f.write_str("not found"),
            Self::Other(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for SourceError {}

impl<T: FileSource + ?Sized> FileSource for &T {
    fn read(&self, path: &str) -> Result<String, SourceError> {
        (**self).read(path)
    }
    fn read_bytes(&self, path: &str) -> Result<Vec<u8>, SourceError> {
        (**self).read_bytes(path)
    }
    fn glob(&self, pattern: &str) -> Result<Vec<String>, SourceError> {
        (**self).glob(pattern)
    }
    fn exists(&self, path: &str) -> bool {
        (**self).exists(path)
    }
    fn walk(&self, top: &str) -> Result<Vec<WalkDir>, SourceError> {
        (**self).walk(top)
    }
}
