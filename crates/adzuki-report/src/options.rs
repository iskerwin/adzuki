//! Fava's options (`custom "fava-option" "NAME" "VALUE"`, `fava.core.fava_options`): the ones reports read.

use adzuki_core::data::{Directive, Kind, MetaValue};

use crate::period::{END_OF_YEAR, FiscalYearEnd};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FavaOptions {
    /// `fiscal-year-end`: the last valid one; December 31 without one.
    pub fiscal_year_end: FiscalYearEnd,
    /// `account-journal-include-children`: whether an account's journal shows its subaccounts' postings too.
    pub journal_children: bool,
}

impl Default for FavaOptions {
    fn default() -> Self {
        Self {
            fiscal_year_end: END_OF_YEAR,
            journal_children: true,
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
            match key.replace('-', "_").as_str() {
                "fiscal_year_end" => {
                    if let Some(f) = parse_fye(value) {
                        o.fiscal_year_end = f;
                    }
                }
                "account_journal_include_children" => {
                    o.journal_children = value.to_lowercase() == "true"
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
