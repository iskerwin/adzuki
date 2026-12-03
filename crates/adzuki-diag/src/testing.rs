//! Ledgers from text, for the tests.

use adzuki_engine::{FileSource, Overlay, Parsed, SourceError, Stage, WalkDir, load};

/// No files: everything the tests load is in the overlay.
struct Nothing;

impl FileSource for Nothing {
    fn read(&self, _: &str) -> Result<String, SourceError> {
        Err(SourceError::NotFound)
    }
    fn glob(&self, _: &str) -> Result<Vec<String>, SourceError> {
        Ok(Vec::new())
    }
    fn exists(&self, _: &str) -> bool {
        false
    }
    fn walk(&self, _: &str) -> Result<Vec<WalkDir>, SourceError> {
        Ok(Vec::new())
    }
}

/// The text as `/l/main.bean`, loaded fully.
pub(crate) fn ledger(text: &str) -> Parsed {
    let mut o = Overlay::new(Nothing);
    o.set("/l/main.bean", text);
    load("/l/main.bean", &o, Stage::Full)
}
