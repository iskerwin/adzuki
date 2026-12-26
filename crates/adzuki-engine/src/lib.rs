//! Loading a ledger as `beancount.loader.load_file` does: parse every
//! included file, book, run the plugins, validate.
//!
//! The engine never touches the filesystem itself. Every read goes through a
//! [`FileSource`], so the same code runs on the command line, in Ledger X
//! (iOS/macOS, through the FFI) and in WASM.

pub mod booking;
#[cfg(feature = "fs")]
mod db;
#[cfg(feature = "fs")]
mod fs;
mod held;
mod loader;
pub mod ops;
#[cfg(feature = "fs")]
mod overlay;
pub use adzuki_core::path;
mod source;
#[cfg(feature = "fs")]
pub mod write;

#[cfg(feature = "fs")]
pub use db::{Db, EntryId, Loaded};
#[cfg(feature = "fs")]
pub use fs::FsSource;
pub use loader::{Parsed, SourceFile, Stage, load, load_parsed};
#[cfg(feature = "fs")]
pub use overlay::Overlay;
pub use source::{FileSource, SourceError, WalkDir};
