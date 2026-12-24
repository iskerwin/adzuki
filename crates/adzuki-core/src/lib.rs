//! Core types shared by every adzuki crate. No IO, no global state.

pub mod data;
pub mod decimal;
pub mod display;
pub mod inventory;
pub mod path;
pub mod pystr;
mod pystr_tables;
pub mod pytime;
mod span;

pub use data::Date;
pub use decimal::Decimal;
pub use span::{FileId, LineIndex, Span};
