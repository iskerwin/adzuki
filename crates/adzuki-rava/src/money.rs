//! Numbers as the pages show them: decimals throughout, rounded only here, half even, to their currency's digits.

use std::cell::Cell;
use std::collections::HashMap;

use adzuki_core::Decimal;
use adzuki_core::data::{Kind, MetaValue};
use adzuki_core::pystr::numeric_as_ascii;
use adzuki_engine::Parsed;

/// How many fractional digits each currency is shown with, as Fava decides it: its commodity's `precision`, else the
/// digits its amounts are written with most often, else 2; at most 14.
pub struct Precisions(HashMap<String, i32>);

impl Precisions {
    pub fn new(ledger: &Parsed) -> Self {
        let mut all: HashMap<String, i32> = ledger
            .display
            .currencies()
            .into_iter()
            .filter_map(|c| Some((c.to_owned(), ledger.display.most_common(c)?)))
            .collect();
        for d in &ledger.directives {
            if let Kind::Commodity { currency } = &d.kind
                && let Some(p) = d.meta.get("precision").and_then(integer)
            {
                all.insert(currency.clone(), p);
            }
        }
        Self(all)
    }

    /// How many digits an amount has after the point.
    pub fn places(&self, currency: &str) -> i32 {
        self.0.get(currency).copied().unwrap_or(2).clamp(0, 14)
    }

    /// `1,234.50`; a number that rounds to zero has no sign.
    pub fn show(&self, n: Decimal, currency: &str) -> String {
        let digits = self.places(currency);
        let unit = Decimal::new(false, 1, -digits);
        // past 28 digits a number is shown as it is, not rounded
        let n = n.quantize(unit).unwrap_or(n);
        let n = if n.is_zero() { n.abs() } else { n };
        group(&n.to_fixed())
    }
}

/// A number with all its digits, as it is written.
pub fn exact(n: Decimal) -> String {
    group(&n.to_fixed())
}

/// A number without a currency: with all its digits, or rounded to eight after the point.
pub fn brief(n: Decimal) -> String {
    const MOST: i32 = 8;
    let long = -n.exponent() > MOST && n.abs() >= Decimal::new(false, 1, -4);
    let n = match n.quantize(Decimal::new(false, 1, -MOST)) {
        Ok(r) if long => r,
        _ => n,
    };
    group(&n.to_fixed())
}

/// Python's `int()` of a metadata value.
fn integer(v: &MetaValue) -> Option<i32> {
    match v {
        MetaValue::Str(s) => numeric_as_ascii(s)?.parse().ok(),
        MetaValue::Number(n) => n.to_fixed().split('.').next()?.parse().ok(),
        _ => None,
    }
}

thread_local! {
    static VEILED: Cell<bool> = const { Cell::new(false) };
}

/// While it lives, the numbers this thread writes for a page are dots: the pages of someone who chose to hide them.
/// What a page doesn't write with the functions here it has to ask [`veiled`] about; `oracle/veil_diff.py` finds what
/// was forgotten.
pub struct Veil(());

impl Veil {
    pub fn new(on: bool) -> Self {
        VEILED.set(on);
        Self(())
    }
}

impl Drop for Veil {
    fn drop(&mut self) {
        VEILED.set(false);
    }
}

pub fn veiled() -> bool {
    VEILED.get()
}

pub const DOTS: &str = "\u{2022}\u{2022}\u{2022}\u{2022}";

/// A page without the numbers its scripts read.
pub fn without_figures(html: &str) -> String {
    const NAMES: [&str; 7] = [
        "data-n",
        "data-budget",
        "data-spent",
        "data-left",
        "data-limit",
        "data-now",
        "data-owed",
    ];
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    // a quote in a text or a value is written `&#34;`, so these are attributes
    while let Some(at) = rest.find("=\"") {
        let (before, after) = rest.split_at(at + 2);
        out.push_str(before);
        let name = before[..at].rsplit([' ', '\n']).next().unwrap_or("");
        let end = after.find('"').unwrap_or(after.len());
        if !NAMES.contains(&name) {
            out.push_str(&after[..end]);
        }
        rest = &after[end..];
        // the closing quote, which may be followed by `="` only in a text
        if let Some(r) = rest.strip_prefix('"') {
            out.push('"');
            rest = r;
        }
    }
    out + rest
}

/// Thousands separated by commas.
fn group(s: &str) -> String {
    if veiled() {
        return DOTS.to_owned();
    }
    let (sign, s) = s.strip_prefix('-').map_or(("", s), |s| ("\u{2212}", s));
    let (whole, part) = s.find('.').map_or((s, ""), |i| s.split_at(i));
    let mut out = String::from(sign);
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out + part
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_veiled_page_has_no_figures() {
        let page = r#"<td data-n="12.50" class="n">x</td><p title="a=&#34;">data-n=5</p><i data-now="3" data-name="n">"#;
        let want = r#"<td data-n="" class="n">x</td><p title="a=&#34;">data-n=5</p><i data-now="" data-name="n">"#;
        assert_eq!(without_figures(page), want);
        let n = Decimal::from_python_str("5").unwrap();
        {
            let _veil = Veil::new(true);
            assert_eq!(exact(n), DOTS);
        }
        assert_eq!(exact(n), "5");
    }

    #[test]
    fn rounded_half_even_and_grouped() {
        let p = Precisions(HashMap::from([("JPY".to_owned(), 0)]));
        for (s, currency, want) in [
            ("1234567.125", "USD", "1,234,567.12"),
            ("-1234.135", "USD", "\u{2212}1,234.14"),
            ("-0.001", "USD", "0.00"),
            ("999", "USD", "999.00"),
            ("1000.5", "JPY", "1,000"),
        ] {
            let n = Decimal::from_python_str(s).unwrap();
            assert_eq!(p.show(n, currency), want, "{s}");
        }
    }
}
