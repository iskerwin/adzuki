//! The typed query layer: what BQL (M4), the reports, Rava and the apps all run on.
//!
//! A query is BQL text: [`compile::compile`] reads it into a typed [`compile::Plan`] — every name resolved against
//! the [`catalog`] (beanquery 0.2.0's tables, functions and operators), every column's type known before anything
//! runs — and [`exec::run`] runs a plan over a loaded ledger to a [`exec::Table`]. Nothing else evaluates queries.
//!
//! Semantics follow beanquery 0.2.0 (checked by `oracle/query_catalog.py` and `oracle/query_diff.py`).

pub mod bql;
pub mod catalog;
pub mod compile;
pub mod exec;
pub mod prices;
mod printable;
mod pysort;
pub mod render;
pub mod summarize;
mod value;

pub use value::{Interval, Type, Value};

#[cfg(test)]
mod compile_tests;
#[cfg(test)]
mod tests;
