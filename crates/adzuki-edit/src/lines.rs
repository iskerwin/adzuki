//! Edits that name what they change by its text, not by its place: for an app that keeps its edits in a queue and
//! applies them again to whatever the file has become meanwhile. One that no longer finds what it changes, or finds
//! it more than once and can't tell which, changes nothing (`None`).
//!
//! The rules are Ledger X's, whose queue is on its users' phones: the same edit has to give the same text. A line
//! ends at `\n`; texts that differ only in how an accent is encoded are the same text.

use unicode_general_category::{GeneralCategory as G, get_general_category};
use unicode_normalization::UnicodeNormalization;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LineEdit {
    /// `entry` after the last entry of `date` or earlier.
    Insert { entry: String, date: String },
    /// The block `old`, and one blank line beside it. `at` is the 1-based line it started on: of several copies
    /// only the one still there is taken; a single copy is taken wherever it is; without `at`, the first.
    Remove { old: String, at: Option<u32> },
    /// The block `old`, as in [`LineEdit::Remove`], reads `new`.
    Replace {
        old: String,
        new: String,
        at: Option<u32>,
    },
    /// The first line equal to `line`.
    RemoveLine { line: String },
    /// `add` (` ^link` or ` #tag ^link`) at the end of the line `header`, on line `at` or the first there is.
    Mark {
        header: String,
        at: Option<u32>,
        add: String,
    },
    /// `line`, an `include`, after the last one of the same folder.
    Include { line: String },
    /// `line`, a balance assertion, after the account's last one of `date` or earlier. With `replacing`, a
    /// currency, it takes the place of the account's assertion of that day in that currency.
    Balance {
        line: String,
        date: String,
        account: String,
        replacing: Option<String>,
    },
    /// An account and those under it, everywhere in the text.
    RenameAccount { from: String, to: String },
    /// A payee, on transactions and in `payee:` metadata.
    RenamePayee { from: String, to: String },
}

/// `text` with `edit` made, or `None` when what it changes isn't there as it was.
pub fn edit_lines(text: &str, edit: &LineEdit) -> Option<String> {
    use LineEdit as E;
    Some(match edit {
        E::Insert { entry, date } => insert(text, entry, date),
        E::Remove { old, at } => return remove(text, old, *at),
        E::Replace { old, new, at } => return replace(text, old, new, *at),
        E::RemoveLine { line } => return remove_line(text, line),
        E::Mark { header, at, add } => return mark(text, header, *at, add),
        E::Include { line } => include(text, line),
        E::Balance {
            line,
            date,
            account,
            replacing,
        } => balance(text, line, date, account, replacing.as_deref()),
        E::RenameAccount { from, to } => rename_account(text, from, to),
        E::RenamePayee { from, to } => rename_payee(text, from, to),
    })
}

fn space(c: char) -> bool {
    c.is_whitespace() || c == '\u{feff}'
}

/// Foundation's `whitespacesAndNewlines`.
fn blank(l: &str) -> bool {
    l.chars().all(|c| c.is_whitespace() || c == '\u{200b}')
}

fn trim_end(s: &str) -> &str {
    s.trim_end_matches(space)
}

fn same(a: &str, b: &str) -> bool {
    a == b || (!(a.is_ascii() && b.is_ascii()) && a.nfc().eq(b.nfc()))
}

/// The date a line starts with, followed by a space.
fn leading_date(l: &str) -> Option<&str> {
    let b = l.as_bytes();
    let digits = [0, 1, 2, 3, 5, 6, 8, 9];
    let dated = b.len() > 10
        && digits.iter().all(|i| b[*i].is_ascii_digit())
        && b[4] == b'-'
        && b[7] == b'-'
        && l[10..].starts_with(space);
    dated.then(|| &l[..10])
}

fn starts_with_year(l: &str) -> bool {
    let b = l.as_bytes();
    b.len() >= 5 && b[..4].iter().all(u8::is_ascii_digit) && b[4] == b'-'
}

fn indented(l: &str) -> bool {
    l.starts_with([' ', '\t'])
}

