//! Ledgers from text, for the tests.

use adzuki_engine::{FileSource, Parsed, SourceError, Stage, WalkDir, load};

/// One file, whatever its name.
struct One(&'static str);

impl FileSource for One {
    fn read(&self, _: &str) -> Result<String, SourceError> {
        Ok(self.0.to_owned())
    }
    fn glob(&self, pattern: &str) -> Result<Vec<String>, SourceError> {
        Ok(vec![pattern.to_owned()])
    }
    fn exists(&self, _: &str) -> bool {
        false
    }
    fn walk(&self, _: &str) -> Result<Vec<WalkDir>, SourceError> {
        Ok(Vec::new())
    }
}

/// The ledger the text makes, fully loaded.
pub(crate) fn ledger(text: &'static str) -> Parsed {
    load("/l.bean", &One(text), Stage::Full)
}
