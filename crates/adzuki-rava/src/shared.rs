//! What the ledger's shared settings (`ledger-x.json`, docs/shared.md) mean for its entries.

use std::collections::HashMap;

use adzuki_core::data::{Directive, Kind};
use adzuki_core::{Date, path};
use adzuki_dues::claims as claim;
use adzuki_dues::people::Accounts;
use adzuki_engine::write::{self, Write};
use adzuki_settings::{FILE, Settings, layout, list, set, within};
use serde_json::{Map, Value, json};

use crate::book::Book;
use crate::edit::{Desk, Done, No, failed};
use crate::words::Words;
use crate::{icons, quick};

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
    // what a rule sends elsewhere says nothing of the others
    let own = own.filter(|(d, _)| match &d.kind {
        Kind::Transaction { postings, .. } => {
            let on: Vec<&str> = postings.iter().map(|p| p.account.as_str()).collect();
            shared.rule(&on).is_none()
        }
        _ => true,
    });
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

/// The colours a category or an account can have.
pub const COLORS: [&str; 12] = [
    "red", "orange", "yellow", "green", "mint", "teal", "cyan", "blue", "indigo", "purple", "pink",
    "brown",
];

/// What a usual entry is known by in `templates_pinned` and `templates_hidden`.
pub fn usual_id(payee: &str, narration: &str, category: &str, currency: &str) -> String {
    [payee, narration, category, currency].join("|")
}

fn field<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().map_or("", str::trim)
}

/// `key` in one part of the categories' style.
fn styled(all: &mut Map<String, Value>, part: &str, key: &str, value: Value) {
    within(all, "categories", |c| {
        within(c, part, |p| set(p, key, value))
    });
}

/// One change, as the pages ask for it; `None` when it isn't one.
fn apply(book: &Book, all: &mut Map<String, Value>, v: &Value) -> Option<()> {
    let [.., income, expenses] = book.ledger.options.root_names();
    let (group, value) = (field(v, "group"), field(v, "value"));
    let category = || {
        let name = [income, expenses]
            .iter()
            .find_map(|r| group.strip_prefix(*r)?.strip_prefix(':'));
        name.is_some_and(|n| !n.is_empty() && !n.contains(':')) && book.has(group)
    };
    let on = v["on"] == true;
    // one of these, or none to take it back
    let known = |fits: bool| (value.is_empty() || fits).then_some(());
    match field(v, "do") {
        "icon" if category() => {
            known(icons::of_symbol(value).is_some())?;
            styled(all, "icons", group, value.into());
        }
        "title" if category() => {
            known(value.chars().count() <= 40 && !value.contains(char::is_control))?;
            styled(all, "titles", group, value.into());
        }
        "color" if category() => {
            known(COLORS.contains(&value))?;
            styled(all, "colors", group, value.into());
        }
        "show" if category() => within(all, "categories", |c| {
            list(c, "hidden", |l| {
                l.retain(|g| g != group);
                if !on {
                    l.push(group.to_owned());
                }
            });
        }),
        "order" if [income, expenses].contains(&group) => {
            let given = v["order"].as_array().into_iter().flatten();
            let order: Vec<&str> = given.filter_map(Value::as_str).collect();
            let under = |g: &&str| g.strip_prefix(group).is_some_and(|r| r.starts_with(':'));
            order.iter().all(under).then_some(())?;
            styled(all, "order", &format!("{group}:"), order.into());
        }
        // the pictures and names of the categories; those of accounts stay
        "plain" => within(all, "categories", |c| {
            for part in ["icons", "titles"] {
                within(c, part, |p| {
                    p.retain(|k, _| {
                        let root = root(k);
                        root != income && root != expenses
                    });
                });
            }
        }),
        "pin" if !value.is_empty() => list(all, "templates_pinned", |l| {
            l.retain(|x| x != value);
            if on {
                l.push(value.to_owned());
            }
        }),
        "hide" if !value.is_empty() => {
            list(all, "templates_pinned", |l| l.retain(|x| x != value));
            list(all, "templates_hidden", |l| {
                l.push(value.to_owned());
                l.sort_unstable();
                l.dedup();
            });
        }
        "unhide" => list(all, "templates_hidden", Vec::clear),
        "funding" => {
            known(book.accounts.contains(value))?;
            set(all, "default_funding", value.into());
        }
        "currency" => {
            known(is_currency(value))?;
            set(all, "default_currency", value.into());
        }
        "file" if layout::KINDS.contains(&group) => {
            known(layout::fits(value) && !value.contains(char::is_control))?;
            within(all, "files", |f| set(f, group, value.into()));
        }
        "rule" if !group.is_empty() => {
            known(layout::fits(value) && !value.contains(char::is_control))?;
            let mut rules = all.get("rules").and_then(Value::as_array).cloned();
            let rules = rules.get_or_insert_with(Vec::new);
            let at = rules.iter().position(|r| field(r, "account") == group);
            match (at, value.is_empty()) {
                (Some(i), true) => drop(rules.remove(i)),
                (Some(i), false) => rules[i]["file"] = value.into(),
                (None, true) => {}
                (None, false) => rules.push(json!({"account": group, "file": value})),
            }
            set(all, "rules", std::mem::take(rules).into());
        }
        _ => return None,
    }
    Some(())
}