fn insert(text: &str, entry: &str, date: &str) -> String {
    let lines: Vec<&str> = trim_end(text).split('\n').collect();
    if lines == [""] {
        return format!("{entry}\n");
    }
    let dated = |(i, l): (usize, &&'_ str)| leading_date(l).map(|d| (i, d.to_owned()));
    let blocks: Vec<(usize, String)> = lines.iter().enumerate().filter_map(dated).collect();
    let end = match (
        blocks.iter().rfind(|(_, d)| d.as_str() <= date),
        blocks.first(),
    ) {
        (Some((last, _)), _) => {
            let body = lines[last + 1..].iter();
            last + 1 + body.take_while(|l| !blank(l) && indented(l)).count()
        }
        // before everything dated, whatever stands above it (options, a comment)
        (None, Some((first, _))) => {
            let mut out = lines[..*first].to_vec();
            out.extend([entry, ""]);
            out.extend(&lines[*first..]);
            return out.join("\n") + "\n";
        }
        (None, None) => lines.len(),
    };
    let (before, after) = lines.split_at(end);
    let gap = after.iter().take_while(|l| blank(l)).count();
    let after = &after[gap..];
    // one-line entries among one-line entries (balance, price, open) stay together
    let single = !entry.contains('\n');
    let above = before.last().is_some_and(|l| starts_with_year(l));
    let below = after.first().is_some_and(|l| starts_with_year(l))
        && !after.get(1).is_some_and(|l| indented(l));
    let mut out = before.to_vec();
    if !(single && above) {
        out.push("");
    }
    out.push(entry);
    if !(after.is_empty() || single && below) {
        out.push("");
    }
    out.extend(after);
    out.join("\n") + "\n"
}

/// The line `old` is on, and how many it takes.
fn find(lines: &[&str], old: &str, at: Option<u32>) -> Option<(usize, usize)> {
    let old: Vec<&str> = old.split('\n').map(trim_end).collect();
    let here = |i: &usize| {
        let there = &lines[*i..*i + old.len()];
        there.iter().zip(&old).all(|(a, b)| same(trim_end(a), b))
    };
    let mut hits = (0..(lines.len() + 1).saturating_sub(old.len())).filter(here);
    let i = match at {
        None => hits.next(),
        Some(at) => {
            let hits: Vec<usize> = hits.collect();
            let there = hits.iter().find(|i| **i + 1 == at as usize);
            there
                .or(if hits.len() == 1 { hits.first() } else { None })
                .copied()
        }
    };
    i.map(|i| (i, old.len()))
}

fn replace(text: &str, old: &str, new: &str, at: Option<u32>) -> Option<String> {
    if old.is_empty() {
        return None;
    }
    let mut lines: Vec<&str> = text.split('\n').collect();
    let (i, n) = find(&lines, old, at)?;
    lines.splice(i..i + n, [new]);
    Some(lines.join("\n"))
}

fn remove(text: &str, old: &str, at: Option<u32>) -> Option<String> {
    let mut lines: Vec<&str> = text.split('\n').collect();
    let (i, n) = find(&lines, old, at)?;
    let (mut start, mut end) = (i, i + n);
    if lines.get(end).is_some_and(|l| blank(l)) {
        end += 1;
    } else if i > 0 && blank(lines[i - 1]) {
        start -= 1;
    }
    lines.drain(start..end);
    Some(lines.join("\n"))
}

fn remove_line(text: &str, line: &str) -> Option<String> {
    let line = trim_end(line);
    let mut lines: Vec<&str> = text.split('\n').collect();
    let i = (lines.iter()).position(|l| !line.is_empty() && same(trim_end(l), line))?;
    lines.remove(i);
    Some(lines.join("\n"))
}

fn mark(text: &str, header: &str, at: Option<u32>, add: &str) -> Option<String> {
    let mut lines: Vec<&str> = text.split('\n').collect();
    let there = |i: &usize| lines.get(*i).is_some_and(|l| same(l, header));
    let at = at.and_then(|n| (n as usize).checked_sub(1)).filter(there);
    let i = at.or_else(|| lines.iter().position(|l| same(l, header)))?;
    let word = |c: char| c == ' ' || c == '\t';
    let last =
        add.trim_matches(|c: char| c == '\t' || get_general_category(c) == G::SpaceSeparator);
    let last = last.rsplit(' ').next().unwrap_or("");
    if lines[i].split(word).any(|w| !w.is_empty() && same(w, last)) {
        return Some(text.to_owned());
    }
    let marked = format!("{}{add}", trim_end(lines[i]));
    lines[i] = &marked;
    Some(lines.join("\n"))
}

fn include(text: &str, line: &str) -> String {
    // the folder of the first quoted path, with its slash
    let folder = |l: &str| {
        let path = l.split('"').nth(1).unwrap_or("");
        path[..path.rfind('/').map_or(0, |i| i + 1)].to_owned()
    };
    let to = folder(line);
    let mut lines: Vec<&str> = text.split('\n').collect();
    let beside = |l: &&str| l.starts_with("include") && same(&folder(l), &to);
    match lines.iter().rposition(beside) {
        None => format!("{}\n{line}\n", trim_end(text)),
        Some(i) => {
            lines.insert(i + 1, line);
            lines.join("\n")
        }
    }
}

fn balance(text: &str, line: &str, date: &str, account: &str, replacing: Option<&str>) -> String {
    let mut lines: Vec<&str> = trim_end(text).split('\n').collect();
    // what follows the account and one space, and the date, when `l` asserts this account's balance
    let asserts = |l: &'_ str| -> Option<(String, String)> {
        let day = leading_date(l)?;
        let rest = l[10..].trim_start().strip_prefix("balance")?;
        let of = rest.trim_start();
        let of = (of.len() < rest.len()).then(|| of.strip_prefix(account))??;
        let mut of = of.chars();
        of.next().filter(|c| c.is_whitespace())?;
        Some((day.to_owned(), of.as_str().to_owned()))
    };
    if let Some(currency) = replacing {
        let in_it = |l: &&str| {
            asserts(l).is_some_and(|(day, amount)| {
                let end = |c: char| c.is_whitespace() || c == ';';
                day == date
                    && (amount.char_indices())
                        .take_while(|(_, c)| *c != ';')
                        .filter(|(_, c)| c.is_whitespace())
                        .filter_map(|(i, c)| amount[i + c.len_utf8()..].strip_prefix(currency))
                        .any(|rest| rest.is_empty() || rest.starts_with(end))
            })
        };
        if let Some(i) = lines.iter().position(in_it) {
            lines[i] = line;
            return lines.join("\n") + "\n";
        }
    }
    let own: Vec<(usize, String)> = (lines.iter().enumerate())
        .filter_map(|(i, l)| asserts(l).map(|(day, _)| (i, day)))
        .collect();
    let by_then = own.iter().rfind(|(_, day)| day.as_str() <= date);
    match by_then.or(own.last()) {
        Some((i, _)) => lines.insert(i + 1, line),
        None => lines.extend(["", line]),
    }
    lines.join("\n") + "\n"
}

