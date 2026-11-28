//! Loading a ledger: parsing every included file today; booking and
//! validation later in M1.
//!
//! The engine never touches the filesystem itself. Every read goes through a
//! [`FileSource`], so the same code runs on the command line, in Ledger X
//! (iOS/macOS, through the FFI) and in WASM.

pub mod booking;
#[cfg(feature = "fs")]
mod fs;
mod loader;
pub use adzuki_core::path;
mod source;

#[cfg(feature = "fs")]
pub use fs::FsSource;
pub use loader::{Parsed, SourceFile, load_parsed};
pub use source::{FileSource, SourceError};
