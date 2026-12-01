//! BQL, the query language of beanquery 0.2.0, read into a syntax tree. Every expression keeps its span in the query
//! text: a column's default name is the text it was written with.
//!
//! The language is taken from beanquery's documentation and behavior (`oracle/query_dump.py`), never its code.

mod ast;
mod lexer;
mod parser;

pub use ast::{
    BinaryOp, Expr, ExprKind, From, Literal, OrderBy, Select, Span, Statement, Target, Targets,
    UnaryOp,
};
pub use parser::parse;

/// A query that does not parse: where, in bytes of the query text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseError {
    pub at: usize,
    pub message: String,
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "syntax error at {}: {}", self.at, self.message)
    }
}

impl std::error::Error for ParseError {}

#[cfg(test)]
mod tests;
