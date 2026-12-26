//! Entries written back as ledger text, as Beancount's printer writes them (`printer.print_entries`): what PRINT
//! shows. Numbers are written as they are, in fixed point (with thousands commas when `option "render_commas"` is
//! set); postings line up on their currencies; metadata follows each entry, without `filename`, `lineno` and the
//! internal keys.

use adzuki_core::Decimal;
use adzuki_core::data::{
    Amount, CostSpec, CustomType, Directive, Kind, Maybe, Meta, MetaValue, Posting, PostingCost,
};

/// The entries one after another, a blank line before each transaction and commodity and wherever the kind of
/// entry changes.
pub fn entries<'a>(entries: impl IntoIterator<Item = &'a Directive>, commas: bool) -> String {
    entries_with(entries, commas, false)
}

/// `exact`: an empty payee is written too, which Beancount's printer leaves out.
fn entries_with<'a>(
    entries: impl IntoIterator<Item = &'a Directive>,
    commas: bool,
    exact: bool,
) -> String {
    let mut out = String::new();
    let mut entries = entries.into_iter().peekable();
    let mut previous = entries.peek().map(|d| d.type_name());
    for d in entries {
        let kind = d.type_name();
        if matches!(kind, "Transaction" | "Commodity") || previous != Some(kind) {
            out.push('\n');
            previous = Some(kind);
        }
        out.push_str(&entry_with(d, commas, exact));
    }
    out
}

/// The entries as a ledger that reads back as them: Beancount's printer leaves the quotes and backslashes in the text of
/// notes, events, queries, custom entries, documents and lots as they are, which ends the text early.
pub fn ledger<'a>(all: impl IntoIterator<Item = &'a Directive>) -> String {
    let all: Vec<Directive> = all.into_iter().map(quoted).collect();
    entries_with(&all, false, true)
}

fn quoted(d: &Directive) -> Directive {
    let mut d = d.clone();
    let fix = |s: &mut String| {
        if s.contains(['"', '\\']) {
            *s = escape(s);
        }
    };
    match &mut d.kind {
        Kind::Note { comment, .. } => fix(comment),
        Kind::Document { filename, .. } => fix(filename),
        Kind::Event { kind, description } => [kind, description].into_iter().for_each(fix),
        Kind::Query { name, query_string } => [name, query_string].into_iter().for_each(fix),
        Kind::Custom { kind, values } => {
            fix(kind);
            for (v, _) in values.iter_mut().flatten() {
                if let MetaValue::Str(s) = v {
                    fix(s);
                }
            }
        }
        Kind::Transaction { postings, .. } => {
            for p in postings {
                match &mut p.cost {
                    Some(PostingCost::Cost(c)) => c.label.iter_mut().for_each(fix),
                    Some(PostingCost::Spec(c)) => c.label.iter_mut().for_each(fix),
                    None => {}
                }
            }
        }
        _ => {}
    }
    d
}

/// One entry, ending with a newline.
pub fn entry(d: &Directive, commas: bool) -> String {
    entry_with(d, commas, false)
}

fn entry_with(d: &Directive, commas: bool, exact: bool) -> String {
    let n = |x: Decimal| number(x, commas);
    let amount = |a: &Amount| amount_text(a, &n);
    let date = d.date;
    let mut out = match &d.kind {
        Kind::Transaction {
            flag,
            payee,
            narration,
            tags,
            links,
            postings,
        } => {
            return transaction(
                d,
                *flag,
                payee.as_deref(),
                narration,
                tags,
                links,
                postings,
                commas,
                exact,
            );
        }
        Kind::Balance {
            account,
            amount: a,
            tolerance,
            diff_amount,
        } => {
            let currency = text(&a.currency);
            let number = match &a.number {
                Maybe::Some(x) => n(*x),
                Maybe::Missing => String::new(),
            };
            let tolerance = tolerance.map_or_else(String::new, |t| format!("~ {} ", n(t)));
            let comment = diff_amount.as_ref().map_or_else(String::new, |a| {
                format!("   ; Diff: {}", amount_text(a, &plain))
            });
            format!(
                "{date} balance {} {number} {tolerance}{currency}{comment}\n",
                ljust(account, 47)
            )
        }
        Kind::Note {
            account,
            comment,
            tags,
            links,
        } => format!(
            "{date} note {account} \"{comment}\"{}\n",
            tags_links(tags, links)
        ),
        Kind::Document {
            account,
            filename,
            tags,
            links,
        } => format!(
            "{date} document {account} \"{filename}\"{}\n",
            tags_links(tags, links)
        ),
        Kind::Pad {
            account,
            source_account,
        } => format!("{date} pad {account} {source_account}\n"),
        Kind::Open {
            account,
            currencies,
            booking,
        } => {
            let line = format!(
                "{date} open {} {} {}",
                ljust(account, 47),
                currencies.as_deref().unwrap_or_default().join(","),
                booking.map_or_else(String::new, |b| format!("\"{}\"", b.name()))
            );
            format!("{}\n", line.trim_end())
        }
        Kind::Close { account } => format!("{date} close {account}\n"),
        Kind::Commodity { currency } => format!("{date} commodity {currency}\n"),
        Kind::Price {
            currency,
            amount: a,
        } => {
            format!(
                "{date} price {} {}\n",
                ljust(currency, 22),
                rjust(&amount(a), 22)
            )
        }
        Kind::Event { kind, description } => format!("{date} event \"{kind}\" \"{description}\"\n"),
        Kind::Query { name, query_string } => {
            format!("{date} query \"{name}\" \"{query_string}\"\n")
        }
        Kind::Custom { kind, values } => {
            let values: Vec<String> = values
                .iter()
                .flatten()
                .map(|(v, ty)| match (v, ty) {
                    (MetaValue::Str(s) | MetaValue::Account(s), CustomType::Account) => s.clone(),
                    (MetaValue::Str(s) | MetaValue::Account(s), _) => format!("\"{s}\""),
                    (MetaValue::Amount(a), _) => amount_text(a, &plain),
                    (v, _) => meta_value(v).unwrap_or_default(),
                })
                .collect();
            format!("{date} custom \"{kind}\" {}\n", values.join(" "))
        }
    };
    metadata(&d.meta, "  ", &mut out);
    out
}