fn letter_or_number(c: char) -> bool {
    use G::*;
    matches!(
        get_general_category(c),
        UppercaseLetter
            | LowercaseLetter
            | TitlecaseLetter
            | ModifierLetter
            | OtherLetter
            | DecimalNumber
            | LetterNumber
            | OtherNumber
    )
}

/// Where `name` stands as an account or the start of one, not inside another name.
fn accounts<'a>(text: &'a str, name: &'a str) -> impl Iterator<Item = usize> + 'a {
    let mut from = 0;
    std::iter::from_fn(move || {
        while !name.is_empty() {
            let i = from + text[from..].find(name)?;
            let end = i + name.len();
            let before = text[..i].chars().next_back();
            let after = text[end..].chars().next();
            if !before.is_some_and(|c| letter_or_number(c) || c == ':' || c == '-')
                && !after.is_some_and(|c| letter_or_number(c) || c == '-')
            {
                from = end;
                return Some(i);
            }
            from = i + text[i..].chars().next().map_or(1, char::len_utf8);
        }
        None
    })
}

fn rename_account(text: &str, from: &str, to: &str) -> String {
    if to.is_empty() || same(from, to) {
        return text.to_owned();
    }
    let at: Vec<_> = accounts(text, from).map(|i| i..i + from.len()).collect();
    put(text, &at, to)
}

/// How often an account, or one under it, is named.
pub fn count_account(text: &str, name: &str) -> usize {
    accounts(text, name).count()
}

fn put(text: &str, at: &[std::ops::Range<usize>], new: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    for r in at {
        out.push_str(&text[from..r.start]);
        out.push_str(new);
        from = r.end;
    }
    out + &text[from..]
}

