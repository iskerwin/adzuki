//! What can be told from a document's text: the amounts and the days in it, and its words to look for.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use adzuki_core::Date;
use regex::{Captures, Regex};

/// Text to look words up in: small letters, no space beside a Chinese character (a recognized one often has it), one
/// elsewhere, and the full-width forms as the plain ones.
pub fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut space = false;
    for c in text.chars() {
        let c = match c {
            '\u{ff01}'..='\u{ff5e}' => char::from_u32(c as u32 - 0xfee0).unwrap_or(c),
            '\u{ffe5}' => '¥',
            '。' => '.',
            _ => c,
        };
        if c.is_whitespace() || c.is_control() {
            space = true;
            continue;
        }
        if std::mem::take(&mut space)
            && !wide(c)
            && out.chars().next_back().is_some_and(|b| !wide(b))
        {
            out.push(' ');
        }
        out.extend(c.to_lowercase());
    }
    out
}

fn wide(c: char) -> bool {
    matches!(c, '\u{2e80}'..='\u{9fff}' | '\u{ac00}'..='\u{d7a3}' | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{3fffd}')
}

/// The text around the first of `words`, when it has them all.
pub fn snippet(text: &str, words: &str) -> Option<String> {
    let text = plain(text);
    let words: Vec<String> = words.split_whitespace().map(plain).collect();
    let mut first = usize::MAX;
    for w in words.iter().filter(|w| !w.is_empty()) {
        first = first.min(text.find(w.as_str())?);
    }
    if first == usize::MAX {
        return None;
    }
    let from = text[..first]
        .char_indices()
        .rev()
        .nth(20)
        .map_or(0, |(i, _)| i);
    let to = text[first..]
        .char_indices()
        .nth(50)
        .map_or(text.len(), |(i, _)| first + i);
    let dots = |yes: bool| if yes { "…" } else { "" };
    Some(format!(
        "{}{}{}",
        dots(from > 0),
        text[from..to].trim(),
        dots(to < text.len())
    ))
}

#[derive(Clone, Debug, Default)]
pub struct Facts {
    /// Each amount as [`amount_key`] writes it, and whether it is told to be the total.
    pub amounts: BTreeMap<String, bool>,
    pub days: BTreeSet<Date>,
    /// [`plain`] text.
    pub words: String,
}

/// A number's digits, without a sign or what adds nothing: `12.50` and `12.5` are one.
pub(crate) fn amount_key(number: &str) -> String {
    let n = number.trim_start_matches('-');
    let n = if n.contains('.') {
        n.trim_end_matches('0').trim_end_matches('.')
    } else {
        n
    };
    let n = n.trim_start_matches('0');
    if n.is_empty() || n.starts_with('.') {
        format!("0{n}")
    } else {
        n.to_owned()
    }
}

fn re(s: &str) -> Regex {
    Regex::new(s).expect("a good expression")
}

const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];

static YEAR_FIRST: LazyLock<Regex> =
    LazyLock::new(|| re(r"\b(20\d\d) ?(?:[-/.]|年) ?(\d{1,2}) ?(?:[-/.]|月) ?(\d{1,2})(?:日|\b)"));
static YEAR_LAST: LazyLock<Regex> =
    LazyLock::new(|| re(r"\b(\d{1,2})[-/.](\d{1,2})[-/.](20\d\d)\b"));
static DAY_MONTH: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"\b(\d{1,2})(?:st|nd|rd|th)?[ -](jan|feb|mar|apr|may|jun|jul|aug|sep|oct|nov|dec)[a-z]*\.?,?[ -](20\d\d)\b",
    )
});
static MONTH_DAY: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"\b(jan|feb|mar|apr|may|jun|jul|aug|sep|oct|nov|dec)[a-z]*\.? (\d{1,2})(?:st|nd|rd|th)?,? (20\d\d)\b",
    )
});
static TOGETHER: LazyLock<Regex> =
    LazyLock::new(|| re(r"\b(20\d\d)(0[1-9]|1[0-2])([0-2]\d|3[01])\b"));
/// A number with cents or thousands apart, or a whole one beside its currency.
static AMOUNT: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?:(?P<sign>[¥$€£]|\b(?:rmb|cny|usd|eur|gbp|hkd|jpy)) ?)?(?P<n>\d[\d.,]*\d|\d)(?: ?(?P<after>元|圆|%|usd\b|cny\b|rmb\b|eur\b|gbp\b|hkd\b|jpy\b))?",
    )
});
static TOTAL: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"total|amount due|balance due|amount paid|you paid|grand|合计|总计|总额|实付|应付|实收|支付金额|付款金额|交易金额|小写",
    )
});

/// The number written as `n`, with whichever of `.` and `,` is its decimal mark.
fn number(n: &str) -> Option<(String, bool)> {
    let last = n.rfind(['.', ',']);
    let Some(i) = last else {
        return Some((n.to_owned(), false));
    };
    let (whole, cents) = (&n[..i], &n[i + 1..]);
    let mark = n[i..].chars().next()?;
    let other = if mark == '.' { ',' } else { '.' };
    let grouped = |s: &str, by: char| {
        let mut parts = s.split(by);
        let first = parts.next().unwrap_or("");
        (1..=3).contains(&first.len()) && parts.all(|p| p.len() == 3)
    };
    // `1,234` or `1.234.567`: no cents
    if cents.len() == 3 && grouped(n, mark) && !(mark == '.' && whole.len() > 3) {
        return Some((n.replace(mark, ""), true));
    }
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if !(1..=2).contains(&cents.len()) || !(digits(whole) || grouped(whole, other)) {
        return None;
    }
    Some((format!("{}.{cents}", whole.replace(other, "")), true))
}