#[allow(clippy::too_many_arguments)]
fn transaction(
    d: &Directive,
    flag: char,
    payee: Option<&str>,
    narration: &str,
    tags: &std::collections::BTreeSet<String>,
    links: &std::collections::BTreeSet<String>,
    postings: &[Posting],
    commas: bool,
    exact: bool,
) -> String {
    let n = |x: Decimal| number(x, commas);
    let mut words = Vec::new();
    let payee = payee.filter(|p| exact || !p.is_empty());
    if let Some(p) = payee {
        words.push(format!("\"{}\"", escape(p)));
    }
    if !narration.is_empty() {
        words.push(format!("\"{}\"", escape(narration)));
    } else if payee.is_some() {
        words.push("\"\"".to_owned());
    }
    words.extend(tags.iter().map(|t| format!("#{t}")));
    words.extend(links.iter().map(|l| format!("^{l}")));
    let mut out = format!("{} {flag} {}\n", d.date, words.join(" "));
    metadata(&d.meta, "  ", &mut out);

    let accounts: Vec<String> = postings
        .iter()
        .map(|p| match p.flag {
            Some(f) => format!("{f} {}", p.account),
            None => p.account.clone(),
        })
        .collect();
    let positions: Vec<String> = postings.iter().map(|p| position(p, &n)).collect();
    let width = accounts.iter().map(|a| len(a)).max().unwrap_or(1);
    let (positions, position_width) = align(&positions);
    for ((p, account), position) in postings.iter().zip(&accounts).zip(&positions) {
        let line = format!(
            "  {}  {}",
            ljust(account, width),
            ljust(position, position_width.max(1))
        );
        out.push_str(line.trim_end());
        out.push('\n');
        if let Some(m) = &p.meta {
            metadata(m, "    ", &mut out);
        }
    }
    out
}

/// A posting's units, cost and price: `10 HOOL {500 USD, 2020-01-01, "lot"} @ 510 USD`.
fn position(p: &Posting, n: &dyn Fn(Decimal) -> String) -> String {
    let Some(units) = &p.units else {
        return String::new();
    };
    let mut s = amount_text(units, n);
    match &p.cost {
        Some(PostingCost::Cost(c)) => {
            let mut parts = vec![format!("{} {}", n(c.number), c.currency)];
            parts.extend(c.date.map(|d| d.to_string()));
            parts.extend(c.label.as_ref().map(|l| format!("\"{l}\"")));
            s = format!("{s} {{{}}}", parts.join(", "));
        }
        Some(PostingCost::Spec(c)) => s = format!("{s} {{{}}}", cost_spec(c, n)),
        None => {}
    }
    if let Some(price) = &p.price {
        s = format!("{s} @ {}", amount_text(price, n));
    }
    s
}

fn cost_spec(c: &CostSpec, n: &dyn Fn(Decimal) -> String) -> String {
    let mut parts = Vec::new();
    let total = match &c.number_total {
        Some(Maybe::Some(t)) => Some(*t),
        _ => None,
    };
    if matches!(c.number_per, Maybe::Some(_)) || total.is_some() {
        let mut amount = Vec::new();
        if let Maybe::Some(x) = c.number_per {
            amount.push(n(x));
        }
        if let Some(t) = total {
            amount.push("#".to_owned());
            amount.push(n(t));
        }
        if let Maybe::Some(cur) = &c.currency {
            amount.push(cur.clone());
        }
        parts.push(amount.join(" "));
    }
    parts.extend(c.date.map(|d| d.to_string()));
    parts.extend(c.label.as_ref().map(|l| format!("\"{l}\"")));
    if c.merge {
        parts.push("*".to_owned());
    }
    parts.join(", ")
}

