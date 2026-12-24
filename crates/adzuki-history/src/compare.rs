//! What differs between two versions of a ledger: its entries, and the balances they make.

use std::collections::{BTreeMap, HashMap};

use adzuki_core::data::Kind;
use adzuki_core::{Date, Decimal, FileId};
use adzuki_edit::intent::entry_text;
use adzuki_edit::{Style, format};
use adzuki_engine::Parsed;
use adzuki_syntax::parse;

/// An entry as one version has it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub file: String,
    pub line: u32,
    pub date: Date,
    /// `Transaction`, `Open` and so on.
    pub kind: &'static str,
    /// Its lines, as written.
    pub text: String,
}

impl Entry {
    /// Its first line.
    pub fn head(&self) -> &str {
        self.text.lines().next().unwrap_or("").trim_end()
    }
}

/// An entry added (nothing before), deleted (nothing after) or changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub before: Option<Entry>,
    pub after: Option<Entry>,
}

impl Change {
    fn place(&self) -> (Date, &str, u32) {
        let e = self.after.as_ref().or(self.before.as_ref());
        e.map_or(
            (
                Date {
                    year: 1,
                    month: 1,
                    day: 1,
                },
                "",
                0,
            ),
            |e| (e.date, &e.file, e.line),
        )
    }
}

/// The entries of one file, as they stand in it.
pub(crate) fn entries(file: &str, text: &str) -> Vec<Entry> {
    let mut all: Vec<Entry> = parse(FileId(0), file, text)
        .directives
        .iter()
        .map(|d| Entry {
            file: file.to_owned(),
            line: d.meta.line,
            date: d.date,
            kind: d.type_name(),
            text: entry_text(text, d.span.start as usize..d.span.end as usize),
        })
        .collect();
    all.sort_by_key(|e| e.line);
    all
}

/// An entry's text without what formatting would change.
pub(crate) fn plain(text: &str) -> String {
    let mut all = String::new();
    for l in format(text, Style::default()).lines() {
        let l = l.trim_end();
        if !l.is_empty() {
            all.push_str(l);
            all.push('\n');
        }
    }
    all
}

/// Takes from both what `key` finds in both, each as often as it is there.
fn cancel(a: &mut Vec<Entry>, b: &mut Vec<Entry>, key: impl Fn(&Entry) -> String) {
    let mut there: HashMap<String, usize> = HashMap::new();
    for e in a.iter() {
        *there.entry(key(e)).or_default() += 1;
    }
    let mut both: HashMap<String, usize> = HashMap::new();
    b.retain(|e| {
        let k = key(e);
        match there.get_mut(&k) {
            Some(n) if *n > 0 => {
                *n -= 1;
                *both.entry(k).or_default() += 1;
                false
            }
            _ => true,
        }
    });
    a.retain(|e| match both.get_mut(&key(e)) {
        Some(n) if *n > 0 => {
            *n -= 1;
            false
        }
        _ => true,
    });
}

type Tally<'a> = HashMap<&'a str, usize>;

/// What an entry is told apart by.
struct Look<'a> {
    kind: &'static str,
    date: Date,
    /// What it is about: a transaction's payee, narration, tags and links; another's account, currency or name.
    title: Tally<'a>,
    /// The rest.
    body: Tally<'a>,
}

impl<'a> Look<'a> {
    fn new(e: &'a Entry) -> Self {
        let mut head = values(e.head()).into_iter().skip(2);
        let words = match e.kind {
            "Transaction" => usize::MAX,
            // `custom "budget" Expenses:Food`: its type says too little
            "Custom" => 2,
            _ => 1,
        };
        let title: Vec<&str> = head.by_ref().take(words).collect();
        let title: Vec<&str> = if e.kind == "Transaction" {
            // its strings are compared word by word
            title.into_iter().flat_map(str::split_whitespace).collect()
        } else {
            title
        };
        let below = e.text.lines().skip(1).flat_map(str::split_whitespace);
        Self {
            kind: e.kind,
            date: e.date,
            title: tally(title.into_iter()),
            body: tally(head.chain(below)),
        }
    }

    /// How sure it is that one became the other: two of the day, the title and the rest are the same, or nearly.
    /// Entries of one shop or one account are alike in much else.
    fn became(&self, other: &Self) -> Option<usize> {
        if self.kind != other.kind {
            return None;
        }
        let day = usize::from(self.date == other.date) * 100;
        let (title, body) = (
            alike(&self.title, &other.title),
            alike(&self.body, &other.body),
        );
        let (title_same, body_same) = if self.kind == "Transaction" {
            (title >= 50, body > 80)
        } else {
            // another account's isn't this one's
            (title == 100, title == 100 && body > 80)
        };
        let same = [day == 100, title_same, body_same];
        (same.iter().filter(|s| **s).count() >= 2).then_some(day + title + body)
    }
}

