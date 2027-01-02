//! The holdings, the prices, the events and the statistics for an app: the same numbers as Rava's.

use adzuki_core::{Date, Decimal};
use adzuki_report::Filtered;
use adzuki_report::inventory::Totals;
use adzuki_report::stats::Standing;
use adzuki_view::figures::Figures;
use adzuki_view::holdings::{self as held, By};
use adzuki_view::statement::{filtered, filters};
use adzuki_view::{lists as view, money};

use crate::snapshot::{
    LedgerSnapshot, PageAmount, PageLanguage, StatementProblem, StatementQuery, count, figure,
    figures,
};

/// A number without a currency.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PageNumber {
    pub exact: String,
    pub text: String,
}

fn number(n: Decimal) -> PageNumber {
    PageNumber {
        exact: n.to_string(),
        text: money::brief(n),
    }
}

/// What the holdings are grouped by.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum HoldingsBy {
    Account,
    Commodity,
    CostCurrency,
    Lot,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Holding {
    /// The account, or what is held.
    pub name: String,
    /// Empty where the holdings aren't grouped by it; and what it is called.
    pub account: String,
    pub label: String,
    pub units: Vec<PageAmount>,
    /// What one was bought for: of a lot, or the average of a commodity.
    pub cost: Option<PageNumber>,
    pub price: Option<PageNumber>,
    pub paid: Vec<PageAmount>,
    pub worth: Vec<PageAmount>,
    /// Whether those two only say again how much there is.
    pub paid_again: bool,
    pub worth_again: bool,
    pub gain: Vec<PageAmount>,
    /// `+12.34%`; empty when there is none.
    pub percent: String,
    /// When a lot was bought; empty when that isn't known.
    pub bought: String,
}

/// A total, with what it holds in other currencies beside it.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct HoldingsSum {
    pub amounts: Vec<PageAmount>,
    pub besides: Vec<PageAmount>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Holdings {
    /// The currencies the whole is in, the first leading.
    pub main: Vec<String>,
    pub worth: HoldingsSum,
    pub paid: HoldingsSum,
    pub gain: HoldingsSum,
    pub rows: Vec<Holding>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PricePoint {
    pub date: String,
    pub price: PageNumber,
}

/// The prices of one commodity in another, the first day first.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PricePair {
    pub base: String,
    pub quote: String,
    pub points: Vec<PricePoint>,
}

/// What a price can be given for, with the last one there is.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PriceWanted {
    pub base: String,
    pub quote: String,
    pub last: Option<PricePoint>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PageEvent {
    pub date: String,
    pub text: String,
}

/// The events of a kind, the last first.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PageEvents {
    pub kind: String,
    pub events: Vec<PageEvent>,
}

/// How many there are of something: a day, a month, or a kind of entry.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PageCount {
    pub name: String,
    pub count: u32,
}

/// How much an account is used.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct AccountUsage {
    pub account: String,
    pub title: String,
    pub count: u32,
    pub last: String,
    /// By `2026-07`.
    pub months: Vec<PageCount>,
}

/// How an account that is watched was last checked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum LastCheck {
    Passed,
    Failed,
    Unchecked,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct AccountHeld {
    pub account: String,
    /// The last entry about it.
    pub last: String,
    pub checked: Option<LastCheck>,
    pub units: Vec<PageAmount>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PageStatistics {
    /// The transactions of each day that has any.
    pub days: Vec<PageCount>,
    pub usage: Vec<AccountUsage>,
    pub payees: u32,
    pub accounts: Vec<AccountHeld>,
    /// `balance` directives to copy.
    pub to_check: String,
    /// By `transaction` and the like, the most first.
    pub kinds: Vec<PageCount>,
}

fn all_of(of: &Figures, t: &Totals) -> Vec<PageAmount> {
    t.iter().map(|(c, n)| figure(&of.amount(*n, c))).collect()
}

fn holding(of: &Figures, r: &held::Holding) -> Holding {
    let account = r.account.clone().unwrap_or_default();
    Holding {
        name: r.name(),
        label: if account.is_empty() {
            String::new()
        } else {
            of.facts.label(&account, of.lang).to_owned()
        },
        account,
        units: all_of(of, &r.units),
        cost: r.cost.or(r.average).map(number),
        price: r.price.map(number),
        paid: all_of(of, &r.paid),
        worth: all_of(of, &r.worth),
        paid_again: r.says_again(&r.paid),
        worth_again: r.says_again(&r.worth),
        gain: all_of(of, &r.gain),
        percent: (r.percent).map_or_else(String::new, |n| of.amount(n, "").signed() + "%"),
        bought: r.bought.map_or_else(String::new, |d| d.to_string()),
    }
}

fn point((date, price): (Date, Decimal)) -> PricePoint {
    PricePoint {
        date: date.to_string(),
        price: number(price),
    }
}

impl LedgerSnapshot {
    fn kept(&self, q: &StatementQuery, day: Date) -> Result<Filtered<'_>, StatementProblem> {
        let only = filters(&q.account, &q.filter)?;
        Ok(filtered(&self.ledger, self.facts(), &q.time, &only, day)?)
    }
}

