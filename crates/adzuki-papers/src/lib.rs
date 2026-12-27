//! What a ledger's documents say (docs/planning.md): their text, read on this machine by poppler and tesseract and kept
//! in the user's cache folder only; searched; and used to find the entry a document belongs to.
//!
//! This crate starts processes, so the apps' core doesn't depend on it.

mod cache;
mod facts;
mod matched;
mod read;

pub use cache::Cache;
pub use facts::{Facts, plain, snippet};
pub use matched::{Entries, Found, linked, named};
pub use read::{By, Failed, Text, page, pages, readable};
