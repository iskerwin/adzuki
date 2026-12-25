//! A file source with some files replaced or added in memory: how a change is checked before it is written, and
//! what an editor's unsaved buffers read as.

use std::collections::BTreeMap;

use crate::{FileSource, SourceError, WalkDir};

pub struct Overlay<B> {
    base: B,
    files: BTreeMap<String, String>,
}

impl<B: FileSource> Overlay<B> {
    pub fn new(base: B) -> Self {
        Self {
            base,
            files: BTreeMap::new(),
        }
    }

    /// `path` (absolute, normalized) reads as `text`.
    pub fn set(&mut self, path: impl Into<String>, text: impl Into<String>) {
        self.files.insert(path.into(), text.into());
    }

    /// Whether `path` reads from memory rather than from the base.
    pub(crate) fn holds(&self, path: &str) -> bool {
        self.files.contains_key(path)
    }

    /// `path` reads from the base again.
    pub fn unset(&mut self, path: &str) {
        self.files.remove(path);
    }
}

impl<B: FileSource> FileSource for Overlay<B> {
    fn read(&self, path: &str) -> Result<String, SourceError> {
        self.files
            .get(path)
            .map_or_else(|| self.base.read(path), |t| Ok(t.clone()))
    }

    fn read_bytes(&self, path: &str) -> Result<Vec<u8>, SourceError> {
        self.base.read_bytes(path)
    }

    fn glob(&self, pattern: &str) -> Result<Vec<String>, SourceError> {
        let mut out = self.base.glob(pattern)?;
        // as Python's glob: wildcards stay within a path component and skip names starting with a dot
        let opts = glob::MatchOptions {
            require_literal_leading_dot: true,
            require_literal_separator: true,
            ..glob::MatchOptions::new()
        };
        let p = glob::Pattern::new(pattern).map_err(|e| SourceError::Other(e.to_string()))?;
        out.extend(
            self.files
                .keys()
                .filter(|f| p.matches_with(f, opts))
                .cloned(),
        );
        out.sort();
        out.dedup();
        Ok(out)
    }

    fn exists(&self, path: &str) -> bool {
        self.files.contains_key(path) || self.base.exists(path)
    }

    fn walk(&self, top: &str) -> Result<Vec<WalkDir>, SourceError> {
        self.base.walk(top)
    }
}
