//! The register: every posting of an account and its subaccounts, with the running balance, as beanquery's
//! `JOURNAL` statement (docs/reports.md).

use crate::Filtered;
use crate::holdings::table;
use crate::inventory::Conversion;

/// The JOURNAL statement: the account and its subaccounts (every account without one, or with an empty one), `AT units`, `cost` or
/// `value` for those conversions (none for a currency), and the period as `FROM OPEN ON start CLOSE ON end`.
pub fn query(f: &Filtered, account: Option<&str>, conversion: &Conversion) -> String {
    let mut q = String::from("JOURNAL");
    if let Some(a) = account.filter(|a| !a.is_empty()) {
        q.push_str(&format!(" '^{}(:|$)'", a.replace('\'', "\\'")));
    }
    match conversion {
        Conversion::Units => q.push_str(" AT units"),
        Conversion::AtCost => q.push_str(" AT cost"),
        Conversion::AtValue => q.push_str(" AT value"),
        Conversion::Currencies(_) | Conversion::Together(..) => {}
    }
    if let Some(r) = f.range {
        q.push_str(&format!(" FROM OPEN ON {} CLOSE ON {}", r.begin, r.end));
    }
    q
}

/// The register as `adzuki query --format json` writes the JOURNAL statement's table.
pub fn register(f: &Filtered, account: Option<&str>, conversion: &Conversion) -> String {
    table(f, &query(f, account, conversion))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::period::{END_OF_YEAR, parse};
    use crate::testing::ledger;
    use adzuki_core::data::Date;

    #[test]
    fn the_statement_names_the_account_conversion_and_period() {
        let ledger = ledger("2020-01-01 open Assets:A\n");
        let today = Date::new(2020, 6, 1).unwrap();
        let f = Filtered::new(&ledger, Some(parse("2020", END_OF_YEAR, today).unwrap()));
        assert_eq!(
            query(&f, Some("Assets:A"), &Conversion::AtValue),
            "JOURNAL '^Assets:A(:|$)' AT value FROM OPEN ON 2020-01-01 CLOSE ON 2021-01-01"
        );
        let all = Filtered::new(&ledger, None);
        assert_eq!(
            query(&all, Some(""), &Conversion::Currencies(vec!["EUR".into()])),
            "JOURNAL"
        );
        assert_eq!(query(&all, None, &Conversion::Units), "JOURNAL AT units");
    }
}
