//! A file source with some files replaced or added in memory: how a change is checked before it is written.

use std::collections::BTreeMap;

use crate::{FileSource, SourceError, WalkDir};

pub struct Overlay<'a> {
    base: &'a dyn FileSource,
    files: BTreeMap<String, String>,
}

impl<'a> Overlay<'a> {
    pub fn new(base: &'a dyn FileSource) -> Self {
        Self {
            base,
            files: BTreeMap::new(),
        }
    }

    /// `path` (absolute, normalized) reads as `text`.
    pub fn set(&mut self, path: impl Into<String>, text: impl Into<String>) {
        self.files.insert(path.into(), text.into());
    }
}

impl FileSource for Overlay<'_> {
    fn read(&self, path: &str) -> Result<String, SourceError> {
        self.files
            .get(path)
            .map_or_else(|| self.base.read(path), |t| Ok(t.clone()))
    }

    fn glob(&self, pattern: &str) -> Result<Vec<String>, SourceError> {
        let mut out = self.base.glob(pattern)?;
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
