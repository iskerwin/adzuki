//! What is typed into the journal's search box (docs/search.md), as Ledger X's phone app reads it too: words, each of
//! which a transaction has to match. Unlike the filter (`filter.rs`), any text can be read, and only transactions match.

use std::collections::HashMap;

use adzuki_core::data::{Amount, Directive, Kind, MetaValue, Posting};
use adzuki_core::{Date, Decimal};

/// Other names an account is found by.
pub type Names = HashMap<String, Vec<String>>;

#[derive(Default)]
pub struct Search {
    words: Vec<Word>,
    names: Names,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Anywhere,
    Account,
    Payee,
    Narration,
    Person,
}

#[derive(Clone, Debug, PartialEq)]
enum Word {
    Flagged,
    Tag(String),
    Link(String),
    Over(Decimal),
    Under(Decimal),
    /// An amount, or these digits in the date.
    Number(Decimal, String),
    Amounts(Decimal, Decimal),
    /// From the first day to the last.
    Days(Date, Date),
    /// In lower case.
    Text(Part, String),
    Not(Box<Word>),
    Any(Vec<Word>),
}

const PARTS: [(&str, Part); 13] = [
    ("account:", Part::Account),
    ("acct:", Part::Account),
    ("科目:", Part::Account),
    ("账户:", Part::Account),
    ("payee:", Part::Payee),
    ("收付款方:", Part::Payee),
    ("商户:", Part::Payee),
    ("note:", Part::Narration),
    ("narration:", Part::Narration),
    ("摘要:", Part::Narration),
    ("备注:", Part::Narration),
    ("person:", Part::Person),
    ("对方:", Part::Person),
];

/// The words of a search, a phrase in quotes being one.
pub fn words(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    let mut closing = None;
    for c in text.chars() {
        if closing == Some(c) {
            closing = None;
        } else if closing.is_some() {
            word.push(c);
        } else if let Some(end) = closes(c)
            && (word.is_empty() || word == "-" || word.ends_with([':', '：']))
        {
            closing = Some(end);
        } else if c.is_whitespace() {
            if !word.is_empty() {
                out.push(std::mem::take(&mut word));
            }
        } else {
            word.push(c);
        }
    }
    if !word.is_empty() {
        out.push(word);
    }
    out
}

/// `text` without the word `word`, or with it if it isn't there.
pub fn toggled(text: &str, word: &str) -> String {
    let all = words(text);
    let rest: Vec<String> = (all.iter())
        .filter(|w| *w != word)
        .map(|w| quoted(w))
        .collect();
    if rest.len() < all.len() {
        rest.join(" ")
    } else {
        format!("{} {}", text.trim(), quoted(word))
            .trim()
            .to_owned()
    }
}

/// A word as it is typed: one with a space in it is in quotes, after what it is about.
fn quoted(word: &str) -> String {
    let (not, rest) = match word.strip_prefix('-') {
        Some(r) if !r.is_empty() => ("-", r),
        _ => ("", word),
    };
    let (about, text) = part(rest).map_or(("", rest), |(len, _)| rest.split_at(len));
    if !text.contains(char::is_whitespace) && text.chars().next().and_then(closes).is_none() {
        return word.to_owned();
    }
    let (open, close) = if text.contains('"') {
        ('「', '」')
    } else {
        ('"', '"')
    };
    // `-account:"…"` opens its quotes after the colon, `-"…"` after the dash
    format!("{not}{about}{open}{text}{close}")
}

fn closes(c: char) -> Option<char> {
    match c {
        '"' => Some('"'),
        '“' => Some('”'),
        '「' => Some('」'),
        _ => None,
    }
}

