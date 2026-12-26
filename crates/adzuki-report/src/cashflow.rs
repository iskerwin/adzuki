//! Cash flow: where the money in the cash accounts came from and went (docs/reports.md).

use std::collections::{BTreeMap, HashSet};

use adzuki_core::data::{Directive, Kind, MetaValue};
use adzuki_query::exec::weight;
use adzuki_query::render::json_string;

use crate::Filtered;
use crate::inventory::Totals;
use crate::tree::totals_json;

/// The accounts the ledger names with `custom "adzuki-report" KEY ACCOUNT`, in order, each once.
pub fn named_accounts<'a>(
    entries: impl IntoIterator<Item = &'a Directive>,
    key: &str,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for d in entries {
        let Kind::Custom {
            kind,
            values: Some(v),
        } = &d.kind
        else {
            continue;
        };
        if kind != "adzuki-report" || v.len() != 2 {
            continue;
        }
        let (MetaValue::Str(k), MetaValue::Str(a) | MetaValue::Account(a)) = (&v[0].0, &v[1].0)
        else {
            continue;
        };
        if k == key && !out.contains(a) {
            out.push(a.clone());
        }
    }
    out
}

/// Whether `account` is one of `roots` or under one.
pub(crate) fn under_any(account: &str, roots: &[String]) -> bool {
    roots.iter().any(|r| {
        account
            .strip_prefix(r.as_str())
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(':'))
    })
}

/// The accounts given, else those the ledger names with `custom "adzuki-report" KEY ACCOUNT`; an error saying how
/// to name them when there are none.
pub fn accounts(f: &Filtered, given: Option<&[&str]>, key: &str) -> Result<Vec<String>, String> {
    let out: Vec<String> = match given {
        Some(g) => g.iter().map(|a| (*a).to_owned()).collect(),
        None => named_accounts(f.ledger.directives.iter().map(|d| &**d), key),
    };
    if out.is_empty() {
        return Err(format!(
            "no {key} accounts: give them with --accounts, or name each in the ledger with \
             `custom \"adzuki-report\" \"{key}\" ACCOUNT`"
        ));
    }
    Ok(out)
}

/// The cash flow of the cash accounts (`--accounts`, else the ledger's), as `[{account, flow}]`, sorted by account.
pub fn cash_flow(f: &Filtered, given: Option<&[&str]>) -> Result<String, String> {
    let cash = accounts(f, given, "cash")?;
    let mut flows: BTreeMap<&str, Totals> = BTreeMap::new();
    for d in &f.ledger.directives {
        if f.range.is_some_and(|r| d.date < r.begin || d.date >= r.end) {
            continue;
        }
        let Kind::Transaction { postings, .. } = &d.kind else {
            continue;
        };
        let currencies: HashSet<String> = postings
            .iter()
            .filter(|p| under_any(&p.account, &cash))
            .filter_map(|p| weight(p).map(|(_, c)| c))
            .collect();
        if currencies.is_empty() {
            continue;
        }
        for p in postings.iter().filter(|p| !under_any(&p.account, &cash)) {
            if let Some((n, c)) = weight(p)
                && currencies.contains(&c)
            {
                flows.entry(&p.account).or_default().add(&c, -n);
            }
        }
    }
    let rows: Vec<String> = flows
        .iter()
        .filter(|(_, t)| !t.is_empty())
        .map(|(a, t)| {
            format!(
                "{{\"account\":{},\"flow\":{}}}",
                json_string(a),
                totals_json(t)
            )
        })
        .collect();
    Ok(format!("[{}]", rows.join(",")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::ledger;

    const LEDGER: &str = "2020-01-01 custom \"adzuki-report\" \"cash\" \"Assets:Bank\"\n\
        2020-01-01 custom \"adzuki-report\" \"cash\" Assets:Wallet\n\
        2020-01-01 custom \"adzuki-report\" \"cash\" \"Assets:Bank\"\n\
        2020-01-01 custom \"adzuki-report\" \"other\" \"Assets:Pension\"\n\
        2020-01-01 open Assets:Bank\n2020-01-01 open Assets:Bank:Savings\n2020-01-01 open Assets:Wallet\n\
        2020-01-01 open Assets:Pension\n2020-01-01 open Income:Salary\n2020-01-01 open Expenses:Food\n\
        2020-01-05 * \"salary, and a pension contribution beside it\"\n  Assets:Bank  100 EUR\n  Income:Salary  -100 EUR\n\
          Assets:Pension  5 PEN\n  Income:Salary  -5 PEN\n\
        2020-01-06 * \"to savings and the wallet\"\n  Assets:Bank  -30 EUR\n  Assets:Bank:Savings  10 EUR\n  Assets:Wallet  20 EUR\n\
        2020-01-07 * \"lunch\"\n  Assets:Wallet  -12 EUR\n  Expenses:Food\n";

    #[test]
    fn the_ledger_names_the_cash_accounts() {
        let ledger = ledger(LEDGER);
        let f = Filtered::new(&ledger, None);
        assert_eq!(
            named_accounts(ledger.directives.iter().map(|d| &**d), "cash"),
            ["Assets:Bank", "Assets:Wallet"]
        );
        // transfers between cash accounts and the pension's own currency are no flow
        assert_eq!(
            cash_flow(&f, None).unwrap(),
            r#"[{"account":"Expenses:Food","flow":{"EUR":-12}},{"account":"Income:Salary","flow":{"EUR":100}}]"#
        );
        // --accounts wins over the ledger
        assert_eq!(
            cash_flow(&f, Some(&["Assets:Wallet"]))
                .unwrap()
                .matches("\"account\"")
                .count(),
            3
        );
    }

    #[test]
    fn without_cash_accounts_it_says_how_to_name_them() {
        let ledger = ledger("2020-01-01 open Assets:Bank\n");
        let e = cash_flow(&Filtered::new(&ledger, None), None).unwrap_err();
        assert!(
            e.contains("custom \"adzuki-report\" \"cash\" ACCOUNT"),
            "{e}"
        );
    }
}