#[uniffi::export]
impl LedgerSnapshot {
    /// What is held at the end of the period, valued on its last day. Its conversion and interval don't count, here
    /// and in the other lists.
    pub fn holdings(
        &self,
        query: StatementQuery,
        by: HoldingsBy,
        language: PageLanguage,
        today: String,
    ) -> Result<Holdings, StatementProblem> {
        let day = self.day(today)?;
        let f = self.kept(&query, day)?;
        let by = match by {
            HoldingsBy::Account => By::Account,
            HoldingsBy::Commodity => By::Currency,
            HoldingsBy::CostCurrency => By::CostCurrency,
            HoldingsBy::Lot => By::Lot,
        };
        let all = held::holdings(&f, &self.facts().operating_currencies, by);
        let of = self.whole_figures(language, day);
        let [worth, paid, gain] = all.stats(&of).map(|s| HoldingsSum {
            amounts: figures(&s.amounts),
            besides: figures(&s.besides),
        });
        Ok(Holdings {
            rows: all.rows.iter().map(|r| holding(&of, r)).collect(),
            main: all.main,
            worth,
            paid,
            gain,
        })
    }

    /// The prices of the period.
    pub fn prices(
        &self,
        query: StatementQuery,
        today: String,
    ) -> Result<Vec<PricePair>, StatementProblem> {
        let day = self.day(today)?;
        let f = self.kept(&query, day)?;
        let one = |p: view::Priced| PricePair {
            base: p.base,
            quote: p.quote,
            points: p.points.into_iter().map(point).collect(),
        };
        let all = view::prices(&f, self.facts()).into_iter();
        Ok(all.map(one).collect())
    }

    /// What to give prices for: what is held first, then what else had one.
    pub fn prices_wanted(&self) -> Vec<PriceWanted> {
        let one = |p: view::Pair| PriceWanted {
            base: p.base,
            quote: p.quote,
            last: p.last.map(point),
        };
        let all = view::pairs(&self.ledger, self.facts()).into_iter();
        all.map(one).collect()
    }

    pub fn events(
        &self,
        query: StatementQuery,
        today: String,
    ) -> Result<Vec<PageEvents>, StatementProblem> {
        let day = self.day(today)?;
        let f = self.kept(&query, day)?;
        let event = |(date, text): (Date, &str)| PageEvent {
            date: date.to_string(),
            text: text.to_owned(),
        };
        let kind = |(kind, all): (&str, Vec<(Date, &str)>)| PageEvents {
            kind: kind.to_owned(),
            events: all.into_iter().map(event).collect(),
        };
        Ok(view::events(&f).into_iter().map(kind).collect())
    }

    pub fn statistics(
        &self,
        query: StatementQuery,
        language: PageLanguage,
        today: String,
    ) -> Result<PageStatistics, StatementProblem> {
        let day = self.day(today)?;
        let f = self.kept(&query, day)?;
        let all = view::statistics(&f, day);
        let of = self.whole_figures(language, day);
        let counted = |name: String, n: usize| PageCount {
            name,
            count: count(n),
        };
        let usage = |(account, u): (String, view::Usage)| AccountUsage {
            account,
            title: u.title,
            count: count(u.count),
            last: u.last.map_or_else(String::new, |d| d.to_string()),
            months: (u.months.into_iter()).map(|(m, n)| counted(m, n)).collect(),
        };
        let held = |h: view::Held| AccountHeld {
            last: h.last.to_string(),
            checked: h.standing.map(|s| match s {
                Standing::Passed => LastCheck::Passed,
                Standing::Failed => LastCheck::Failed,
                Standing::Unchecked => LastCheck::Unchecked,
            }),
            units: (h.units.iter())
                .map(|(c, n)| figure(&of.amount(*n, c)))
                .collect(),
            account: h.account,
        };
        Ok(PageStatistics {
            days: (all.activity.days.into_iter())
                .map(|(d, n)| counted(d.to_string(), n))
                .collect(),
            usage: all.activity.accounts.into_iter().map(usage).collect(),
            payees: count(all.activity.payees),
            accounts: all.accounts.into_iter().map(held).collect(),
            to_check: all.to_check,
            kinds: (all.types.into_iter())
                .map(|(t, n)| counted(t.to_owned(), n))
                .collect(),
        })
    }
}
