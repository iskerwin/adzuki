//! Changes to a ledger, always as text edits: formatting now, edit intents next (docs/foundation.md).

pub mod format;
pub mod intent;
pub mod print;
pub mod text;

pub use format::{Style, format, format_edits};
pub use text::{TextEdit, apply, shift};
