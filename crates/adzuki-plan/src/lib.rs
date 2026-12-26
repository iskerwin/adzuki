//! What is still to come (docs/planning.md): the ledger's `custom "recurring"`, `custom "goal"` and `custom
//! "subscription"` directives, the
//! occurrences they mean, the ones the ledger has already, and where the balances are heading.
//!
//! Nothing here changes what the ledger loads as; `today` is always given.

pub mod forecast;
pub mod occur;
pub mod rules;
pub mod subs;
pub mod suggest;

use adzuki_core::Decimal;

pub use forecast::{Forecast, GoalState, Point, forecast, goals};
pub use occur::{Occurrence, State, new_txn, occurrences, skip};
pub use rules::{Every, Goal, Leg, Plans, Problem, Rule, Step};
pub use suggest::{Suggestion, suggest};

pub(crate) fn zero() -> Decimal {
    Decimal::new(false, 0, 0)
}

/// Adds `n` to `key`'s number, or puts it at the end.
pub(crate) fn add<K: PartialEq + Clone>(sums: &mut Vec<(K, Decimal)>, key: &K, n: Decimal) {
    match sums.iter_mut().find(|(k, _)| k == key) {
        Some((_, x)) => *x = *x + n,
        None => sums.push((key.clone(), n)),
    }
}