impl Search {
    pub fn new(text: &str, today: Date, names: Names) -> Self {
        let words = read(&words(text), today);
        Self { words, names }
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    pub fn keeps(&self, d: &Directive) -> bool {
        self.is_empty()
            || matches!(d.kind, Kind::Transaction { .. })
                && self.words.iter().all(|w| self.fits(w, d))
    }

    fn fits(&self, word: &Word, d: &Directive) -> bool {
        let Kind::Transaction {
            flag,
            payee,
            narration,
            tags,
            links,
            postings,
        } = &d.kind
        else {
            return false;
        };
        let sizes = || postings.iter().map(size);
        let near = Decimal::new(false, 5, -3);
        match word {
            Word::Flagged => *flag == '!',
            Word::Tag(t) => tags.iter().any(|x| x.contains(t.as_str())),
            Word::Link(l) => links.iter().any(|x| x.contains(l.as_str())),
            Word::Over(n) => sizes().any(|s| s > *n),
            Word::Under(n) => sizes().all(|s| s < *n),
            Word::Number(n, digits) => {
                sizes().any(|s| (s - *n).abs() < near) || d.date.to_string().contains(digits)
            }
            Word::Amounts(a, b) => sizes().any(|s| s >= *a - near && s <= *b + near),
            Word::Days(a, b) => (*a..=*b).contains(&d.date),
            Word::Not(w) => !self.fits(w, d),
            Word::Any(all) => all.iter().any(|w| self.fits(w, d)),
            Word::Text(part, text) => {
                let has = |s: &str| s.to_lowercase().contains(text.as_str());
                let payee = payee.as_deref().unwrap_or_default();
                let account = || {
                    postings.iter().any(|p| {
                        let names = self.names.get(&p.account);
                        has(&p.account) || names.into_iter().flatten().any(|n| has(n))
                    })
                };
                let person = || postings.iter().filter_map(person).any(has);
                match part {
                    Part::Account => account(),
                    Part::Payee => has(payee),
                    Part::Narration => has(narration),
                    Part::Person => person(),
                    Part::Anywhere => has(&format!("{payee} {narration}")) || account() || person(),
                }
            }
        }
    }
}

fn size(p: &Posting) -> Decimal {
    let number = |a: &Amount| a.number.as_option().copied();
    p.units
        .as_ref()
        .and_then(number)
        .unwrap_or(Decimal::ZERO)
        .abs()
}

fn person(p: &Posting) -> Option<&str> {
    match p.meta_get("person")? {
        MetaValue::Str(s) => Some(s),
        _ => None,
    }
}

fn read(words: &[String], today: Date) -> Vec<Word> {
    let days = |w: Option<&String>| w.and_then(|w| span(w, today));
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(w) = words.get(i) {
        let next = words.get(i + 1);
        let to = next.is_some_and(|n| n == "-" || n == "~");
        let alone = is_day(w, today);
        if (alone || to)
            && let Some(a) = days(Some(w))
        {
            // `2026-07 - 2026-08`, or one after the other
            if (to || next.is_some_and(|n| n == ".."))
                && let Some(b) = days(words.get(i + 2))
            {
                out.push(both(a, b));
                i += 3;
                continue;
            }
            if alone
                && next.is_some_and(|n| is_day(n, today))
                && let Some(b) = days(next)
            {
                out.push(both(a, b));
                i += 2;
                continue;
            }
        }
        let rest = w.strip_prefix('-');
        match rest.filter(|r| !r.is_empty() && !r.starts_with(|c: char| c.is_ascii_digit())) {
            Some(r) => out.extend(one(r, today).map(|w| Word::Not(Box::new(w)))),
            None => out.extend(one(w, today)),
        }
        i += 1;
    }
    out
}

fn both(a: (Date, Date), b: (Date, Date)) -> Word {
    Word::Days(a.0.min(b.0), a.1.max(b.1))
}

fn one(word: &str, today: Date) -> Option<Word> {
    let word = word.replace('：', ":").replace('｜', "|");
    if word.contains('|') {
        // what the first is about, the others are too unless they say
        let mut parts = word.split('|').filter(|p| !p.is_empty());
        let first = parts.next()?;
        let lead = lead(first);
        let own = |p: &str| p.starts_with(['#', '^']) || p.contains(':');
        let rest = parts.filter_map(|p| match own(p) {
            true => one(p, today),
            false => one(&format!("{lead}{p}"), today),
        });
        let mut all: Vec<Word> = one(first, today).into_iter().chain(rest).collect();
        return match all.len() {
            0 | 1 => all.pop(),
            _ => Some(Word::Any(all)),
        };
    }
    if is_day(&word, today) {
        return span(&word, today).map(|(a, b)| Word::Days(a, b));
    }
    if ["-", "~", ".."].contains(&&*word) {
        return None;
    }
    if word == "!" {
        return Some(Word::Flagged);
    }
    let some = |s: &str| (!s.is_empty()).then(|| s.to_owned());
    if let Some(t) = word.strip_prefix('#').or_else(|| word.strip_prefix("tag:")) {
        return some(t).map(Word::Tag);
    }
    if let Some(l) = word.strip_prefix('^') {
        return some(l).map(Word::Link);
    }
    if let Some((len, part)) = part(&word) {
        return some(&word[len..].to_lowercase()).map(|t| Word::Text(part, t));
    }
    for between in ["~", ".."] {
        if let Some((a, b)) = word.split_once(between) {
            if let (Some(a), Some(b)) = (span(a, today), span(b, today)) {
                return Some(both(a, b));
            }
            if let (Some(a), Some(b)) = (number(a), number(b)) {
                return Some(Word::Amounts(a.min(b), a.max(b)));
            }
        }
    }
    if let Some(n) = word.strip_prefix('>').and_then(number) {
        return Some(Word::Over(n));
    }
    if let Some(n) = word.strip_prefix('<').and_then(number) {
        return Some(Word::Under(n));
    }
    if let Some(n) = number(&word) {
        return Some(Word::Number(n, word));
    }
    Some(Word::Text(Part::Anywhere, word.to_lowercase()))
}

/// `account:` and the like at the start of a word: how long it is, and what it names.
fn part(word: &str) -> Option<(usize, Part)> {
    PARTS.iter().find_map(|(p, part)| {
        let start = word.get(..p.len())?;
        start.eq_ignore_ascii_case(p).then_some((p.len(), *part))
    })
}

fn lead(word: &str) -> &str {
    if word.starts_with(['#', '^']) {
        &word[..1]
    } else if word.starts_with("tag:") {
        &word[..4]
    } else {
        part(word).map_or("", |(len, _)| &word[..len])
    }
}

/// Digits, with or without a fraction.
fn number(s: &str) -> Option<Decimal> {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let fits = match s.split_once('.') {
        Some((a, b)) => digits(a) && digits(b),
        None => digits(s),
    };
    fits.then(|| Decimal::from_literal(s)).flatten()
}

/// Whether a word can only be a date: a year by itself is an amount as well.
fn is_day(word: &str, today: Date) -> bool {
    number(word).is_none() && span(word, today).is_some()
}

/// The first and the last day of `2026`, `2026-Q3`, `2026-07`, `2026-07-15`, `this-month`, `近30天` …
fn span(word: &str, today: Date) -> Option<(Date, Date)> {
    let (y, m) = (i64::from(today.year), i64::from(today.month));
    let year = |y| Some((Date::new(y, 1, 1)?, Date::new(y, 12, 31)?));
    let one = |d| Some((d, d));
    let week = |back| {
        let first = today.add_days(-today.weekday() - back)?;
        Some((first, first.add_days(6)?))
    };
    match word {
        "今天" | "today" => return one(today),
        "昨天" | "yesterday" => return one(today.add_days(-1)?),
        "本周" | "this-week" => return week(0),
        "上周" | "last-week" => return week(7),
        "本月" | "this-month" => return months(y, m, 1),
        "上月" | "last-month" => return months(y, m - 1, 1),
        "今年" | "this-year" => return year(y),
        "去年" | "last-year" => return year(y - 1),
        _ => {}
    }
    let short = |s: &str| (1..=4).contains(&s.len()).then(|| digits(s)).flatten();
    if let Some(rest) = word.strip_prefix('近') {
        if let Some(n) = rest.strip_suffix(['天', '日']) {
            let n = short(n).filter(|n| *n > 0)?;
            return Some((today.add_days(1 - n)?, today));
        }
        let n = rest
            .strip_suffix("个月")
            .or_else(|| rest.strip_suffix('月'))?;
        let n = short(n).filter(|n| *n > 0)?;
        return Some((months(y, m - n + 1, 1)?.0, today));
    }
    let two = |s: &str| (s.len() == 2).then(|| digits(s)).flatten();
    let mut parts = word.split('-');
    let y = parts.next().filter(|y| y.len() == 4).and_then(digits)?;
    match (parts.next(), parts.next(), parts.next()) {
        (None, ..) => (1900..=2100).contains(&y).then(|| year(y)).flatten(),
        (Some(q), None, _) if q.starts_with(['Q', 'q']) => {
            let q = q.get(1..).filter(|q| q.len() == 1).and_then(digits)?;
            (1..=4).contains(&q).then(|| months(y, q * 3 - 2, 3))?
        }
        (Some(m), None, _) => {
            let m = two(m).filter(|m| (1..=12).contains(m))?;
            months(y, m, 1)
        }
        (Some(m), Some(d), None) => one(Date::new(y, two(m)?, two(d)?)?),
        _ => None,
    }
}

fn digits(s: &str) -> Option<i64> {
    let all = s.bytes().all(|b| b.is_ascii_digit());
    (all && !s.is_empty()).then(|| s.parse().ok()).flatten()
}

/// `count` months from the `m`th of `y`, which may be before its first or after its last.
fn months(y: i64, m: i64, count: i64) -> Option<(Date, Date)> {
    let first = |m: i64| Date::new(y + (m - 1).div_euclid(12), (m - 1).rem_euclid(12) + 1, 1);
    Some((first(m)?, first(m + count)?.add_days(-1)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::ledger as load;

    const LEDGER: &str = r#"
2026-01-01 open Assets:Wallet
  name: "旧钱包"
2026-01-01 open Assets:Lent
2026-01-01 open Expenses:Meals
2026-01-01 open Expenses:Bus
2026-03-31 * "Noodle Bar" "supper for two"
  Expenses:Meals  88.00 CNY
  Assets:Wallet
2026-04-09 * "Metro" "card" #trip-north ^ride-1
  Expenses:Bus  20 CNY
  Assets:Wallet
2026-05-02 ! "Noodle Bar" "lunch" #team
  Expenses:Meals  15.004 CNY
  Assets:Lent  15 CNY
    person: "Ada"
  Assets:Wallet
2026-06-20 note Assets:Wallet "Noodle Bar"
"#;

    /// The months of what is found on 2026-05-20, a Wednesday.
    fn found(text: &str) -> String {
        let ledger = load(LEDGER);
        let names = Names::from([("Assets:Wallet".to_owned(), vec!["旧钱包".to_owned()])]);
        let search = Search::new(text, Date::new(2026, 5, 20).unwrap(), names);
        let kept = ledger.directives.iter().filter(|d| search.keeps(d));
        kept.filter(|d| matches!(d.kind, Kind::Transaction { .. }))
            .map(|d| d.date.month.to_string())
            .collect()
    }

    #[test]
    fn finds() {
        for (text, months) in [
            ("noodle", "35"),
            ("noodle -lunch", "3"),
            ("payee:metro", "4"),
            ("Note：LUNCH", "5"),
            ("account:Meals|Bus -#team", "34"),
            ("旧钱包 对方:ada", "5"),
            ("\"for two\"", "3"),
            ("payee:「noodle bar」", "35"),
            ("#trip|team", "45"),
            ("#trip ^ride", "4"),
            ("tag:team", "5"),
            ("!", "5"),
            ("-!", "34"),
            // 15.004 is 15 but for rounding; the 20th isn't in the ledger, 20 is
            ("15", "5"),
            ("20", "345"),
            (">20", "35"),
            ("<88", "45"),
            ("20~88", "345"),
            ("2026-04", "4"),
            ("2026-q1", "3"),
            ("2026-03 - 2026-04", "34"),
            ("2026-05 2026-04", "45"),
            ("2026-03..2026-04 bus", "4"),
            ("2026-03｜2026-05", "35"),
            ("2026~2026", "345"),
            ("2025 - 2025", ""),
            ("本月", "5"),
            ("上月|近1月", "45"),
            ("近3月", "345"),
            ("近19天", "5"),
            ("近18天", ""),
            ("this-week", ""),
            ("去年", ""),
            // not a day there is, so a text
            ("2026-02-30", ""),
            ("-", "345"),
            ("#", "345"),
            ("", "345"),
        ] {
            assert_eq!(found(text), months, "{text}");
        }
    }

    #[test]
    fn finds_transactions_alone() {
        let ledger = load(LEDGER);
        let today = Date::new(2026, 5, 20).unwrap();
        let count = |text| {
            let search = Search::new(text, today, Names::new());
            ledger.directives.iter().filter(|d| search.keeps(d)).count()
        };
        assert_eq!((count("wallet"), count(" ")), (3, ledger.directives.len()));
    }

    #[test]
    fn a_word_is_added_and_taken_away() {
        for text in [
            "",
            "noodle",
            "-\"for two\" payee:\"noodle bar\" #trip|team",
            "「a \"b\" c」",
        ] {
            let with = toggled(text, "!");
            assert_eq!(words(&with).last().unwrap(), "!");
            assert_eq!(words(&toggled(&with, "!")), words(text), "{text}");
        }
        assert_eq!(toggled("本月 ! >20", "!"), "本月 >20");
        assert_eq!(toggled(" a ", "account:B C"), "a account:\"B C\"");
    }

    #[test]
    fn spans() {
        let today = Date::new(2026, 1, 31).unwrap();
        for (word, first, last) in [
            ("本周", "2026-01-26", "2026-02-01"),
            ("上周", "2026-01-19", "2026-01-25"),
            ("上月", "2025-12-01", "2025-12-31"),
            ("近3个月", "2025-11-01", "2026-01-31"),
            ("2024-02", "2024-02-01", "2024-02-29"),
            ("2025-Q4", "2025-10-01", "2025-12-31"),
        ] {
            let (a, b) = span(word, today).unwrap();
            assert_eq!((&*a.to_string(), &*b.to_string()), (first, last), "{word}");
        }
        for word in [
            "2026-13", "2026-Q5", "近0天", "近", "2026-1", "1026", "2026-01-", "é",
        ] {
            assert_eq!(span(word, today), None, "{word}");
        }
    }
}
