//! Lossless lexing (and, from M1a, parsing) of Beancount source.
//!
//! Every byte of the input belongs to exactly one token, whitespace and
//! comments included, so concatenating the token texts gives the input back.
//! The formatter, the LSP and Ledger X's edit round-trip rely on that.

mod lexer;
pub mod options;
mod parser;

pub use lexer::{Token, TokenKind, is_flag, leading_date, lex, parse_date, python_value, unescape};
pub use parser::{Parsed, Prior, Splice, parse, reparse, shift, splice};