fn ends_line(c: char) -> bool {
    matches!(
        c,
        '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{85}' | '\u{2028}' | '\u{2029}'
    )
}

/// The length of the string `s` starts with, quotes included. It may run over lines.
fn string(s: &str) -> Option<usize> {
    let mut cs = s.char_indices();
    cs.next().filter(|(_, c)| *c == '"')?;
    while let Some((i, c)) = cs.next() {
        match c {
            '"' => return Some(i + 1),
            '\\' => {
                cs.next().filter(|(_, c)| !ends_line(*c))?;
            }
            _ => {}
        }
    }
    None
}

/// `s` after one or more spaces and tabs.
fn gap(s: &str) -> Option<&str> {
    let rest = s.trim_start_matches([' ', '\t']);
    (rest.len() < s.len()).then_some(rest)
}

/// The payee, and what follows it, of the transaction with a payee and a narration that `s` starts with; how far
/// the narration goes.
fn header(s: &str) -> Option<(std::ops::Range<usize>, usize)> {
    let b = s.as_bytes();
    let dated = b.len() > 10
        && [0, 1, 2, 3, 5, 6, 8, 9]
            .iter()
            .all(|i| b[*i].is_ascii_digit())
        && b[4] == b'-'
        && b[7] == b'-';
    let rest = dated.then(|| s.get(10..)).flatten().and_then(gap)?;
    let flag = |c: char| c.is_ascii_uppercase() || "*!?#%&".contains(c);
    let rest = rest
        .strip_prefix("txn")
        .or_else(|| rest.strip_prefix(flag))?;
    let payee = gap(rest)?;
    let start = s.len() - payee.len();
    let end = start + string(payee)?;
    let narration = gap(&s[end..])?;
    Some((start..end, s.len() - narration.len() + string(narration)?))
}

/// The payee of the `payee:` line `s` starts with.
fn metadata(s: &str) -> Option<(std::ops::Range<usize>, usize)> {
    let rest = gap(s)?.strip_prefix("payee:")?;
    let value = rest.trim_start_matches([' ', '\t']);
    let start = s.len() - value.len();
    let end = start + string(value)?;
    Some((start..end, end))
}

fn unquoted(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut cs = s[1..s.len() - 1].chars();
    while let Some(c) = cs.next() {
        out.extend(match c {
            '\\' => cs.next().map(|c| match c {
                'n' => '\n',
                't' => '\t',
                'r' => '\r',
                'f' => '\u{c}',
                'b' => '\u{8}',
                c => c,
            }),
            c => Some(c),
        });
    }
    out
}

/// Where a payee is written, quotes included.
fn payees(text: &str, name: &str) -> Vec<std::ops::Range<usize>> {
    let mut starts = vec![0];
    for (i, c) in text.char_indices().filter(|(_, c)| ends_line(*c)) {
        let next = i + c.len_utf8();
        if next < text.len() && !(c == '\r' && text[next..].starts_with('\n')) {
            starts.push(next);
        }
    }
    let mut out = Vec::new();
    for find in [header, metadata] {
        let mut from = 0;
        for start in &starts {
            if *start < from {
                continue;
            }
            if let Some((payee, end)) = find(&text[*start..]) {
                from = start + end;
                out.push(start + payee.start..start + payee.end);
            }
        }
    }
    out.retain(|r| same(&unquoted(&text[r.clone()]), name));
    out.sort_by_key(|r| r.start);
    // a string over several lines may hold what looks like another: the outer one is meant
    out.dedup_by(|b, a| b.start < a.end);
    out
}

/// [`crate::intent::quoted`], with every control character Beancount reads escaped.
fn quoted(s: &str) -> String {
    let s = crate::intent::quoted(s);
    s.replace('\r', "\\r")
        .replace('\u{c}', "\\f")
        .replace('\u{8}', "\\b")
}

fn rename_payee(text: &str, from: &str, to: &str) -> String {
    if from.is_empty() || to.trim().is_empty() || same(from, to) {
        return text.to_owned();
    }
    put(text, &payees(text, from), &quoted(to))
}