/// A line's words, each string whole.
fn values(line: &str) -> Vec<&str> {
    let (mut out, mut start, mut inside, mut escaped) = (Vec::new(), None, false, false);
    for (i, c) in line.char_indices() {
        if c.is_whitespace() && !inside {
            out.extend(start.take().map(|s| &line[s..i]));
            continue;
        }
        start = start.or(Some(i));
        if c == '"' && !escaped {
            inside = !inside;
        }
        escaped = inside && c == '\\' && !escaped;
    }
    out.extend(start.map(|s| &line[s..]));
    out
}

/// How often each word is there.
fn tally<'a>(words: impl Iterator<Item = &'a str>) -> Tally<'a> {
    let mut out = HashMap::new();
    for w in words {
        *out.entry(w).or_default() += 1;
    }
    out
}

/// How many of the words both have, of 100.
fn alike(a: &Tally, b: &Tally) -> usize {
    let same = |(w, n): (&&str, &usize)| b.get(w).map_or(0, |m| *n.min(m));
    match a.values().chain(b.values()).sum() {
        0 => 100,
        all => 200 * a.iter().map(same).sum::<usize>() / all,
    }
}

/// The entries that differ between two sets of files, `(path, text)`. One only moved, or only formatted anew, doesn't.
/// One gone and one new are one entry changed when what tells entries apart is mostly the same.
pub fn changes(before: &[(&str, &str)], after: &[(&str, &str)]) -> Vec<Change> {
    let same = |side: &[(&str, &str)], f: &(&str, &str)| side.contains(f);
    let read = |side: &[(&str, &str)], other: &[(&str, &str)]| -> Vec<Entry> {
        (side.iter().filter(|f| !same(other, f)))
            .flat_map(|(file, text)| entries(file, text))
            .collect()
    };
    let (mut old, mut new) = (read(before, after), read(after, before));
    cancel(&mut old, &mut new, |e| e.text.clone());
    cancel(&mut old, &mut new, |e| plain(&e.text));

    let old_looks: Vec<Look> = old.iter().map(Look::new).collect();
    let new_looks: Vec<Look> = new.iter().map(Look::new).collect();
    // a file rewritten whole: only entries of one day are compared then
    let many = old.len().saturating_mul(new.len()) > 1_000_000;
    let mut by_day: HashMap<Date, Vec<usize>> = HashMap::new();
    for (j, e) in new.iter().enumerate() {
        by_day.entry(e.date).or_default().push(j);
    }
    let all: Vec<usize> = (0..new.len()).collect();
    let mut pairs: Vec<(usize, bool, usize, usize)> = Vec::new();
    for (i, a) in old.iter().enumerate() {
        let near = if many {
            by_day.get(&a.date).map_or(&[][..], Vec::as_slice)
        } else {
            &all
        };
        for &j in near {
            let b = &new[j];
            if let Some(n) = old_looks[i].became(&new_looks[j]) {
                pairs.push((n, a.file == b.file, i, j));
            }
        }
    }
    // the most alike first, then those in one file, then in the files' order
    pairs.sort_by(|a, b| (b.0, b.1, a.2, a.3).cmp(&(a.0, a.1, b.2, b.3)));
    let (mut old, mut new): (Vec<_>, Vec<_>) = (
        old.into_iter().map(Some).collect(),
        new.into_iter().map(Some).collect(),
    );
    let mut out = Vec::new();
    for (_, _, i, j) in pairs {
        if old[i].is_some() && new[j].is_some() {
            out.push(Change {
                before: old[i].take(),
                after: new[j].take(),
            });
        }
    }
    out.extend(old.into_iter().flatten().map(|e| Change {
        before: Some(e),
        after: None,
    }));
    out.extend(new.into_iter().flatten().map(|e| Change {
        before: None,
        after: Some(e),
    }));
    out.sort_by(|a, b| a.place().cmp(&b.place()));
    out
}

/// An account's units of a currency before and after.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Balance {
    pub account: String,
    pub currency: String,
    pub before: Decimal,
    pub after: Decimal,
}

fn units(ledger: &Parsed) -> BTreeMap<(&str, &str), Decimal> {
    let mut out: BTreeMap<(&str, &str), Decimal> = BTreeMap::new();
    for d in &ledger.directives {
        let Kind::Transaction { postings, .. } = &d.kind else {
            continue;
        };
        for p in postings {
            let Some(u) = &p.units else { continue };
            if let (Some(n), Some(c)) = (u.number.as_option(), u.currency.as_option()) {
                let sum = out.entry((&p.account, c)).or_insert(crate::zero());
                *sum = *sum + *n;
            }
        }
    }
    out
}

/// Two versions of a ledger, and what differs.
pub struct Compared {
    pub entries: Vec<Change>,
    /// Nothing when either version lacks a file: its totals would be wrong.
    pub balances: Option<Vec<Balance>>,
    /// The files either version includes and can't read, before and after.
    pub unread: [Vec<String>; 2],
    /// How many errors each version has.
    pub errors: [usize; 2],
}

