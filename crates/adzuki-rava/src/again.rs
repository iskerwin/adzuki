//! A new transaction made from one that is there: the same again, or its refund.

use adzuki_core::data::{Directive, Kind};
use adzuki_dues::claims as claim;
use adzuki_edit::marks;
use adzuki_engine::EntryId;
use serde_json::{Value, json};

use crate::book::Book;
use crate::edit::{entry_source, mark, source};
use crate::words::Words;

pub const REFUND: &str = "refund";

/// The refund of an entry: `^refund-…` is on both.
pub fn is_refund(link: &str) -> bool {
    link.starts_with(REFUND)
}

/// An amount as it is written, the other way round. One with a cost is sold, not refunded, and a sum isn't a number.
fn turned(amount: &str) -> Option<String> {
    if amount.is_empty() {
        return Some(String::new());
    }
    let (number, rest) = amount.split_once(char::is_whitespace)?;
    let digits = number.strip_prefix('-');
    let plain = digits.unwrap_or(number);
    let currency = rest
        .trim_start()
        .starts_with(|c: char| c.is_ascii_uppercase());
    let is_number = plain.starts_with(|c: char| c.is_ascii_digit())
        && plain
            .chars()
            .all(|c| c.is_ascii_digit() || ",.".contains(c));
    let fits = is_number && currency && !rest.contains('{');
    fits.then(|| digits.map_or_else(|| format!("-{amount}"), |_| amount[1..].to_owned()))
}

/// Spent on something, or paid for others who pay it back.
fn refundable(book: &Book, d: &Directive) -> bool {
    let Kind::Transaction { postings, tags, .. } = &d.kind else {
        return false;
    };
    let [_, _, _, income, expenses] = book.ledger.options.root_names();
    let under = |a: &str, root: &str| a.strip_prefix(root).is_some_and(|r| r.starts_with(':'));
    let paid = |on: &dyn Fn(&str) -> bool| {
        postings.iter().any(|p| {
            let n = p.units.as_ref().and_then(|u| u.number.as_option());
            on(&p.account) && n.is_some_and(|n| !n.is_sign_negative() && !n.is_zero())
        })
    };
    let claims = claim::accounts(&book.ledger.directives);
    let own = |a: &str| under(a, income) || under(a, expenses);
    let advance =
        !postings.iter().any(|p| own(&p.account)) && paid(&|a| claims.iter().any(|c| c == a));
    !tags.contains(REFUND) && (paid(&|a| under(a, expenses)) || advance)
}

/// A link of its own for a refund, by who was paid when they are in letters, and the day it was paid.
fn new_link(book: &Book, d: &Directive, payee: &str) -> String {
    let words = payee.split(|c: char| !c.is_ascii_alphanumeric());
    let mut name = String::new();
    for w in words.filter(|w| !w.is_empty()) {
        if name.len() + w.len() > 24 {
            break;
        }
        name += &format!("-{}", w.to_ascii_lowercase());
    }
    let first = format!("{REFUND}{name}-{}", d.date.to_string().replace('-', ""));
    let used = |l: &String| {
        let has = |d: &std::sync::Arc<Directive>| matches!(&d.kind, Kind::Transaction { links, .. } if links.contains(l));
        book.ledger.directives.iter().any(has)
    };
    let more = (2..).map(|i| format!("{first}-{i}"));
    std::iter::once(first.clone())
        .chain(more)
        .find(|l| !used(l))
        .expect("one of them is free")
}

/// What the form is filled with for the transaction `id` once more, or for its refund. Amounts are as written, costs
/// and prices with them. Links say which entries belong together, some tags how a claim stands, and metadata is this one's own: none is
/// taken over.
pub fn draft(book: &Book, id: EntryId, refund: bool, w: &Words) -> Option<Value> {
    let (i, file, span, text) = entry_source(book, id)?;
    let d = &book.ledger.directives[i];
    let Kind::Transaction {
        payee,
        narration,
        links,
        ..
    } = &d.kind
    else {
        return None;
    };
    if refund && !refundable(book, d) {
        return None;
    }
    let src = source(book, file)?;
    let mut postings = Vec::new();
    for (account, amount) in marks::postings(src, span.clone()) {
        let amount = if refund { turned(&amount)? } else { amount };
        postings.push(json!({"account": account, "amount": amount}));
    }
    let mut on = marks::marks(src, span);
    on.retain(|m| {
        m.starts_with('#')
            && (refund || !["#reimbursed", "#reimbursement", "#refund"].contains(&m.as_str()))
    });
    let payee = payee.as_deref().unwrap_or("");
    let mut narration = narration.clone();
    let mut of = Value::Null;
    if refund {
        let link = links.iter().find(|l| is_refund(l)).cloned();
        let link = link.unwrap_or_else(|| new_link(book, d, payee));
        on.push(format!("#{REFUND}"));
        // what is claimed is what was paid in the end
        let claimed = links
            .iter()
            .filter(|l| claim::is_claim(l) || claim::is_float(l));
        on.extend(claimed.map(|l| format!("^{l}")));
        on.push(format!("^{link}"));
        if !narration.is_empty() && !narration.ends_with(w.refund_suffix) {
            narration += w.refund_suffix;
        }
        of = json!({"id": id.0.to_string(), "was": mark(&text), "link": link});
    }
    Some(json!({
        "payee": payee,
        "narration": narration,
        "marks": on.join(" "),
        "postings": postings,
        "refund": of,
    }))
}

#[cfg(test)]
mod tests {
    use super::turned;

    #[test]
    fn an_amount_is_turned_as_it_is_written() {
        let to = |a: &str| turned(a);
        assert_eq!(to("12.50 USD").as_deref(), Some("-12.50 USD"));
        assert_eq!(
            to("-1,200 CNY @ 0.14 USD").as_deref(),
            Some("1,200 CNY @ 0.14 USD")
        );
        assert_eq!(to("").as_deref(), Some(""));
        for a in ["1 HOOL {5 USD}", "1+2 USD", "10 / 3 USD", "(1) USD", "USD"] {
            assert_eq!(to(a), None, "{a}");
        }
    }
}