impl Facts {
    pub fn new(text: &str) -> Self {
        let mut out = Self {
            words: plain(text),
            ..Self::default()
        };
        for l in text.lines() {
            let mut l = plain(l);
            out.take_days(&mut l);
            let total = TOTAL.is_match(&l);
            for c in AMOUNT.captures_iter(&l) {
                let after = c.name("after").map_or("", |m| m.as_str());
                let whole = c.get(0).expect("the match");
                // part of a longer word or number: an order's, a phone's, a time
                let before = l[..whole.start()].chars().next_back();
                let next = l[whole.end()..].chars().next();
                let joined = |c: Option<char>| {
                    c.is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '#' | '_'))
                };
                if after == "%" || joined(before) || joined(next) || next == Some(':') {
                    continue;
                }
                let Some((n, marked)) = number(&c["n"]) else {
                    continue;
                };
                let told = c.name("sign").is_some() || !after.is_empty();
                // a time's minutes
                if !told && before == Some(':') && l[..whole.start()].ends_with(':') && !marked {
                    continue;
                }
                if marked || told || (total && n.len() < 8) {
                    let key = amount_key(&n);
                    if key != "0" {
                        *out.amounts.entry(key).or_default() |= total;
                    }
                }
            }
        }
        out
    }

    /// Notes the days in `line` and blanks them, or `2026.12` would be an amount.
    fn take_days(&mut self, line: &mut String) {
        let month = |s: &str| {
            MONTHS
                .iter()
                .zip(1_i64..)
                .find(|(m, _)| **m == s)
                .map_or(0, |(_, n)| n)
        };
        let n = |c: &Captures, i: usize| c[i].parse::<i64>().unwrap_or(0);
        type Order<'a> = &'a dyn Fn(&Captures) -> Vec<(i64, i64, i64)>;
        let ways: [(&Regex, Order); 5] = [
            (&YEAR_FIRST, &|c| vec![(n(c, 1), n(c, 2), n(c, 3))]),
            // which of the two is the month can't be told
            (&YEAR_LAST, &|c| {
                vec![(n(c, 3), n(c, 1), n(c, 2)), (n(c, 3), n(c, 2), n(c, 1))]
            }),
            (&DAY_MONTH, &|c| vec![(n(c, 3), month(&c[2]), n(c, 1))]),
            (&MONTH_DAY, &|c| vec![(n(c, 3), month(&c[1]), n(c, 2))]),
            (&TOGETHER, &|c| vec![(n(c, 1), n(c, 2), n(c, 3))]),
        ];
        for (re, order) in ways {
            let mut days = Vec::new();
            let left = re.replace_all(line, |c: &Captures| {
                let before = days.len();
                for (y, m, d) in order(c) {
                    days.extend(Date::new(y, m, d));
                }
                if days.len() == before {
                    c[0].to_owned()
                } else {
                    " | ".to_owned()
                }
            });
            *line = left.into_owned();
            self.days.extend(days);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(text: &str) -> (String, String) {
        let f = Facts::new(text);
        let a: Vec<String> = (f.amounts.iter())
            .map(|(n, total)| format!("{n}{}", if *total { "!" } else { "" }))
            .collect();
        let d: Vec<String> = f.days.iter().map(ToString::to_string).collect();
        (a.join(" "), d.join(" "))
    }

    #[test]
    fn amounts_and_days() {
        for (text, amounts, days) in [
            ("Total: $1,234.50", "1234.5!", ""),
            ("合 计 : ￥ 32.00", "32!", ""),
            ("实付 45 元", "45!", ""),
            ("2 x 3.50   7.00", "3.5 7", ""),
            ("Summe 1.234,56 EUR", "1234.56", ""),
            ("VAT 13.00% 4.16", "4.16", ""),
            ("Order 20261223001 at 12:30", "", ""),
            ("2026.12.23 18:05", "", "2026-12-23"),
            ("开票日期 : 2026 年 12 月 05 日", "", "2026-12-05"),
            ("December 5, 2026", "", "2026-12-05"),
            ("5 Dec 2026 9.99", "9.99", "2026-12-05"),
            ("12/05/2026", "", "2026-05-12 2026-12-05"),
            ("20261223", "", "2026-12-23"),
            ("tel 400-820-8820, v1.2.3", "", ""),
        ] {
            assert_eq!(told(text), (amounts.to_owned(), days.to_owned()), "{text}");
        }
    }

    #[test]
    fn words_are_found_as_recognized() {
        assert_eq!(plain("小 面 馆  ABC  Shop"), "小面馆abc shop");
        let text = format!(
            "{} 小 面 馆 牛肉面 32.00 {}",
            "a ".repeat(40),
            "b ".repeat(40)
        );
        let s = snippet(&text, "牛肉面 小面馆").unwrap();
        assert!(
            s.contains("小面馆牛肉面32.00") && s.starts_with('…') && s.ends_with('…'),
            "{s}"
        );
        assert!(snippet(&text, "小面馆 茶").is_none() && snippet(&text, " ").is_none());
    }
}
