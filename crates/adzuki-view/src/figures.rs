//! Numbers of a ledger as its pages count them: which currencies lead, which sign an account is read with, and what
//! the accounts of a report add up to.

use std::collections::BTreeMap;

use adzuki_core::{Date, Decimal};
use adzuki_diag::Lang;
use adzuki_engine::Parsed;
use adzuki_report::NET_PROFIT;
use adzuki_report::inventory::Totals;
use adzuki_report::tree::{TreeNode, is_under};

use crate::facts::Facts;
use crate::money;

/// An exact amount, and how many digits it is read with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Amount {
    pub exact: Decimal,
    pub currency: String,
    pub places: i32,
}

impl Amount {
    /// The number, rounded and grouped, without its currency.
    pub fn text(&self) -> String {
        money::rounded(self.exact, self.places)
    }

    /// The number as a change: with a plus when it is more.
    pub fn signed(&self) -> String {
        let text = self.text();
        if self.exact.is_sign_negative() || self.exact.is_zero() {
            text
        } else {
            format!("+{text}")
        }
    }
}

/// The value less the cost, at market value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gain {
    pub amount: Amount,
    /// Whether the owner is better off: more in an account kept as debits, less in one kept as credits.
    pub good: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cell {
    pub amount: Amount,
    pub gain: Option<Gain>,
}

/// What a headline number is of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatKind {
    Net,
    Income,
    Expenses,
    Worth,
    Assets,
    Liabilities,
    Gain,
    Total,
}

/// A headline number, in each main currency.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stat {
    pub kind: StatKind,
    pub amounts: Vec<Amount>,
    /// What it holds in currencies it neither shows nor counts in, said beside it so none is lost.
    pub besides: Vec<Amount>,
    /// The change since the period before.
    pub change: Vec<Amount>,
}

impl Stat {
    /// Of more currencies than have a place side by side, the first and those there is something in.
    #[must_use]
    pub fn short(mut self) -> Self {
        shorten(&mut self.amounts, |a| a.exact);
        shorten(&mut self.change, |a| a.exact);
        self
    }
}

/// [`Stat::short`] for one list.
pub fn shorten<T>(all: &mut Vec<T>, exact: impl Fn(&T) -> Decimal) {
    if all.len() > 2 {
        let mut first = true;
        all.retain(|a| std::mem::take(&mut first) || !exact(a).is_zero());
    }
}

/// Which root an account is, whatever the ledger calls it (`name_expenses`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Root {
    Assets,
    Liabilities,
    Equity,
    Income,
    Expenses,
}

/// A ledger and how it is looked at.
#[derive(Clone, Copy)]
pub struct Figures<'a> {
    pub ledger: &'a Parsed,
    pub facts: &'a Facts,
    pub lang: Lang,
    pub today: Date,
    /// The day after the period's last.
    pub end: Option<Date>,
    /// The currencies with a column of their own.
    pub main: &'a [String],
    /// Whether the largest come first, or the accounts in their own order.
    pub sorted: bool,
}

/// How many categories have a color; the rest share one.
pub const COLORS: usize = 7;
pub const GREY: usize = COLORS + 1;

/// Which of `parts` an account is in, if that one has a color.
pub(crate) fn part(parts: &[String], account: &str) -> Option<usize> {
    let i = parts.iter().position(|c| is_under(account, c));
    i.filter(|i| *i < COLORS)
}

pub fn find(t: &Totals, currency: &str) -> Option<Decimal> {
    t.iter().find(|(k, _)| *k == currency).map(|(_, n)| *n)
}

/// Where to draw a number; no text ever comes from it.
pub fn place(n: Decimal) -> f64 {
    n.to_string().parse().unwrap_or(0.0)
}

pub fn node<'n>(n: &'n TreeNode, account: &str) -> Option<&'n TreeNode> {
    if n.account == account {
        return Some(n);
    }
    let below = n.children.iter().find(|c| {
        account
            .strip_prefix(&*c.account)
            .is_some_and(|r| r.is_empty() || r.starts_with(':'))
    })?;
    node(below, account)
}

/// The currencies with a column of their own: the operating ones there are amounts in; in a ledger without any, the
/// one most accounts have.
pub fn main_currencies(facts: &Facts, roots: &[TreeNode]) -> Vec<String> {
    main_of(facts, &held(roots))
}

/// Every currency an account holds something in, if only to add up to nothing with another: the main ones, then those
/// of the most accounts.
pub fn every_currency(facts: &Facts, roots: &[TreeNode]) -> Vec<String> {
    let counts = held(roots);
    let mut all = main_of(facts, &counts);
    let mut rest: Vec<(&str, usize)> = (counts.into_iter())
        .filter(|(c, _)| !all.iter().any(|m| m == c))
        .collect();
    rest.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    all.extend(rest.into_iter().map(|(c, _)| c.to_owned()));
    all
}

/// How many accounts hold something in each currency.
fn held(roots: &[TreeNode]) -> BTreeMap<&str, usize> {
    fn count<'a>(n: &'a TreeNode, out: &mut BTreeMap<&'a str, usize>) {
        let cost = n.cost.iter().flat_map(|c| c.0.iter());
        for (c, _) in n.balance.iter().chain(cost) {
            *out.entry(c).or_default() += 1;
        }
        n.children.iter().for_each(|c| count(c, out));
    }
    let mut counts = BTreeMap::new();
    roots.iter().for_each(|n| count(n, &mut counts));
    counts
}