fn is_currency(c: &str) -> bool {
    c.len() <= 24
        && c.starts_with(|x: char| x.is_ascii_uppercase())
        && c.ends_with(|x: char| x.is_ascii_uppercase() || x.is_ascii_digit())
        && c.chars()
            .all(|x| x.is_ascii_uppercase() || x.is_ascii_digit() || "'._-".contains(x))
}

impl Desk<'_> {
    /// Changes to the shared settings, all of them or none, on the file as it is now.
    pub fn settings(&self, v: &Value) -> Done {
        let (book, w) = (self.book(), self.w());
        let now = book.shared();
        if let Some(why) = &now.broken {
            return Err(No::Wrong(format!("{} {why}", w.bad_settings)));
        }
        let changes = v["changes"].as_array().ok_or(No::NotThere)?;
        let mut fits = true;
        let text = now.changed(|all| {
            fits = changes.iter().all(|c| apply(&book, all, c).is_some());
        });
        if !fits {
            return Err(No::Wrong(w.not_a_setting.to_owned()));
        }
        if let Some(text) = text {
            let write = Write {
                path: now.path.clone(),
                was: now.text,
                now: text,
            };
            write::others(&[write]).map_err(|e| failed(&book, e))?;
        }
        Ok(json!({"file": FILE, "offers": quick::offers(&book, self.today, w)}))
    }
}

/// What the options page shows of the settings.
pub struct Shown {
    pub broken: Option<String>,
    /// The accounts to pay from, and the one set.
    pub accounts: Vec<(String, bool)>,
    pub currency: String,
    /// Each kind with its name, the file set for it, and the one its entries go to without.
    pub files: Vec<(&'static str, &'static str, String, String)>,
    pub rules: Vec<(String, String)>,
}

impl Shown {
    pub fn read(book: &Book, w: &Words, today: Date) -> Self {
        let s = book.shared();
        let [assets, liabilities, ..] = book.ledger.options.root_names();
        let set = s.text_of("default_funding").unwrap_or("");
        let own = |a: &&String| root(a) == assets || root(a) == liabilities;
        let own = book.accounts.iter().filter(own);
        let own = own.filter(|a| *a == set || !book.closed.contains_key(*a));
        let day = today.to_string();
        let files = layout::KINDS.iter().zip(w.kinds_of_files.split('|'));
        let files = files.map(|(k, name)| {
            let now = field(s.get("files"), k).to_owned();
            let usual = usual(book, &s, k, &day, &[]).filter(|_| s.there());
            let usual = usual.map_or(String::new(), |f| path::relative(&f, s.folder()));
            (*k, name, now, usual)
        });
        let rules = s.get("rules").as_array().into_iter().flatten();
        let rules = rules.map(|r| (field(r, "account").to_owned(), field(r, "file").to_owned()));
        Self {
            accounts: own.map(|a| (a.clone(), a == set)).collect(),
            currency: s.text_of("default_currency").unwrap_or("").to_owned(),
            files: files.collect(),
            rules: rules.collect(),
            broken: s.broken,
        }
    }
}
