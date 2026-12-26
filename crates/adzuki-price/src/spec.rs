//! A commodity's `price` metadata, as bean-price reads it: `QUOTE:source/TICKER,source/^TICKER QUOTE2:…`. Quote
//! currencies are separated by spaces or `;`, fallback sources by `,`, and `^` inverts the rate.

use std::sync::LazyLock;

use regex::Regex;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Source {
    /// The source's name, as `yahoo`.
    pub module: String,
    pub symbol: String,
    pub invert: bool,
}

/// Beancount's `CURRENCY_RE`.
const CURRENCY: &str =
    r"[A-Z][A-Z0-9'._\-]*[A-Z0-9]?\b|/[A-Z0-9'._\-]*[A-Z](?:[A-Z0-9'._\-]*[A-Z0-9])?";

static QUOTE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!("^({CURRENCY}):(.*)$")).unwrap());
static SOURCE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^([a-zA-Z]+[a-zA-Z0-9._]+)/(\^?)([a-zA-Z0-9:=_\-.()]+)$").unwrap()
});

/// Each quote currency (in the order first named) with its sources, in order; an error names the part bean-price
/// would reject.
pub fn parse(spec: &str) -> Result<Vec<(String, Vec<Source>)>, String> {
    let mut out: Vec<(String, Vec<Source>)> = Vec::new();
    for part in spec.split([' ', ';']) {
        let m = QUOTE
            .captures(part)
            .ok_or_else(|| format!("Invalid source map pattern: \"{part}\""))?;
        let sources = m[2]
            .split(',')
            .map(|s| {
                let m = SOURCE
                    .captures(s)
                    .ok_or_else(|| format!("Invalid source name: \"{s}\""))?;
                Ok(Source {
                    module: m[1].to_owned(),
                    symbol: m[3].to_owned(),
                    invert: !m[2].is_empty(),
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        match out.iter_mut().find(|(q, _)| *q == m[1]) {
            Some((_, list)) => list.extend(sources),
            None => out.push((m[1].to_owned(), sources)),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn src(module: &str, symbol: &str, invert: bool) -> Source {
        Source {
            module: module.into(),
            symbol: symbol.into(),
            invert,
        }
    }

    #[test]
    fn quotes_fallbacks_and_inversion() {
        assert_eq!(
            parse("USD:yahoo/KITE,coinbase/^KITE-USD CNY:yahoo/KITECNY=X").unwrap(),
            [
                (
                    "USD".to_owned(),
                    vec![
                        src("yahoo", "KITE", false),
                        src("coinbase", "KITE-USD", true)
                    ]
                ),
                ("CNY".to_owned(), vec![src("yahoo", "KITECNY=X", false)]),
            ]
        );
        assert_eq!(parse("USD:yahoo/A;USD:yahoo/B").unwrap()[0].1.len(), 2);
        assert!(
            parse("USD:yahoo/A  CNY:yahoo/B").is_err(),
            "an empty part between two spaces"
        );
        assert!(parse("usd:yahoo/A").is_err());
        assert!(parse("USD:/A").is_err());
        assert!(
            parse("USD.:yahoo/A").is_err(),
            "a currency ending in `.` has no word boundary before `:`"
        );
    }
}