fn main_of(facts: &Facts, counts: &BTreeMap<&str, usize>) -> Vec<String> {
    let mut main: Vec<String> = Vec::new();
    for c in &facts.operating_currencies {
        if counts.contains_key(c.as_str()) && !main.contains(c) {
            main.push(c.clone());
        }
    }
    if main.is_empty() {
        // the first of the most used
        let most = counts.iter().rev().max_by_key(|(_, n)| **n);
        main.extend(most.map(|(c, _)| (*c).to_owned()));
    }
    main
}

impl Figures<'_> {
    /// The root account `account` is.
    pub fn root(&self, account: &str) -> Option<Root> {
        use Root::{Assets, Equity, Expenses, Income, Liabilities};
        let names = self.ledger.options.root_names();
        let i = names.iter().position(|n| *n == account)?;
        Some([Assets, Liabilities, Equity, Income, Expenses][i])
    }

    /// Whether the account's balance is usually negative. Its sign is turned, so that a profit is a positive number,
    /// unless the ledger sets Fava's `invert-income-liabilities-equity` to false.
    pub fn credit(&self, account: &str) -> bool {
        let [_, liabilities, equity, income, _] = self.ledger.options.root_names();
        [liabilities, equity, income, NET_PROFIT]
            .iter()
            .any(|r| account.starts_with(r))
    }

    pub fn turned(&self, credit: bool) -> bool {
        credit && self.facts.fava.invert.unwrap_or(true)
    }

    /// The number as it is read: with the other sign for an account kept as credits.
    pub fn read(&self, n: Decimal, credit: bool) -> Decimal {
        if self.turned(credit) { -n } else { n }
    }

    pub fn amount(&self, n: Decimal, currency: &str) -> Amount {
        Amount {
            exact: n,
            currency: currency.to_owned(),
            places: self.facts.precisions.places(currency),
        }
    }

    /// The main currencies' amounts.
    pub fn cells(
        &self,
        balance: &Totals,
        cost: Option<&Totals>,
        credit: bool,
    ) -> Vec<Option<Cell>> {
        let cell = |currency: &String| {
            let (value, cost) = (find(balance, currency), cost.map(|c| find(c, currency)));
            // a position worth nothing now still has the cost it lost
            if value.is_none() && cost.flatten().is_none() {
                return None;
            }
            let value = value.unwrap_or(Decimal::ZERO);
            let gain = cost.map(|c| value - c.unwrap_or(Decimal::ZERO));
            let gain = gain.map(|g| (self.read(g, credit), g.is_sign_negative() == credit));
            Some(Cell {
                amount: self.amount(self.read(value, credit), currency),
                gain: gain.filter(|(g, _)| !g.is_zero()).map(|(g, good)| Gain {
                    amount: self.amount(g, currency),
                    good,
                }),
            })
        };
        self.main.iter().map(cell).collect()
    }

    /// An account's own postings' amounts.
    pub fn own(&self, n: &TreeNode) -> Vec<Option<Cell>> {
        let cost = n.cost.as_ref().map(|c| &c.0);
        self.cells(&n.balance, cost, self.credit(&n.account))
    }

    /// An amount in every main currency, zero where there is none.
    pub fn whole(&self, t: &Totals, credit: bool) -> Vec<Amount> {
        let number = |c: &str| self.read(find(t, c).unwrap_or(Decimal::ZERO), credit);
        let main = self.main.iter();
        main.map(|c| self.amount(number(c), c)).collect()
    }

    /// The currencies of `t` that aren't `seen`, each with its own amount, the largest first.
    pub fn besides(&self, t: &Totals, credit: bool, seen: impl Fn(&str) -> bool) -> Vec<Amount> {
        let mut out: Vec<Amount> = t
            .iter()
            .filter(|(c, n)| !n.is_zero() && !seen(c))
            .map(|(c, n)| self.amount(self.read(*n, credit), c))
            .collect();
        out.sort_by_key(|a| std::cmp::Reverse(a.exact.abs()));
        out
    }

    /// A headline number of `t`, what it is made of in other currencies said beside it.
    pub fn of_totals(&self, kind: StatKind, t: &Totals, credit: bool) -> Stat {
        let amounts = self.whole(t, credit);
        Stat {
            kind,
            besides: self.besides(t, credit, |c| amounts.iter().any(|a| a.currency == c)),
            amounts,
            change: Vec::new(),
        }
    }

    /// An account's headline number, with the change since `old`.
    pub fn stat(&self, kind: StatKind, n: &TreeNode, old: Option<&TreeNode>) -> Stat {
        let credit = self.credit(&n.account);
        let change = old.map(|o| {
            let mut t = n.balance_children.clone();
            for (c, n) in o.balance_children.iter() {
                t.add(c, -*n);
            }
            self.whole(&t, credit)
        });
        Stat {
            change: change.unwrap_or_default(),
            ..self.of_totals(kind, &n.balance_children, credit)
        }
        .short()
    }
}
