//! What a page says, without how it looks: numbers with their currencies, accounts with what they are called, and what
//! each thing is. Rava's pages and native apps both draw from it, so they say the same. It has no words of a page's
//! own, no addresses and no styles, and it never reads a file: a loaded ledger goes in.

pub mod account;
pub mod accounts;
pub mod facts;
pub mod figures;
pub mod holdings;
pub mod icons;
pub mod journal;
pub mod lists;
pub mod money;
pub mod overview;
pub mod owed;
pub mod pay;
pub mod payees;
pub mod period;
pub mod plan;
pub mod statement;
pub mod whole;

pub use facts::Facts;
pub use figures::{Amount, Figures};
pub use statement::{Problem, Query, Report, Statement, statement};
pub use whole::Whole;
