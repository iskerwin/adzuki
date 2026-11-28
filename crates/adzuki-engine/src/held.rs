//! Python's `Inventory` as booking and the ops fill it from postings: it
//! holds a posting whatever state booking left it in.

use adzuki_core::data::{Amount, Cost, CostSpec, Maybe, Posting, PostingCost};
use adzuki_core::inventory::Inventory;
use adzuki_core::{Date, Decimal};

/// A currency while it is being resolved: absent, `MISSING`, or known.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Cur {
    No,
    Missing,
    Is(String),
}

impl Cur {
    pub(crate) fn of(m: &Maybe<String>) -> Cur {
        match m {
            Maybe::Missing => Cur::Missing,
            Maybe::Some(s) => Cur::Is(s.clone()),
        }
    }

    pub(crate) fn as_str(&self) -> Option<&str> {
        match self {
            Cur::Is(s) => Some(s),
            _ => None,
        }
    }
}

/// A lot's cost in booking's inventory. Python adds every booked posting
/// to its inventory, so a posting left incomplete leaves a lot keyed by
/// its unfinished cost spec, which later reductions can see and match.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum LotCost {
    Done(Cost),
    Spec(CostSpec),
}

impl LotCost {
    pub(crate) fn of(cost: &PostingCost) -> Self {
        match cost {
            PostingCost::Cost(c) => LotCost::Done(c.clone()),
            PostingCost::Spec(s) => LotCost::Spec(s.clone()),
        }
    }

    pub(crate) fn posting_cost(&self) -> PostingCost {
        match self {
            LotCost::Done(c) => PostingCost::Cost(c.clone()),
            LotCost::Spec(s) => PostingCost::Spec(s.clone()),
        }
    }

    /// `cost.number`; a spec has none (Python raises `AttributeError`).
    pub(crate) fn number(&self) -> Option<Decimal> {
        match self {
            LotCost::Done(c) => Some(c.number),
            LotCost::Spec(_) => None,
        }
    }

    pub(crate) fn currency(&self) -> Cur {
        match self {
            LotCost::Done(c) => Cur::Is(c.currency.clone()),
            LotCost::Spec(s) => Cur::of(&s.currency),
        }
    }

    pub(crate) fn date(&self) -> Option<Date> {
        match self {
            LotCost::Done(c) => c.date,
            LotCost::Spec(s) => s.date,
        }
    }

    pub(crate) fn label(&self) -> Option<&str> {
        match self {
            LotCost::Done(c) => c.label.as_deref(),
            LotCost::Spec(s) => s.label.as_deref(),
        }
    }
}

/// An account's lots as booking sees them.
pub(crate) type Lots = Inventory<LotCost>;

/// `balance.add_position(posting)` in booking: any posting with a number
/// and a currency, whatever state its cost is in. `false` when there is
/// nothing an inventory can hold.
pub(crate) fn hold(lots: &mut Lots, p: &Posting) -> bool {
    let Some(Amount {
        number: Maybe::Some(n),
        currency: Maybe::Some(c),
    }) = &p.units
    else {
        return false;
    };
    lots.add(*n, c, p.cost.as_ref().map(LotCost::of).as_ref());
    true
}

/// Python raising while it adds or sums: a plugin that does fails, and its
/// input passes through unchanged.
#[derive(Debug)]
pub(crate) struct Raised(pub &'static str);

const NO_UNITS: Raised = Raised("AttributeError: 'type' object has no attribute 'currency'");
const MISSING_SUM: Raised =
    Raised("TypeError: unsupported operand type(s) for +=: 'decimal.Decimal' and 'type'");

/// An inventory that also keeps the keys of positions whose number is
/// `MISSING`. Python stores those; adding to one, or summing its currency,
/// raises.
#[derive(Clone, Debug, Default)]
pub(crate) struct Held {
    pub lots: Lots,
    missing: Vec<(Maybe<String>, Option<LotCost>)>,
}

/// A `MISSING` currency is a key of its own; no currency is empty.
fn key_currency(c: &Maybe<String>) -> &str {
    c.as_option().map_or("", String::as_str)
}

impl Held {
    /// `add_position(posting)`.
    pub(crate) fn add(&mut self, p: &Posting) -> Result<(), Raised> {
        let Some(units) = &p.units else {
            return Err(NO_UNITS);
        };
        let cost = p.cost.as_ref().map(LotCost::of);
        self.add_amount(
            units.number.as_option().copied(),
            &units.currency,
            cost.as_ref(),
        )
    }

    /// `add_amount`; `number` is `None` for `MISSING`.
    pub(crate) fn add_amount(
        &mut self,
        number: Option<Decimal>,
        currency: &Maybe<String>,
        cost: Option<&LotCost>,
    ) -> Result<(), Raised> {
        let key_missing = self
            .missing
            .iter()
            .any(|(c, k)| c == currency && k.as_ref() == cost);
        match number {
            // `same_sign` on the stored `MISSING` raises, even for zero.
            Some(_) if key_missing => Err(MISSING_SUM),
            Some(n) => {
                self.lots.add(n, key_currency(currency), cost);
                Ok(())
            }
            None => {
                let held = self
                    .lots
                    .iter()
                    .any(|p| p.currency == key_currency(currency) && p.cost.as_ref() == cost);
                if key_missing || held {
                    return Err(MISSING_SUM);
                }
                self.missing.push((currency.clone(), cost.cloned()));
                Ok(())
            }
        }
    }

    /// `add_inventory`: every position of `other`, in order.
    pub(crate) fn merge(&mut self, other: &Held) -> Result<(), Raised> {
        for p in other.lots.iter() {
            let currency = if p.currency.is_empty() {
                Maybe::Missing
            } else {
                Maybe::Some(p.currency.clone())
            };
            self.add_amount(Some(p.number), &currency, p.cost.as_ref())?;
        }
        for (currency, cost) in &other.missing {
            self.add_amount(None, currency, cost.as_ref())?;
        }
        Ok(())
    }

    /// `get_currency_units(currency).number`.
    pub(crate) fn currency_units(&self, currency: &str) -> Result<Decimal, Raised> {
        if self
            .missing
            .iter()
            .any(|(c, _)| c.as_option().is_some_and(|c| c == currency))
        {
            return Err(MISSING_SUM);
        }
        Ok(self.lots.currency_units(currency))
    }
}
