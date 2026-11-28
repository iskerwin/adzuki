//! Core types shared by every adzuki crate. No IO, no global state.

mod span;

pub use span::{FileId, LineIndex, Span};
