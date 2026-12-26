//! How a ledger came to be, read from the git repository it is kept in, and its backup (docs/planning.md).
//!
//! The repository is read with the `git` command; only [`sync`] commits, fetches and pushes. This crate starts
//! processes, so the apps' core doesn't depend on it.

pub mod backup;
pub mod compare;
pub mod entry;
mod git;
mod source;
pub mod sync;

pub use compare::{Balance, Change, Compared, Entry, balances, changes, compare, lines};
pub use entry::{Blamed, Step, Texts, blame, history};
pub use git::{Commit, Repo};
pub use source::GitSource;

/// The ledger at `root` as `commit` ([`Repo::commit`]) has it.
pub fn load_at(repo: &Repo, root: &str, commit: &str) -> Result<adzuki_engine::Parsed, String> {
    let source = GitSource::new(repo, commit)?;
    if !adzuki_engine::FileSource::exists(&source, root) {
        return Err(format!(
            "{root} is not in commit {}",
            &commit[..commit.len().min(10)]
        ));
    }
    Ok(adzuki_engine::load(
        root,
        &source,
        adzuki_engine::Stage::Full,
    ))
}

pub(crate) fn zero() -> adzuki_core::Decimal {
    adzuki_core::Decimal::new(false, 0, 0)
}