pub fn compare(before: &Parsed, after: &Parsed) -> Compared {
    let a: Vec<(&str, &str)> = before.files.iter().map(|f| (&*f.path, &*f.text)).collect();
    let b: Vec<(&str, &str)> = after.files.iter().map(|f| (&*f.path, &*f.text)).collect();
    let whole = before.unread.is_empty() && after.unread.is_empty();
    Compared {
        entries: changes(&a, &b),
        balances: whole.then(|| balances(before, after)),
        unread: [before.unread.clone(), after.unread.clone()],
        errors: [before.errors.len(), after.errors.len()],
    }
}

/// The balances that differ, by account. Of ledgers read whole: one that lacks a file has other totals.
pub fn balances(before: &Parsed, after: &Parsed) -> Vec<Balance> {
    let (a, b) = (units(before), units(after));
    let mut keys: Vec<_> = a.keys().chain(b.keys()).copied().collect();
    keys.sort_unstable();
    keys.dedup();
    let of = |m: &BTreeMap<(&str, &str), Decimal>, account, currency| {
        m.get(&(account, currency))
            .copied()
            .unwrap_or(crate::zero())
    };
    (keys.into_iter())
        .map(|(account, currency)| Balance {
            account: account.to_owned(),
            currency: currency.to_owned(),
            before: of(&a, account, currency),
            after: of(&b, account, currency),
        })
        .filter(|b| b.before != b.after)
        .collect()
}

/// The lines of both texts, in order: `-` only in the first, `+` only in the second, a space in both.
pub fn lines<'a>(before: &'a str, after: &'a str) -> Vec<(char, &'a str)> {
    let a: Vec<&str> = before.lines().map(str::trim_end).collect();
    let b: Vec<&str> = after.lines().map(str::trim_end).collect();
    // an entry has few lines; one with thousands is shown whole, twice
    if a.len().saturating_mul(b.len()) > 1_000_000 {
        let old = a.into_iter().map(|l| ('-', l));
        return old.chain(b.into_iter().map(|l| ('+', l))).collect();
    }
    // the longest common lines from each pair of places on
    let mut most = vec![vec![0_u32; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            most[i][j] = if a[i] == b[j] {
                most[i + 1][j + 1] + 1
            } else {
                most[i + 1][j].max(most[i][j + 1])
            };
        }
    }
    let (mut i, mut j, mut out) = (0, 0, Vec::new());
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            out.push((' ', a[i]));
            (i, j) = (i + 1, j + 1);
        } else if j == b.len() || (i < a.len() && most[i + 1][j] >= most[i][j + 1]) {
            out.push(('-', a[i]));
            i += 1;
        } else {
            out.push(('+', b[j]));
            j += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each change's first lines, `before > after`.
    fn told(before: &str, after: &str) -> Vec<String> {
        let head = |e: &Option<Entry>| e.as_ref().map_or(String::new(), |e| e.head().to_owned());
        (changes(&[("a", before)], &[("a", after)]).iter())
            .map(|c| format!("{} > {}", head(&c.before), head(&c.after)))
            .collect()
    }

    fn txn(date: &str, title: &str, account: &str, n: &str) -> String {
        format!("{date} * {title}\n  {account}  {n} USD\n  Assets:Cash\n")
    }

    #[test]
    fn like_entries_are_not_taken_for_one_another() {
        let coffee = |d| txn(d, "\"Bean Bar\" \"Coffee\"", "Expenses:Food", "4");
        let other = txn("2026-01-05", "\"Taxi\" \"Home\"", "Expenses:Travel", "20");
        // another shop on the same day
        assert_eq!(told(&coffee("2026-01-05"), &other).len(), 2);
        // the same shop on another day, for another amount
        let later = coffee("2026-01-09").replace("4 USD", "6 USD");
        assert_eq!(told(&coffee("2026-01-05"), &later).len(), 2);
        // one deleted among several alike
        let days = ["2026-01-05", "2026-01-06", "2026-01-07"].map(coffee);
        let left = [&*days[0], &days[2]].concat();
        assert_eq!(
            told(&days.concat(), &left),
            ["2026-01-06 * \"Bean Bar\" \"Coffee\" > "]
        );
        // a day, a narration or an amount corrected
        let was = coffee("2026-01-05");
        for (from, to) in [
            ("01-05", "01-04"),
            ("Coffee", "Coffee and cake"),
            ("4 USD", "5 USD"),
        ] {
            assert_eq!(told(&was, &was.replace(from, to)).len(), 1, "{to}");
        }
    }

    #[test]
    fn a_directive_is_known_by_what_it_is_about() {
        let food = "2026-01-01 custom \"budget\" Expenses:Food \"monthly\" 400 USD\n";
        let travel = food.replace("Food", "Travel");
        assert_eq!(told(food, &travel).len(), 2);
        assert_eq!(told(food, &food.replace("400", "450")).len(), 1);
        let goal = "2026-01-01 custom \"goal\" \"Trip one\" Assets:Bank 500 USD\n";
        assert_eq!(told(goal, &goal.replace("one", "two")).len(), 2);
        let price = "2026-01-01 price EUR 1.1 USD\n";
        assert_eq!(told(price, &price.replace("EUR", "GBP")).len(), 2);
        assert_eq!(told(price, &price.replace("1.1", "1.2")).len(), 1);
    }
}
