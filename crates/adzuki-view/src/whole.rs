//! What the whole ledger and the settings it shares with Ledger X (docs/shared.md) say together, whatever a page's
//! period and filters: its cards, what is to reconcile, what is planned, and the accounts something goes on.

use std::collections::{BTreeMap, BTreeSet};

use adzuki_core::data::{Directive, Kind, MetaValue, Posting};
use adzuki_core::{Date, Decimal};
use adzuki_dues::accounts::{self as terms, Card, Check};
use adzuki_dues::claims as claim;
use adzuki_dues::people::Accounts;
use adzuki_engine::Parsed;
use adzuki_plan::{Plans, State, occurrences};
use adzuki_report::inventory::{Balance, Conversion, add_posting};
use adzuki_report::prices::Prices;
use adzuki_report::tree::is_under;
use adzuki_settings::Settings;

use crate::facts::Facts;

/// The account Ledger X claims on when the ledger names none; it counts only if the ledger has it.
const CLAIMS: &str = "Assets:Receivable:Reimbursement";
const PEOPLE: &str = "Assets:Receivable:Personal";
const LOANS: &str = "Liabilities:Loan";
/// What makes an expense a large one when the settings don't say.
const LARGE: u128 = 2000;

#[derive(Clone, Copy)]
pub struct Whole<'a> {
    pub ledger: &'a Parsed,
    pub facts: &'a Facts,
    pub settings: &'a Settings,
}

pub type Sums = BTreeMap<String, Decimal>;

/// What was paid in a year, in the first operating currency where there is a price.
#[derive(Default)]
pub struct PaidYear {
    pub months: BTreeSet<u8>,
    /// By the account it was earned on.
    pub earned: BTreeMap<String, Sums>,
    pub off: Sums,
    pub tax: Sums,
}

impl PaidYear {
    pub fn gross(&self) -> Sums {
        let mut gross = Sums::new();
        for (c, n) in self.earned.values().flatten() {
            let to = gross.entry(c.clone()).or_insert(Decimal::ZERO);
            *to = *to + *n;
        }
        gross
    }
}

pub(crate) fn said(v: Option<&MetaValue>) -> String {
    match v {
        Some(MetaValue::Str(s) | MetaValue::Account(s)) => s.clone(),
        Some(MetaValue::Number(n)) => n.to_fixed(),
        Some(MetaValue::Amount(a)) => match (a.number.as_option(), a.currency.as_option()) {
            (Some(n), Some(c)) => format!("{} {c}", n.to_fixed()),
            _ => String::new(),
        },
        Some(MetaValue::Bool(b)) => if *b { "1" } else { "" }.to_owned(),
        _ => String::new(),
    }
}

/// What an account is called: its `name`, or else its last parts.
pub fn title(ledger: &Parsed, account: &str) -> String {
    let named = ledger.directives.iter().find_map(|d| match &d.kind {
        Kind::Open { account: a, .. } if a == account => Some(said(d.meta.get(terms::NAME))),
        _ => None,
    });
    let own = || {
        let parts: Vec<&str> = account.split(':').skip(1).collect();
        // the group says little: `Liabilities:CreditCard:Blue` is `Blue`
        let from = usize::from(parts.len() > 1);
        parts[from..].join(" ")
    };
    named.filter(|n| !n.trim().is_empty()).unwrap_or_else(own)
}

/// Where pay is earned, what is taken off it, and the tax on it.
pub fn pay_accounts(ledger: &Parsed) -> [String; 3] {
    let [.., income, expenses] = ledger.options.root_names();
    let salary = format!("{income}:Salary");
    let deduction = format!("{salary}:Deduction");
    [
        salary,
        deduction,
        format!("{expenses}:Government:IncomeTax"),
    ]
}