/// Positions stacked so that their first currency (the first capital letter) lines up; one without a capital
/// letter, or starting with one, is written flush left. Returns them and their width.
fn align(strings: &[String]) -> (Vec<String>, usize) {
    let (mut before, mut after, mut unknown) = (0, 0, 0);
    let at: Vec<Option<usize>> = strings
        .iter()
        .map(|s| {
            let i = s
                .chars()
                .position(|c| c.is_ascii_uppercase())
                .filter(|&i| i != 0);
            match i {
                Some(i) => {
                    before = before.max(i);
                    after = after.max(len(s) - i);
                }
                None => unknown = unknown.max(len(s)),
            }
            i
        })
        .collect();
    let total = (before + after).max(unknown);
    let after = total - before;
    let aligned = strings
        .iter()
        .zip(at)
        .map(|(s, i)| match i {
            Some(i) => {
                let head: String = s.chars().take(i).collect();
                let tail: String = s.chars().skip(i).collect();
                format!("{}{}", rjust(&head, before), ljust(&tail, after))
            }
            None => ljust(s, total),
        })
        .collect();
    (aligned, total)
}

/// Metadata lines, `key: value`, leaving out `filename`, `lineno`, internal keys and values that are dicts.
fn metadata(m: &Meta, prefix: &str, out: &mut String) {
    for (k, v) in &m.entries {
        if k.starts_with("__") {
            continue;
        }
        if let Some(text) = meta_value(v) {
            out.push_str(&format!("{prefix}{k}: {text}\n"));
        }
    }
}

/// A metadata value as the printer writes it; `None` for a dict, which it leaves out.
fn meta_value(v: &MetaValue) -> Option<String> {
    Some(match v {
        MetaValue::Str(s) | MetaValue::Account(s) => format!("\"{}\"", escape(s)),
        MetaValue::Number(n) => n.to_string(),
        MetaValue::Date(d) => d.to_string(),
        MetaValue::Bool(b) => (if *b { "TRUE" } else { "FALSE" }).to_owned(),
        MetaValue::Null => String::new(),
        MetaValue::Amount(a) => amount_text(a, &plain),
        MetaValue::Tolerances(_) => return None,
    })
}

fn tags_links(
    tags: &std::collections::BTreeSet<String>,
    links: &std::collections::BTreeSet<String>,
) -> String {
    tags.iter()
        .map(|t| format!(" #{t}"))
        .chain(links.iter().map(|l| format!(" ^{l}")))
        .collect()
}

/// `Amount.to_string`: the number (nothing when missing), a space, the currency.
fn amount_text(a: &Amount, n: &dyn Fn(Decimal) -> String) -> String {
    let number = match &a.number {
        Maybe::Some(x) => n(*x),
        Maybe::Missing => String::new(),
    };
    format!("{number} {}", text(&a.currency))
}

fn text(m: &Maybe<String>) -> &str {
    match m {
        Maybe::Some(s) => s,
        Maybe::Missing => "",
    }
}

/// `format(x, "f")`: the number as it is, in fixed point.
fn plain(x: Decimal) -> String {
    x.to_fixed()
}

/// `format(x, "f")`, or `format(x, ",f")` with thousands commas.
fn number(x: Decimal, commas: bool) -> String {
    let s = x.to_fixed();
    if !commas {
        return s;
    }
    let (sign, rest) = s.strip_prefix('-').map_or(("", s.as_str()), |r| ("-", r));
    let (int, frac) = rest
        .split_once('.')
        .map_or((rest, None), |(i, f)| (i, Some(f)));
    let mut grouped = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(c);
    }
    match frac {
        Some(f) => format!("{sign}{grouped}.{f}"),
        None => format!("{sign}{grouped}"),
    }
}

/// `misc_utils.escape_string`: backslashes and double quotes escaped.
fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

fn len(s: &str) -> usize {
    s.chars().count()
}

fn ljust(s: &str, w: usize) -> String {
    format!("{s}{}", " ".repeat(w.saturating_sub(len(s))))
}

fn rjust(s: &str, w: usize) -> String {
    format!("{}{s}", " ".repeat(w.saturating_sub(len(s))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commas_group_the_integer_part() {
        let d = |s| Decimal::from_literal(s).unwrap();
        assert_eq!(number(d("1234567.50"), true), "1,234,567.50");
        assert_eq!(number(d("123"), true), "123");
        assert_eq!(number(d("1234"), false), "1234");
    }

    #[test]
    fn positions_line_up_on_the_currency() {
        let (v, w) = align(&[
            "45 HOOL {504.30 USD}".into(),
            "9.95 USD".into(),
            "-22473.32 CAD @ 1.10 USD".into(),
        ]);
        assert_eq!(w, 27);
        assert_eq!(v[0], "       45 HOOL {504.30 USD}");
        assert_eq!(v[1], "     9.95 USD              ");
        assert_eq!(v[2], "-22473.32 CAD @ 1.10 USD   ");
    }
}
