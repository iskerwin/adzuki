//! What the ledger's shared settings (`ledger-x.json`, docs/shared.md) mean for its entries.

use std::collections::HashMap;

use adzuki_core::data::{Directive, Kind};
use adzuki_core::path;
use adzuki_dues::claims as claim;
use adzuki_dues::people::Accounts;
use adzuki_settings::Settings;

use crate::book::Book;

/// The accounts Ledger X uses when the ledger names none; each counts only if the ledger has it.
const CLAIMS: &str = "Assets:Receivable:Reimbursement";
const DIFFERENCE: &str = "Income:ReimbExcess";
const PEOPLE: &str = "Assets:Receivable:Personal";
const LOANS: &str = "Liabilities:Loan";
const EMPLOYER: &str = "Assets:Receivable:Employer";

impl Book {
    /// The shared settings, as the file is now.
    pub fn shared(&self) -> Settings {
        let main = self.ledger.files.first();
        main.map_or_else(Settings::default, |f| Settings::of(&f.path))
    }

    /// `account` or one under it is in the ledger.
    fn has(&self, account: &str) -> bool {
        let under = |a: &String| {
            a.strip_prefix(account)
                .is_some_and(|r| r.is_empty() || r.starts_with(':'))
        };
        self.accounts.iter().any(under)
    }

    fn usual_name(&self, account: &str) -> Option<String> {
        (self.has(account) && self.shared().there()).then(|| account.to_owned())
    }

    /// The claims accounts: those the ledger names, else the one of the shared settings.
    pub fn claims(&self) -> Vec<String> {
        let named = claim::accounts(&self.ledger.directives);
        if !named.is_empty() {
            return named;
        }
        let set = self.shared();
        let set = set.text_of("receivable").filter(|a| self.has(a));
        let one = set.map(str::to_owned).or_else(|| self.usual_name(CLAIMS));
        one.into_iter().collect()
    }

    pub fn difference(&self) -> Option<String> {
        claim::difference(&self.ledger.directives).or_else(|| self.usual_name(DIFFERENCE))
    }

    pub fn owing(&self) -> Accounts {
        let mut a = Accounts::read(&self.ledger.directives);
        a.receivable = a.receivable.or_else(|| self.usual_name(PEOPLE));
        a.loans = a.loans.or_else(|| self.usual_name(LOANS));
        a.employer = a.employer.or_else(|| self.usual_name(EMPLOYER));
        a
    }
}

/// The kind of a directive, as the settings' `files` name it.
fn kind_of(d: &Directive) -> Option<&'static str> {
    Some(match &d.kind {
        Kind::Transaction { .. } => "transactions",
        Kind::Open { .. } | Kind::Close { .. } => "accounts",
        Kind::Balance { .. } | Kind::Pad { .. } => "balance",
        Kind::Price { .. } => "price",
        Kind::Commodity { .. } => "commodity",
        Kind::Document { .. } => "document",
        Kind::Note { .. } | Kind::Event { .. } => "note",
        Kind::Query { .. } => "query",
        Kind::Custom { kind, .. } if kind == "budget" => "budget",
        Kind::Custom { kind, .. } if kind == "subscription" => "subscriptions",
        Kind::Custom { .. } => return None,
    })
}

fn root(account: &str) -> &str {
    account.split(':').next().unwrap_or("")
}

/// Where entries of a kind are kept already: the file with most of them. Transactions count in their latest year only,
/// and a file named after that year stands for one a year: `None` when the one meant is there but isn't the ledger's.
pub fn usual(
    book: &Book,
    shared: &Settings,
    kind: &str,
    day: &str,
    accounts: &[String],
) -> Option<String> {
    let own = book.ledger.directives.iter().zip(&book.ids);
    let own = own.filter(|(d, id)| id.is_some() && kind_of(d) == Some(kind));
    let all: Vec<&Directive> = own.map(|(d, _)| &**d).collect();
    let year = all.iter().map(|d| d.date.year).max()?;
    let wanted = accounts.first().map(|a| root(a));
    let mut count: HashMap<&str, usize> = HashMap::new();
    for d in &all {
        let fits = match &d.kind {
            Kind::Transaction { .. } => d.date.year == year,
            Kind::Open { account, .. } | Kind::Close { account, .. } => {
                Some(root(account)) == wanted
            }
            _ => true,
        };
        if fits {
            *count.entry(&d.meta.file).or_default() += 1;
        }
    }
    // the first by name of those with as many
    let most = count
        .into_iter()
        .max_by_key(|(f, n)| (*n, std::cmp::Reverse(*f)))?
        .0;
    let there = |f: &str| book.ledger.files.iter().any(|x| x.path == f);
    let name = path::relative(most, shared.folder());
    let named = year.to_string();
    if kind == "transactions" && name.contains(&named) {
        let file = shared.placed(&name.replace(&named, "{year}"), day, accounts);
        let file = file.ok()?;
        let free = there(&file) || std::fs::symlink_metadata(&file).is_err();
        return free.then_some(file);
    }
    there(most).then(|| most.to_owned())
}