impl Whole<'_> {
    fn base(&self) -> Option<&str> {
        self.facts.operating_currencies.first().map(String::as_str)
    }

    /// `account` or one under it is in the ledger.
    pub fn has(&self, account: &str) -> bool {
        self.facts.accounts.iter().any(|a| is_under(a, account))
    }

    pub fn cards(&self, today: Date) -> Vec<Card> {
        let liabilities = self.ledger.options.root_names()[1];
        terms::cards(&self.ledger.directives, liabilities, self.base(), today)
    }

    pub fn checks(&self, today: Date) -> Vec<Check> {
        let [assets, liabilities, ..] = self.ledger.options.root_names();
        let roots = [assets, liabilities];
        terms::checks(&self.ledger.directives, roots, self.base(), today)
    }

    pub fn plans(&self) -> Plans {
        let [.., expenses] = self.ledger.options.root_names();
        Plans::new(self.ledger.directives.iter().map(|d| &**d), expenses)
    }

    /// How many occurrences are due.
    pub fn due(&self, plans: &Plans, today: Date) -> usize {
        if plans.rules.is_empty() || !self.ledger.unread.is_empty() {
            return 0;
        }
        let found = occurrences(plans, &self.ledger.directives, today, today);
        found.iter().filter(|o| o.state == State::Due).count()
    }

    /// What makes a single expense a large one; none is without Ledger X's settings, or with a zero in them.
    pub fn large(&self) -> Option<Decimal> {
        let n = match self.settings.get("large_expense") {
            v if v.is_null() => (self.settings.there()).then(|| Decimal::new(false, LARGE, 0)),
            v => Decimal::from_literal(&v.to_string()),
        };
        n.filter(|n| !n.is_zero())
    }

    /// The claims accounts: those the ledger names, else the one of the shared settings.
    pub fn claims(&self) -> Vec<String> {
        let named = claim::accounts(&self.ledger.directives);
        if !named.is_empty() {
            return named;
        }
        let set = self.settings.text_of("receivable");
        let set = set.filter(|a| self.has(a)).map(str::to_owned);
        let usual = || (self.has(CLAIMS) && self.settings.there()).then(|| CLAIMS.to_owned());
        set.or_else(usual).into_iter().collect()
    }

    /// The accounts of money between people: those the ledger names, else the ones Ledger X has.
    pub fn owing(&self) -> Accounts {
        let usual = |a: &str| (self.has(a) && self.settings.there()).then(|| a.to_owned());
        let mut a = Accounts::read(&self.ledger.directives);
        a.receivable = a.receivable.or_else(|| usual(PEOPLE));
        a.loans = a.loans.or_else(|| usual(LOANS));
        a.employer = a.employer.or_else(|| usual(crate::pay::EMPLOYER));
        a
    }

    /// Whether there is something to show of pay: a payslip was set, or the ledger is Ledger X's too and has some.
    pub fn pays(&self) -> bool {
        let set = self.settings.get("payslips").as_array();
        self.settings.there()
            && (set.is_some_and(|a| !a.is_empty()) || self.has(&pay_accounts(self.ledger)[0]))
    }

    /// Each year's pay.
    pub fn paid(&self) -> BTreeMap<i32, PaidYear> {
        let [salary, deduction, tax] = pay_accounts(self.ledger);
        let conversion = Conversion::parse(self.base().unwrap_or("units"));
        let prices = Prices::new(self.ledger.directives.iter().map(|d| &**d));
        let mut all: BTreeMap<i32, PaidYear> = BTreeMap::new();
        let add = |to: &mut Sums, p: &Posting, d: &Directive, sign: bool| {
            let mut b = Balance::default();
            add_posting(&mut b, p);
            for (c, n) in conversion.apply(&b, &prices, Some(d.date)).iter() {
                let to = to.entry(c.to_owned()).or_insert(Decimal::ZERO);
                *to = *to + if sign { -*n } else { *n };
            }
        };
        for d in &self.ledger.directives {
            let Kind::Transaction { postings, .. } = &d.kind else {
                continue;
            };
            for p in postings {
                let earned = is_under(&p.account, &salary);
                if !earned && p.account != tax {
                    continue;
                }
                let y = all.entry(d.date.year.into()).or_default();
                if p.account == tax {
                    add(&mut y.tax, p, d, false);
                    continue;
                }
                y.months.insert(d.date.month);
                if p.account == deduction {
                    add(&mut y.off, p, d, false);
                } else {
                    let to = y.earned.entry(p.account.clone()).or_default();
                    add(to, p, d, true);
                }
            }
        }
        all
    }
}
