//! `adzuki price`: prices from the sources a ledger's `commodity` directives name in their `price` metadata, as
//! bean-price 2.1.0 fetches them (`--update`), printed as it prints them, or merged into a prices file.

pub mod fetch;
pub mod jobs;
pub mod sources;
pub mod spec;

use std::borrow::Borrow;
use std::collections::HashSet;

use adzuki_core::data::{Directive, Kind};
use adzuki_core::display::DisplayPrecision;
use adzuki_core::{Date, Decimal};

pub use fetch::{Cache, Price, Settings, fetch};
pub use jobs::{Job, Options, Rate, jobs, jobs_at};

/// bean-price's order (by commodity, then with `update` by date, the sorts stable), without a price the ledger
/// already has for that day and commodity unless `clobber`.
pub fn arrange(
    mut prices: Vec<Price>,
    entries: &[impl Borrow<Directive>],
    clobber: bool,
    update: bool,
) -> Vec<Price> {
    prices.sort_by(|a, b| a.base.cmp(&b.base));
    if update {
        prices.sort_by_key(|p| p.date);
    }
    if !clobber {
        let have: HashSet<(Date, &str)> = entries
            .iter()
            .map(Borrow::borrow)
            .filter_map(|d: &Directive| match &d.kind {
                Kind::Price { currency, .. } => Some((d.date, currency.as_str())),
                _ => None,
            })
            .collect();
        prices.retain(|p| !have.contains(&(p.date, p.base.as_str())));
    }
    prices
}

/// The `price` directive as Beancount's printer writes it, the number at the ledger's largest precision for its
/// currency.
pub fn render(p: &Price, display: &DisplayPrecision) -> String {
    format!(
        "{} price {:<22} {:>22}\n",
        p.date,
        p.base,
        format!("{} {}", shown(p, display).to_fixed(), p.quote)
    )
}

/// The number as the printer shows it: rounded half even to the ledger's largest precision for its currency.
fn shown(p: &Price, display: &DisplayPrecision) -> Decimal {
    match display.max(&p.quote) {
        Some(places) => p
            .number
            .quantize(Decimal::new(false, 1, -places))
            .unwrap_or(p.number),
        None => p.number,
    }
}

/// One line of a prices file: its day, commodity, and where its number ends (a column, in characters) with how
/// many decimals it has.
fn price_line(line: &str) -> Option<(Date, &str, usize, usize)> {
    let mut words = line.split_whitespace();
    let date = words.next()?;
    if words.next()? != "price" {
        return None;
    }
    let commodity = words.next()?;
    let number = words.next()?;
    words.next()?;
    let (y, m, d) = adzuki_syntax_date(date)?;
    let end = line.find(number)? + number.len();
    let places = number.split_once('.').map_or(0, |(_, f)| f.len());
    Some((
        Date::new(y, m, d)?,
        commodity,
        line[..end].chars().count(),
        places,
    ))
}

fn adzuki_syntax_date(s: &str) -> Option<(i64, i64, i64)> {
    let mut p = s.split('-');
    let out = (
        p.next()?.parse().ok()?,
        p.next()?.parse().ok()?,
        p.next()?.parse().ok()?,
    );
    p.next().is_none().then_some(out)
}

/// `n` rounded half up (away from zero on a tie) to `places` decimals, as fixed-point text.
fn round_half_up(n: Decimal, places: usize) -> String {
    let text = n.to_fixed();
    let (neg, digits) = text
        .strip_prefix('-')
        .map_or((false, text.as_str()), |t| (true, t));
    let (int, frac) = digits.split_once('.').unwrap_or((digits, ""));
    if frac.len() <= places {
        let pad = "0".repeat(places - frac.len());
        let sep = if places > 0 { "." } else { "" };
        return format!("{}{int}{sep}{frac}{pad}", if neg { "-" } else { "" });
    }
    let mut kept: Vec<u8> = int.bytes().chain(frac[..places].bytes()).collect();
    if frac.as_bytes()[places] >= b'5' {
        let mut i = kept.len();
        loop {
            if i == 0 {
                kept.insert(0, b'1');
                break;
            }
            i -= 1;
            if kept[i] == b'9' {
                kept[i] = b'0';
            } else {
                kept[i] += 1;
                break;
            }
        }
    }
    let split = kept.len() - places;
    let (i, f) = kept.split_at(split);
    let (i, f) = (String::from_utf8_lossy(i), String::from_utf8_lossy(f));
    let sign = if neg && kept.iter().any(|&b| b != b'0') {
        "-"
    } else {
        ""
    };
    if places == 0 {
        format!("{sign}{i}")
    } else {
        format!("{sign}{i}.{f}")
    }
}

