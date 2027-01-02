//! What a ledger says of itself that its pages need again and again: read from it once.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use adzuki_core::Date;
use adzuki_core::data::{Kind, MetaValue};
use adzuki_diag::Lang;
use adzuki_engine::Parsed;
use adzuki_report::options::FavaOptions;
use adzuki_report::stats::{Standing, account_states};
use adzuki_syntax::options::OptValue;

use crate::icons;
use crate::money::Precisions;

pub struct Facts {
    pub fava: FavaOptions,
    pub precisions: Precisions,
    /// Every account opened or closed.
    pub accounts: BTreeSet<String>,
    pub closed: HashMap<String, Date>,
    /// What the accounts opened with a `name:` are called.
    named: HashMap<String, String>,
    /// Those, the ones with postings, and every account above them: the ones with a page.
    pub known: HashSet<String>,
    pub operating_currencies: Vec<String>,
    /// The accounts one level under Expenses, those with the most postings first: a category keeps its place, and so
    /// its color, whatever a page's filters.
    pub categories: Vec<String>,
    /// The same under Income.
    pub sources: Vec<String>,
    /// How the accounts that ask for it stand (`fava-uptodate-indication`), and the day of each one's last entry.
    pub standing: HashMap<String, (Standing, Option<Date>)>,
}

impl Facts {
    pub fn new(ledger: &Parsed) -> Self {
        let mut accounts = BTreeSet::new();
        let mut closed = HashMap::new();
        let mut named = HashMap::new();
        for d in &ledger.directives {
            match &d.kind {
                Kind::Open { account, .. } => {
                    accounts.insert(account.clone());
                    if let Some(MetaValue::Str(s)) = d.meta.get("name")
                        && !s.trim().is_empty()
                    {
                        named.insert(account.clone(), s.trim().to_owned());
                    }
                }
                Kind::Close { account } => {
                    accounts.insert(account.clone());
                    closed.insert(account.clone(), d.date);
                }
                _ => {}
            }
        }
        let operating_currencies = match ledger.options.get("operating_currency") {
            Some(OptValue::List(v)) => v
                .iter()
                .filter_map(|c| match c {
                    OptValue::Str(s) => Some(s.clone()),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        };
        Self {
            fava: FavaOptions::new(ledger.directives.iter().map(|d| &**d)),
            precisions: Precisions::new(ledger),
            standing: account_states(ledger, Date::today_utc())
                .into_iter()
                .filter_map(|s| Some((s.account, (s.standing?, s.last))))
                .collect(),
            known: known(ledger, &accounts),
            accounts,
            closed,
            named,
            operating_currencies,
            categories: categories(ledger, 4),
            sources: categories(ledger, 3),
        }
    }

    /// What an account is called where its place is plain: its `name:`, or else its last part, in Chinese when that is
    /// a common word and the page is in Chinese.
    pub fn label<'a>(&'a self, account: &'a str, lang: Lang) -> &'a str {
        if let Some(name) = self.named.get(account) {
            return name;
        }
        let last = account.rsplit(':').next().unwrap_or(account);
        let chinese = icons::chinese(last).filter(|_| lang == Lang::Zh);
        chinese.unwrap_or(last)
    }
}

fn known(ledger: &Parsed, accounts: &BTreeSet<String>) -> HashSet<String> {
    let mut known = HashSet::new();
    let mut add = |a: &str| {
        if !known.contains(a) {
            known.extend(a.match_indices(':').map(|(i, _)| a[..i].to_owned()));
            known.insert(a.to_owned());
        }
    };
    accounts.iter().for_each(|a| add(a));
    for d in &ledger.directives {
        if let Kind::Transaction { postings, .. } = &d.kind {
            postings.iter().for_each(|p| add(&p.account));
        }
    }
    known
}

fn categories(ledger: &Parsed, root: usize) -> Vec<String> {
    let root = ledger.options.root_names()[root];
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    let mut level = 1;
    let mut used: Vec<&str> = Vec::new();
    for d in &ledger.directives {
        if let Kind::Transaction { postings, .. } = &d.kind {
            let accounts = postings.iter().map(|p| &*p.account);
            used.extend(accounts.filter(|a| a.split(':').next() == Some(root)));
        }
    }
    // a level that only holds everything else (`Expenses:US`) isn't a category
    let at = |a: &str, level: usize| a.match_indices(':').nth(level).map_or(a.len(), |(i, _)| i);
    let first = used.first().map(|a| &a[..at(a, 1)]);
    if first.is_some_and(|f| {
        used.iter()
            .all(|a| &a[..at(a, 1)] == f && a.len() > f.len())
    }) {
        level = 2;
    }
    for a in used {
        if a.contains(':') {
            *counts.entry(&a[..at(a, level)]).or_default() += 1;
        }
    }
    let mut all: Vec<(&str, usize)> = counts.into_iter().collect();
    all.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    all.into_iter().map(|(a, _)| a.to_owned()).collect()
}
