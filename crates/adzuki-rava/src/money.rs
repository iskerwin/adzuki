//! Numbers as the pages show them: decimals throughout, rounded only here, half even, to their currency's digits.

use std::cell::Cell;

use adzuki_core::Decimal;

use crate::book::Book;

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

/// A number as it is read, or dots.
fn group(s: &str) -> String {
    if veiled() {
        return DOTS.to_owned();
    }
    adzuki_view::money::group(s)
}

/// An amount rounded to its currency's digits, or dots.
pub fn show(book: &Book, n: Decimal, currency: &str) -> String {
    if veiled() {
        return DOTS.to_owned();
    }
    book.precisions.show(n, currency)
}

/// An amount as it is read, or dots; `signed`, one that came in has a plus.
pub fn text(a: &adzuki_view::Amount, signed: bool) -> String {
    match (veiled(), signed) {
        (true, _) => DOTS.to_owned(),
        (_, true) => a.signed(),
        _ => a.text(),
    }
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
}
