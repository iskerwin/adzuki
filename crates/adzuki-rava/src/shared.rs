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
    pub fn has(&self, account: &str) -> bool {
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

    /// Where a difference goes, and the `open` it needs: with shared settings Ledger X's account is meant even before
    /// the first one.
    pub fn difference_from(&self, date: Date) -> (Option<String>, Vec<(String, String)>) {
        if let Some(a) = self.difference() {
            return (Some(a), Vec::new());
        }
        let usual = self.ledger.options.root_names()[3] == "Income" && self.shared().there();
        let open = usual.then(|| (DIFFERENCE.to_owned(), format!("{date} open {DIFFERENCE}\n")));
        (
            usual.then(|| DIFFERENCE.to_owned()),
            open.into_iter().collect(),
        )
    }

    pub fn owing(&self) -> Accounts {
        let mut a = Accounts::read(&self.ledger.directives);
        a.receivable = a.receivable.or_else(|| self.usual_name(PEOPLE));
        a.loans = a.loans.or_else(|| self.usual_name(LOANS));
        a.employer = a.employer.or_else(|| self.usual_name(EMPLOYER));
        a
    }
}

/// What a directive is, by the word [`layout::word`] has for one that is written.
fn word_of(d: &Directive) -> &str {
    match &d.kind {
        Kind::Transaction { .. } => "transaction",
        // both say what there is of an account
        Kind::Open { .. } | Kind::Close { .. } => "open",
        Kind::Balance { .. } => "balance",
        Kind::Pad { .. } => "pad",
        Kind::Price { .. } => "price",
        Kind::Commodity { .. } => "commodity",
        Kind::Document { .. } => "document",
        Kind::Note { .. } => "note",
        Kind::Event { .. } => "event",
        Kind::Query { .. } => "query",
        Kind::Custom { kind, .. } => kind,
    }
}

fn root(account: &str) -> &str {
    account.split(':').next().unwrap_or("")
}

/// The file with most of the entries that fit; of those with as many the first by name.
fn most(book: &Book, fits: impl Fn(&Directive) -> bool) -> Option<&str> {
    let mut count: HashMap<&str, usize> = HashMap::new();
    for (d, id) in book.ledger.directives.iter().zip(&book.ids) {
        if id.is_some() && fits(d) {
            *count.entry(&d.meta.file).or_default() += 1;
        }
    }
    let most = count
        .into_iter()
        .max_by_key(|(f, n)| (*n, std::cmp::Reverse(*f)));
    most.map(|(f, _)| f)
}