/// How `--write` writes a new line's number. Unset parts follow the file: the decimals of the commodity's last line
/// there (else the printer's), the column of the file's last price line.
#[derive(Clone, Debug, Default)]
pub struct Style {
    /// Decimals, rounded half up.
    pub places: Option<usize>,
    /// Decimals instead for a number whose absolute value is below the limit.
    pub places_below: Option<(Decimal, usize)>,
    /// The column (in characters, from 1) where the number ends.
    pub column: Option<usize>,
}

impl Style {
    fn places(&self, n: Decimal) -> Option<usize> {
        if let Some((limit, places)) = self.places_below
            && n.abs().cmp_value(limit).is_lt()
        {
            return Some(places);
        }
        self.places
    }
}

/// `text` (a prices file) with `prices` added: a day and commodity the file already has is skipped; each new line
/// goes after the last line that sorts before it by day and then commodity, so a sorted file stays sorted, and no
/// other byte changes. Each number starts as the printer shows it, and `style` rounds that. A file with no price lines and no `style` gets the printer's lines. Returns the new text and
/// the lines added.
pub fn merge(
    text: &str,
    prices: &[Price],
    display: &DisplayPrecision,
    style: &Style,
) -> (String, Vec<String>) {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let parsed: Vec<Option<(Date, &str, usize, usize)>> =
        lines.iter().map(|l| price_line(l)).collect();
    let mut have: HashSet<(Date, String)> = parsed
        .iter()
        .flatten()
        .map(|(d, c, _, _)| (*d, (*c).to_owned()))
        .collect();
    let column = style
        .column
        .or_else(|| parsed.iter().flatten().last().map(|(_, _, end, _)| *end));
    let mut inserts: Vec<(usize, String)> = Vec::new();
    let mut added = Vec::new();
    let mut sorted: Vec<&Price> = prices.iter().collect();
    sorted.sort_by(|a, b| (a.date, &a.base).cmp(&(b.date, &b.base)));
    for p in sorted {
        if !have.insert((p.date, p.base.clone())) {
            continue;
        }
        // the rule applies to the printed number, as when the printer's output is merged
        let number = shown(p, display);
        let places = style.places(number).or_else(|| {
            parsed
                .iter()
                .flatten()
                .rfind(|(_, c, _, _)| *c == p.base)
                .map(|(_, _, _, n)| *n)
        });
        let line = match (column, places) {
            (Some(col), places) => {
                let number = match places {
                    Some(n) => round_half_up(number, n),
                    None => number.to_fixed(),
                };
                let left = format!("{} price {}", p.date, p.base);
                let pad = col
                    .saturating_sub(left.chars().count() + number.chars().count())
                    .max(1);
                format!("{left}{}{number} {}\n", " ".repeat(pad), p.quote)
            }
            (None, _) => render(p, display),
        };
        // after the last line that sorts before it
        let at = parsed
            .iter()
            .enumerate()
            .rfind(|(_, l)| l.is_some_and(|(d, c, _, _)| (d, c) < (p.date, p.base.as_str())))
            .map(|(i, _)| i + 1)
            .unwrap_or_else(|| {
                parsed
                    .iter()
                    .position(Option::is_some)
                    .unwrap_or(lines.len())
            });
        added.push(line.trim_end().to_owned());
        inserts.push((at, line));
    }
    let mut out =
        String::with_capacity(text.len() + inserts.iter().map(|(_, l)| l.len()).sum::<usize>());
    let mut next = inserts.iter().peekable();
    for (i, l) in lines.iter().enumerate() {
        while let Some((_, new)) = next.next_if(|(at, _)| *at == i) {
            out.push_str(new);
        }
        out.push_str(l);
        if i + 1 == lines.len() && !l.ends_with('\n') && next.peek().is_some() {
            out.push('\n');
        }
    }
    for (_, new) in next {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(new);
    }
    (out, added)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn price(date: &str, base: &str, number: &str, quote: &str) -> Price {
        let (y, m, d) = adzuki_syntax_date(date).unwrap();
        Price {
            date: Date::new(y, m, d).unwrap(),
            base: base.into(),
            number: Decimal::from_literal(number).unwrap(),
            quote: quote.into(),
        }
    }

    #[test]
    fn rounding_half_up() {
        let r = |n: &str, p| round_half_up(Decimal::from_python_str(n).unwrap(), p);
        assert_eq!(r("0.91325", 4), "0.9133");
        assert_eq!(r("185.645", 2), "185.65");
        assert_eq!(r("9.99995", 4), "10.0000");
        assert_eq!(r("2", 2), "2.00");
        assert_eq!(r("-0.004", 2), "0.00");
    }

    #[test]
    fn merging_keeps_the_file_and_its_style() {
        let file = "; prices\n\n2024-01-02 price KITE                                    10.50 USD\n2024-01-02 price ZEN                                    0.1234 CNY\n2024-01-04 price KITE                                    11.00 USD\n";
        let new = [
            price("2024-01-03", "KITE", "10.7549", "USD"),
            price("2024-01-03", "ZEN", "0.123456", "CNY"),
            price("2024-01-04", "KITE", "12", "USD"),
            price("2024-01-05", "NEW", "3.14159", "USD"),
        ];
        let (out, added) = merge(file, &new, &DisplayPrecision::default(), &Style::default());
        assert_eq!(
            out,
            "; prices\n\n2024-01-02 price KITE                                    10.50 USD\n2024-01-02 price ZEN                                    0.1234 CNY\n2024-01-03 price KITE                                    10.75 USD\n2024-01-03 price ZEN                                    0.1235 CNY\n2024-01-04 price KITE                                    11.00 USD\n2024-01-05 price NEW                                   3.14159 USD\n"
        );
        assert_eq!(added.len(), 3, "the day KITE already has is skipped");
        // every byte of the file is still there, in order
        let mut rest = out.as_str();
        for l in file.split_inclusive('\n') {
            let i = rest.find(l).expect(l);
            rest = &rest[i + l.len()..];
        }
    }

    #[test]
    fn a_rule_by_size_and_a_column() {
        let style = Style {
            places: Some(2),
            places_below: Some((Decimal::from_literal("10").unwrap(), 4)),
            column: Some(40),
        };
        let new = [
            price("2024-01-03", "KITE", "10.755", "USD"),
            price("2024-01-03", "ZEN", "9.99996", "CNY"),
        ];
        let (out, _) = merge("", &new, &DisplayPrecision::default(), &style);
        assert_eq!(
            out,
            "2024-01-03 price KITE              10.76 USD\n2024-01-03 price ZEN             10.0000 CNY\n"
        );
        assert!(
            out.lines()
                .all(|l| l.find(" USD").or(l.find(" CNY")) == Some(40))
        );
    }

    #[test]
    fn the_rule_rounds_the_printed_number() {
        let style = Style {
            places: Some(2),
            places_below: Some((Decimal::from_literal("10").unwrap(), 4)),
            column: Some(40),
        };
        let display = |places: i32| {
            let mut d = DisplayPrecision::default();
            d.update(Decimal::new(false, 1, -places), "CNY");
            d
        };
        let merged = |n: &str, places| {
            let (_, added) = merge(
                "",
                &[price("2024-01-03", "ZEN", n, "CNY")],
                &display(places),
                &style,
            );
            added[0].split_whitespace().nth(3).unwrap().to_owned()
        };
        // printed as 9.88, then given four decimals
        assert_eq!(merged("9.8765", 2), "9.8800");
        // printed as 10.0000, so not below 10
        assert_eq!(merged("9.99996", 4), "10.00");
    }
}