/// How many transactions and `payee:` lines name a payee.
pub fn count_payee(text: &str, name: &str) -> usize {
    payees(text, name).len()
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: &str = "2026-10-17 * \"Shop\" \"Coffee\"\n  Expenses:Food  12.00 CNY\n  Assets:Bank";

    fn insert_at(text: &str, entry: &str) -> String {
        let (entry, date) = (entry.to_owned(), entry[..10].to_owned());
        edit_lines(text, &LineEdit::Insert { entry, date }).unwrap()
    }

    fn replace_at(text: &str, old: &str, new: &str, at: Option<u32>) -> Option<String> {
        let (old, new) = (old.to_owned(), new.to_owned());
        edit_lines(text, &LineEdit::Replace { old, new, at })
    }

    #[test]
    fn an_entry_goes_after_the_last_of_its_day() {
        assert_eq!(insert_at("", DAY), format!("{DAY}\n"));
        assert_eq!(insert_at("; notes\n", DAY), format!("; notes\n\n{DAY}\n"));
        let later = "2026-11-01 * \"later\"\n  Assets:Bank  1 CNY\n  Income:Pay\n";
        assert_eq!(
            insert_at(&format!("; top\n{later}"), DAY),
            format!("; top\n{DAY}\n\n{later}")
        );
        assert_eq!(
            insert_at(&format!("{DAY}\n\n\n\n{later}"), DAY),
            format!("{DAY}\n\n{DAY}\n\n{later}")
        );
        // one line among one-line entries
        let prices = "2026-01-01 price EUR 8 CNY\n2026-03-01 price EUR 8.2 CNY\n";
        let new = "2026-02-01 price EUR 8.1 CNY";
        assert_eq!(
            insert_at(prices, new),
            "2026-01-01 price EUR 8 CNY\n2026-02-01 price EUR 8.1 CNY\n2026-03-01 price EUR 8.2 CNY\n"
        );
        assert_eq!(
            insert_at(&format!("{DAY}\n"), "2026-10-18 price EUR 8 CNY"),
            format!("{DAY}\n\n2026-10-18 price EUR 8 CNY\n")
        );
    }

    #[test]
    fn of_two_copies_the_one_on_its_line() {
        let twice = format!("{DAY}\n\n{DAY}\n");
        let new = "2026-10-17 note Assets:Bank \"x\"";
        assert_eq!(
            replace_at(&twice, DAY, new, Some(5)).unwrap(),
            format!("{DAY}\n\n{new}\n")
        );
        assert_eq!(
            replace_at(&twice, DAY, new, None).unwrap(),
            format!("{new}\n\n{DAY}\n")
        );
        // both have moved: neither is taken for the other
        assert_eq!(replace_at(&format!("\n{twice}"), DAY, new, Some(5)), None);
        // one that has moved is still that one, and spaces at the ends of lines don't matter
        let moved = format!("; above\n\n{}\n", DAY.replace("CNY\n", "CNY  \r\n"));
        assert_eq!(
            replace_at(&moved, DAY, new, Some(1)).unwrap(),
            format!("; above\n\n{new}\n")
        );
        assert_eq!(replace_at(&DAY.replace("12", "13"), DAY, new, None), None);
        assert_eq!(replace_at("\n", "", new, None), None);
        // more lines than there are
        assert_eq!(replace_at("a", "a\nb", new, None), None);
    }

    #[test]
    fn a_block_goes_with_one_blank_line() {
        let gone = |text: &str| {
            let old = DAY.to_owned();
            edit_lines(text, &LineEdit::Remove { old, at: None }).unwrap()
        };
        assert_eq!(gone(&format!("; a\n\n{DAY}\n\n; b\n")), "; a\n\n; b\n");
        assert_eq!(gone(&format!("; a\n\n{DAY}\n; b\n")), "; a\n; b\n");
        let line =
            |line: &str| edit_lines("a\n\nb  \nc", &LineEdit::RemoveLine { line: line.into() });
        assert_eq!(line("b").unwrap(), "a\n\nc");
        assert_eq!((line("d"), line(" ")), (None, None));
    }

    #[test]
    fn a_link_is_added_once() {
        let marked = |text: &str, header: &str, at| {
            let (header, add) = (header.to_owned(), " #paid ^trip".to_owned());
            edit_lines(text, &LineEdit::Mark { header, at, add })
        };
        assert_eq!(
            marked("a\nb \nb ", "b ", Some(3)).unwrap(),
            "a\nb \nb #paid ^trip"
        );
        assert_eq!(
            marked("a\nb\nb", "b", Some(1)).unwrap(),
            "a\nb #paid ^trip\nb"
        );
        assert_eq!(marked("b ^trip", "b ^trip", None).unwrap(), "b ^trip");
        assert_eq!(
            marked("b ^trip-2", "b ^trip-2", None).unwrap(),
            "b ^trip-2 #paid ^trip"
        );
        assert_eq!(marked("a", "b", Some(1)), None);
    }

    #[test]
    fn an_include_joins_those_of_its_folder() {
        let line = "include \"journals/2027.bean\"".to_owned();
        let add = |text: &str| edit_lines(text, &LineEdit::Include { line: line.clone() }).unwrap();
        let had = "include \"journals/2026.bean\"\ninclude \"prices.bean\"\n";
        assert_eq!(
            add(had),
            format!("include \"journals/2026.bean\"\n{line}\ninclude \"prices.bean\"\n")
        );
        assert_eq!(
            add("include \"a.bean\"\n\n"),
            format!("include \"a.bean\"\n{line}\n")
        );
    }

    #[test]
    fn a_balance_follows_the_accounts_others() {
        let had = "2026-01-01 balance Assets:A  1 CNY\n2026-03-01 balance Assets:A  3 CNY ; USD\n2026-01-01 balance Assets:A:B 5 CNY\n";
        let set = |account: &str, date: &str, replacing: Option<&str>| {
            let edit = LineEdit::Balance {
                line: "NEW".into(),
                date: date.into(),
                account: account.into(),
                replacing: replacing.map(str::to_owned),
            };
            let out = edit_lines(had, &edit).unwrap();
            out.lines()
                .map(|l| if l == "NEW" { l } else { "" })
                .position(|l| l == "NEW")
                .map(|i| (i, out.lines().count()))
        };
        assert_eq!(set("Assets:A", "2026-02-01", None), Some((1, 4)));
        assert_eq!(set("Assets:A", "2025-02-01", None), Some((2, 4)));
        assert_eq!(set("Assets:C", "2026-02-01", None), Some((4, 5)));
        assert_eq!(set("Assets:A", "2026-03-01", Some("CNY")), Some((1, 3)));
        // a currency in a comment isn't the assertion's
        assert_eq!(set("Assets:A", "2026-03-01", Some("USD")), Some((2, 4)));
    }

    #[test]
    fn an_account_is_renamed_with_those_under_it() {
        let text = "Assets:Bank Assets:Bank:X Assets:Bank2 Assets:Bank_x \"Assets:Bank\" ;Assets:Bank-A XAssets:Bank 银Assets:Bank";
        let (from, to) = ("Assets:Bank".to_owned(), "Assets:$1\\B".to_owned());
        assert_eq!(count_account(text, &from), 4);
        assert_eq!(
            edit_lines(text, &LineEdit::RenameAccount { from, to }).unwrap(),
            "Assets:$1\\B Assets:$1\\B:X Assets:Bank2 Assets:$1\\B_x \"Assets:$1\\B\" ;Assets:Bank-A XAssets:Bank 银Assets:Bank"
        );
    }

    #[test]
    fn a_payee_is_renamed_where_it_is_one() {
        let text = "2026-01-01 * \"Say \\\"hi\\\"\" \"Say\"\n  payee: \"Say \\\"hi\\\"\"\n2026-01-02 * \"Say \\\"hi\\\"\"\n2026-01-03 txn \"cafe\u{301}\" \"two\nlines\"\r\n2026-01-04 ! \"caf\u{e9}\" \"\"\n";
        let rename = |from: &str, to: &str| {
            let (from, to) = (from.to_owned(), to.to_owned());
            edit_lines(text, &LineEdit::RenamePayee { from, to }).unwrap()
        };
        // a lone string is a narration
        assert_eq!(count_payee(text, "Say \"hi\""), 2);
        assert_eq!(
            rename("Say \"hi\"", "A\\B\r")
                .matches("\"A\\\\B\\r\"")
                .count(),
            2
        );
        // however its accent is written
        assert_eq!(rename("caf\u{e9}", "Bar").matches("\"Bar\"").count(), 2);
        assert_eq!(
            (rename("Say", "Bar"), rename("caf\u{e9}", " ")),
            (text.to_owned(), text.to_owned())
        );
    }
}
