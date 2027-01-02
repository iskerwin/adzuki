//! Everyone paid in the period: what was spent there and received, by month, and the last entries.

use std::collections::BTreeMap;

use adzuki_core::data::{Directive, Kind};
use adzuki_core::{Date, Decimal};
use adzuki_report::Filtered;
use adzuki_report::inventory::{Balance, Conversion};
use adzuki_report::tree::is_under;

use crate::figures::{Amount, Figures};
use crate::overview::{by_payee, payee_filter, sum, unlike};
use crate::whole::Whole;

/// What went to a payee and came from it, in a month or with one entry.
pub struct Flow<'f> {
    /// The entry, or the month's first.
    pub entry: &'f Directive,
    pub spent: Vec<Amount>,
    pub received: Vec<Amount>,
    pub count: usize,
}

pub struct Payee<'f> {
    pub name: &'f str,
    /// The filter that finds its entries; none when its name has both kinds of quotes.
    pub filter: Option<String>,
    pub spent: Vec<Amount>,
    pub received: Vec<Amount>,
    pub count: usize,
    pub last: Option<Date>,
    /// The first month first; none without its history.
    pub months: Vec<Flow<'f>>,
    /// The last entries, the latest first.
    pub recent: Vec<Flow<'f>>,
}

/// How many of the last entries are shown.
const RECENT: usize = 6;

/// Where most was spent first. Without `history` there are only the sums.
pub fn payees<'f>(
    of: &Figures,
    f: &'f Filtered,
    whole: &Whole,
    conversion: &Conversion,
    history: bool,
) -> Vec<Payee<'f>> {
    let main = of.facts.operating_currencies.first();
    // converted after grouping, at the report's valuation date just like the totals
    let shown = |b: &Balance, turned: bool| -> Vec<Amount> {
        let t = conversion.apply(b, &f.prices, f.price_date());
        let mut all: Vec<Amount> = (t.iter().filter(|(_, n)| !n.is_zero()))
            .map(|(c, n)| of.amount(if turned { -*n } else { *n }, c))
            .collect();
        all.sort_by_key(|a| (Some(&a.currency) != main, a.currency.clone()));
        all
    };
    let [.., income, expenses] = of.ledger.options.root_names();
    let mut kept: BTreeMap<&str, Vec<&Directive>> = BTreeMap::new();
    let all = by_payee(f, whole, |name, d| {
        if history {
            kept.entry(name).or_default().push(d);
        }
    });
    let credit = of.turned(true);
    let flow = |entries: &[&'f Directive]| {
        let (mut spent, mut received) = (Balance::default(), Balance::default());
        for d in entries {
            if let Kind::Transaction { postings, .. } = &d.kind {
                let on = |root| postings.iter().filter(move |p| is_under(&p.account, root));
                sum(on(expenses), &mut spent);
                sum(on(income), &mut received);
            }
        }
        Flow {
            entry: entries[0],
            spent: shown(&spent, false),
            received: shown(&received, credit),
            count: entries.len(),
        }
    };
    let unlike = unlike(&all);
    let one = |(name, p): (&&'f str, &crate::overview::Payee)| {
        let entries = kept.remove(name).unwrap_or_default();
        let months =
            entries.chunk_by(|a, b| (a.date.year, a.date.month) == (b.date.year, b.date.month));
        Payee {
            name,
            filter: payee_filter(name, &unlike),
            spent: shown(&p.spent, false),
            received: shown(&p.received, credit),
            count: p.count,
            last: p.last,
            months: months.map(flow).collect(),
            recent: (entries.iter().rev().take(RECENT))
                .map(|d| flow(&[*d]))
                .collect(),
        }
    };
    let mut lines: Vec<Payee> = all.iter().map(one).collect();
    let size = |l: &Payee| {
        let first = l.spent.first().filter(|a| Some(&a.currency) == main);
        first.map_or(Decimal::ZERO, |a| a.exact)
    };
    lines.sort_by(|a, b| size(b).cmp(&size(a)).then(b.count.cmp(&a.count)));
    lines
}