/// Where an entry goes when nothing is set for it, as Ledger X chooses: with the others of its kind, else where
/// transactions go. Those go to the file with most of the latest year's; when that year is in its name, each year has
/// its own. `None` when the file is there but isn't the ledger's.
pub fn usual(
    book: &Book,
    shared: &Settings,
    word: &str,
    day: &str,
    accounts: &[String],
) -> Option<String> {
    let is = |w: &'static str| move |d: &Directive| word_of(d) == w;
    let here = |f: String| {
        let there = book.ledger.files.iter().any(|x| x.path == f);
        (there || std::fs::symlink_metadata(&f).is_err()).then_some(f)
    };
    let with = match word {
        "open" | "close" => {
            let of = accounts.first().map(|a| root(a));
            let same = |d: &Directive| match &d.kind {
                Kind::Open { account, .. } | Kind::Close { account, .. } => {
                    Some(root(account)) == of
                }
                _ => false,
            };
            most(book, same).or_else(|| most(book, |d| matches!(d.kind, Kind::Open { .. })))
        }
        "balance" => most(book, is("balance")),
        "price" => most(book, is("price")),
        "commodity" => most(book, is("commodity")),
        "document" => most(book, is("document")),
        "note" => most(book, is("note")).or_else(|| most(book, is("balance"))),
        "event" => most(book, is("event")).or_else(|| most(book, is("note"))),
        // the bank's figures, beside the balances it gives
        adzuki_dues::accounts::BILL => {
            let bill = most(book, is(adzuki_dues::accounts::BILL));
            bill.or_else(|| most(book, is("balance")))
        }
        "budget" => {
            most(book, is("budget")).or_else(|| Some(book.ledger.files.first()?.path.as_str()))
        }
        "subscription" => {
            return here(shared.placed("subscriptions.bean", day, accounts).ok()?);
        }
        _ => None,
    };
    if let Some(f) = with {
        return here(f.to_owned());
    }
    if word != "transaction" && layout::has(shared, "transactions") {
        return here(shared.file_for("transactions", day, &[])?.ok()?);
    }
    let written = book.ledger.directives.iter().zip(&book.ids);
    let written = written.filter(|(d, id)| id.is_some() && word_of(d) == "transaction");
    let year = written.map(|(d, _)| d.date.year).max()?;
    let most = most(book, |d| word_of(d) == "transaction" && d.date.year == year)?;
    let (name, year) = (path::relative(most, shared.folder()), year.to_string());
    if !name.contains(&year) {
        return here(most.to_owned());
    }
    here(
        shared
            .placed(&name.replace(&year, "{year}"), day, accounts)
            .ok()?,
    )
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
    // a group of accounts, as `Assets:Bank`
    let held = || {
        let roots = book.ledger.options.root_names();
        let name = (roots[..2].iter()).find_map(|r| group.strip_prefix(*r)?.strip_prefix(':'));
        name.is_some_and(|n| !n.is_empty() && !n.contains(':')) && book.known.contains(group)
    };
    let on = v["on"] == true;
    // one of these, or none to take it back
    let known = |fits: bool| (value.is_empty() || fits).then_some(());
    match field(v, "do") {
        "icon" if category() || held() => {
            known(icons::of_symbol(value).is_some())?;
            styled(all, "icons", group, value.into());
        }
        "title" if category() => {
            known(value.chars().count() <= 40 && !value.contains(char::is_control))?;
            styled(all, "titles", group, value.into());
        }
        "color" if category() || held() => {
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
        // a payee's transactions that aren't a subscription
        "not-a-subscription" if !value.is_empty() => list(all, "subs_ignored", |l| {
            l.retain(|x| x != value);
            if on {
                l.push(value.to_owned());
            }
        }),
        // a search kept by name: changed where it is, or put after the others
        "search" => {
            let (name, query) = (group.trim(), value.trim());
            let fits = |s: &str| (1..=200).contains(&s.chars().count());
            let plain = !(name.to_owned() + query).contains(char::is_control);
            (fits(name) && fits(query) && plain).then_some(())?;
            let mut kept = searches(all);
            let same = |s: &Value| field(s, "name") == name && field(s, "query") == query;
            let was = kept.iter().position(|s| is_search(s, &v["was"]));
            if let Some(i) = was {
                if same(&kept[i]) {
                    return Some(());
                }
                kept[i]["name"] = name.into();
                kept[i]["query"] = query.into();
                let mut n = 0..;
                kept.retain(|s| n.next() == Some(i) || !same(s));
            } else if !kept.iter().any(same) {
                kept.push(json!({"name": name, "query": query}));
            }
            set(all, "searches", kept.into());
        }
        "search-remove" => {
            let mut kept = searches(all);
            kept.retain(|s| !is_search(s, &v["was"]));
            set(all, "searches", kept.into());
        }
        "search-up" => {
            let mut kept = searches(all);
            let at = kept.iter().position(|s| is_search(s, &v["was"]));
            if let Some(i) = at.filter(|i| *i > 0) {
                kept.swap(i, i - 1);
                set(all, "searches", kept.into());
            }
        }
        "payslip" | "payslip-remove" => return crate::pay::set(book, all, v),
        // something worth a look that was looked at, by the name Ledger X has for it
        "fine" if !value.is_empty() => list(all, "alerts_confirmed", |l| {
            l.retain(|x| x != value);
            if on {
                l.push(value.to_owned());
                l.sort_unstable();
            }
        }),
        "any-subscription" => list(all, "subs_ignored", Vec::clear),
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
            // another account for a rule leaves it in its place: the first that fits counts
            let was = Some(field(v, "was")).filter(|w| !w.is_empty());
            let mut rules = all.get("rules").and_then(Value::as_array).cloned();
            let rules = rules.get_or_insert_with(Vec::new);
            let at = rules
                .iter()
                .position(|r| field(r, "account") == was.unwrap_or(group));
            match (at, value.is_empty()) {
                (Some(i), true) => drop(rules.remove(i)),
                (Some(i), false) => {
                    rules[i]["file"] = value.into();
                    rules[i]["account"] = group.into();
                }
                (None, true) => {}
                (None, false) => rules.push(json!({"account": group, "file": value})),
            }
            set(all, "rules", std::mem::take(rules).into());
        }
        _ => return None,
    }
    Some(())
}

fn searches(all: &Map<String, Value>) -> Vec<Value> {
    let kept = all.get("searches").and_then(Value::as_array);
    kept.cloned().unwrap_or_default()
}

/// Whether a kept search is the one named: by what it is, as another device may have moved it.
fn is_search(s: &Value, named: &Value) -> bool {
    ["name", "query"]
        .iter()
        .all(|k| field(s, k) == field(named, k))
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
            let word = match *k {
                "accounts" => "open",
                k => k.strip_suffix('s').unwrap_or(k),
            };
            let usual = usual(book, &s, word, &day, &[]).filter(|_| s.there());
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
