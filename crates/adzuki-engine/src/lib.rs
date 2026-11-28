//! Loading a ledger: file discovery today; booking and validation from M1.
//!
//! The engine never touches the filesystem itself. Every read goes through a
//! [`FileSource`], so the same code runs on the command line, in Ledger X
//! (iOS/macOS, through the FFI) and in WASM.

mod discover;
#[cfg(feature = "fs")]
mod fs;
pub mod path;
mod source;

pub use discover::{Discovery, LoadError, SourceFile, discover};
#[cfg(feature = "fs")]
pub use fs::FsSource;
pub use source::{FileSource, SourceError};
