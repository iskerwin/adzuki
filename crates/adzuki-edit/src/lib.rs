//! Changes to a ledger, always as text edits: formatting now, edit intents next (docs/foundation.md).

pub mod format;
pub mod intent;
pub mod lines;
pub mod marks;
pub mod print;
pub mod text;

pub use format::{Style, format, format_edits};
pub use lines::{LineEdit, edit_lines};
pub use text::{TextEdit, apply, shift};
