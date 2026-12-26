//! Fava's options (`custom "fava-option" "NAME" "VALUE"`, `fava.core.fava_options`): the ones reports read.

use adzuki_core::data::{Directive, Kind, MetaValue};
use adzuki_core::{Date, path};

use crate::period::{END_OF_YEAR, FiscalYearEnd};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FavaOptions {
    /// `fiscal-year-end`: the last valid one; December 31 without one.
    pub fiscal_year_end: FiscalYearEnd,
    /// `account-journal-include-children`: whether an account's journal shows its subaccounts' postings too.
    pub journal_children: bool,
    /// `invert-income-liabilities-equity`: show these accounts' balances with the sign turned; `None` when the
    /// ledger doesn't say.
    pub invert: Option<bool>,
    /// `show-closed-accounts`, `show-accounts-with-zero-balance`, `show-accounts-with-zero-transactions`: which
    /// accounts with nothing in them a tree shows.
    pub show_closed: bool,
    /// `None` when the ledger doesn't say; Fava then shows those without a balance.
    pub show_zero_balance: Option<bool>,
    pub show_zero_transactions: bool,
    /// `conversion-currencies`: the currencies to offer; empty without one.
    pub conversion_currencies: Vec<String>,
    /// `language`: every page's, when the ledger says.
    pub language: Option<String>,
    /// `default-page`: the first page shown, as Fava writes its address.
    pub default_page: Option<String>,
    /// `auto-reload`: show a changed ledger by itself.
    pub auto_reload: bool,
    /// `upcoming-events`: how many days ahead events are announced.
    pub upcoming_events: i32,
    /// `uptodate-indicator-grey-lookback-days`: after how many days without an entry an account is out of date.
    pub lookback_days: i32,
    /// `insert-entry`, each: where new entries of an account go.
    pub insert_entry: Vec<InsertEntry>,
    /// `default-file`: where the others go, and what the editor opens; a whole path.
    pub default_file: Option<String>,
    /// `currency-column`: where an amount's currency starts (from 1).
    pub currency_column: Option<usize>,
    /// `use-external-editor`: links to the source open in the system's editor (`beancount://`).
    pub external_editor: bool,
    /// `import-config`: the importers, as written.
    pub import_config: Option<String>,
    /// `import-dirs`, each: a folder of statements, as written.
    pub import_dirs: Vec<String>,
}

/// `insert-entry`: an entry later than `date` whose account starts as `pattern` (a regular expression) says goes before
/// this option's own line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InsertEntry {
    pub date: Date,
    pub pattern: String,
    pub file: String,
    pub line: u32,
}

impl Default for FavaOptions {
    fn default() -> Self {
        Self {
            fiscal_year_end: END_OF_YEAR,
            journal_children: true,
            invert: None,
            show_closed: false,
            show_zero_balance: None,
            show_zero_transactions: true,
            conversion_currencies: Vec::new(),
            language: None,
            default_page: None,
            auto_reload: false,
            upcoming_events: 7,
            lookback_days: 60,
            insert_entry: Vec::new(),
            default_file: None,
            currency_column: None,
            external_editor: false,
            import_config: None,
            import_dirs: Vec::new(),
        }
    }
}

/// A string as Python sees one: a string or an account.
fn text(v: &MetaValue) -> Option<&str> {
    match v {
        MetaValue::Str(s) | MetaValue::Account(s) => Some(s),
        _ => None,
    }
}

impl FavaOptions {
    /// From the ledger's entries, in order, as `parse_options` reads them: the key with `-` as `_`, the value the
    /// second one (`""` without one); an entry whose value isn't a string, or isn't valid for its option, is skipped.
    pub fn new<'a>(entries: impl IntoIterator<Item = &'a Directive>) -> Self {
        let mut o = Self::default();
        for d in entries {
            let Kind::Custom {
                kind,
                values: Some(v),
            } = &d.kind
            else {
                continue;
            };
            if kind != "fava-option" {
                continue;
            }
            let Some(key) = v.first().and_then(|(k, _)| text(k)) else {
                continue;
            };
            let Some(value) = v.get(1).map_or(Some(""), |(x, _)| text(x)) else {
                continue;
            };
            let on = value.to_lowercase() == "true";
            match key.replace('-', "_").as_str() {
                "fiscal_year_end" => {
                    if let Some(f) = parse_fye(value) {
                        o.fiscal_year_end = f;
                    }
                }
                "account_journal_include_children" => o.journal_children = on,
                "invert_income_liabilities_equity" => o.invert = Some(on),
                "show_closed_accounts" => o.show_closed = on,
                "show_accounts_with_zero_balance" => o.show_zero_balance = Some(on),
                "show_accounts_with_zero_transactions" => o.show_zero_transactions = on,
                "language" => o.language = Some(value.to_owned()),
                "default_page" => o.default_page = Some(value.to_owned()),
                "auto_reload" => o.auto_reload = on,
                "upcoming_events" => {
                    o.upcoming_events = value.trim().parse().unwrap_or(o.upcoming_events)
                }
                "uptodate_indicator_grey_lookback_days" => {
                    o.lookback_days = value.trim().parse().unwrap_or(o.lookback_days);
                }
                "insert_entry" => o.insert_entry.push(InsertEntry {
                    date: d.date,
                    pattern: value.to_owned(),
                    file: d.meta.file.to_string(),
                    line: d.meta.line,
                }),
                "default_file" => {
                    o.default_file = Some(if value.is_empty() {
                        d.meta.file.to_string()
                    } else {
                        path::normalize(&path::join(path::dirname(&d.meta.file), value))
                    });
                }
                "currency_column" => o.currency_column = value.trim().parse().ok(),
                "use_external_editor" => o.external_editor = on,
                "import_config" => o.import_config = Some(value.to_owned()),
                "import_dirs" => o.import_dirs.push(value.to_owned()),
                "conversion_currencies" => {
                    o.conversion_currencies = value
                        .split(' ')
                        .filter(|c| !c.is_empty())
                        .map(str::to_owned)
                        .collect();
                }
                _ => {}
            }
        }
        o
    }
}

/// `parse_fye_string`: `^\d{2}-\d{2}$`, where `$` also matches before a final newline.
pub fn parse_fye(value: &str) -> Option<FiscalYearEnd> {
    let value = value.strip_suffix('\n').unwrap_or(value);
    let (m, day) = value.split_once('-')?;
    let two_digits = |s: &str| s.len() == 2 && s.bytes().all(|b| b.is_ascii_digit());
    if !two_digits(m) || !two_digits(day) {
        return None;
    }
    FiscalYearEnd::new(m.parse().ok()?, day.parse().ok()?)
}

#[cfg(test)]
mod tests {
    use super::parse_fye;
    use crate::period::FiscalYearEnd;

    #[test]
    fn fiscal_year_end_values_as_fava_reads_them() {
        assert_eq!(parse_fye("03-31"), FiscalYearEnd::new(3, 31));
        // `$` matches before a final newline
        assert_eq!(parse_fye("03-31\n"), FiscalYearEnd::new(3, 31));
        assert_eq!(parse_fye("15-31"), FiscalYearEnd::new(15, 31));
        for bad in [
            "3-31",
            "03-31\n\n",
            "13-45",
            "25-01",
            "02-30",
            "03/31",
            "",
            "０３-３１",
        ] {
            assert_eq!(parse_fye(bad), None, "{bad:?}");
        }
    }
}
