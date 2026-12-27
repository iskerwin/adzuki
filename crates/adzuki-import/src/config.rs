//! The import configuration: a TOML file of importers, each naming the files it reads and how.
//!
//! ```toml
//! [[importer]]
//! name = "bank"                  # for messages
//! files = "*bank*.csv"           # a glob on the file's name
//! account = "Assets:Bank"
//! currency = "CNY"
//! encoding = "utf-8-sig"         # Python's codec names: utf-8, utf-8-sig, gb18030, gbk, latin-1
//! skip_lines = 0                 # raw lines skipped first
//! header = true                  # the first row names the columns
//! delimiter = ","
//! quote = '"'
//! comments = "#"                 # lines starting with it are dropped; "" keeps them
//! order = "ascending"            # or "descending"; unset, the file's first and last dates decide
//! flag = "*"
//!
//! [importer.columns]
//! date = { column = "Date", format = "%d/%m/%Y" }
//! amount = { column = "Amount", subs = [[",", ""]] }
//! narration = { columns = ["Description", "Memo"], sep = " " }
//! payee = "Counterparty"
//! balance = { column = 5 }
//! ```
//!
//! `format = "xlsx"` reads an Excel workbook the same way: its days are `%Y-%m-%d`, with a time `%Y-%m-%d %H:%M:%S`,
//! its `skip_lines` rows of the sheet, and `encoding`, `delimiter` and `quote` mean nothing. `sheet = "2026"` names the
//! sheet when it isn't the first one shown with a statement on it.
//!
//! Not in beangulp: workbooks; instead of `amount`, `out = { column = "Paid out" }` and `in = { column = "Paid in" }`, two
//! columns without signs; `direction = { column = "Type", out = ["Debit"], in = ["Credit"] }` beside an `amount`
//! without one, where a row with neither word is passed over; and `skip_undated = true`, which passes over rows with
//! nothing like a day in the date's column.
//!
//! Each other setting is one of beangulp's `CSVImporter` (`beangulp.importers.csvbase`): `files` is its `identify`,
//! `header` its `names`, `delimiter` and `quote` its `dialect`, the columns its `Column`, `Columns`, `Date` and
//! `Amount` fields. A column is named by its header or numbered from 0. Substitutions are Rust regular expressions
//! (`$1` in a replacement). `[[rule]]` tables, in the same file, set what a statement doesn't say (see
//! [`crate::rules`]).

use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default, rename = "importer")]
    pub importers: Vec<Importer>,
    /// What the statements don't say, set by rules (see [`crate::rules`]).
    #[serde(default, rename = "rule")]
    pub rules: Vec<crate::rules::Rule>,
    /// One payment seen on two statements made one entry (see [`crate::transfers`]); off unless given.
    pub transfers: Option<crate::transfers::Transfers>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Importer {
    pub name: String,
    /// What the files are: CSV (the default), OFX (see [`crate::ofx`]), QIF (see [`crate::qif`]), camt.053 (see
    /// [`crate::camt`]), PDF (see [`crate::pdf`]) or an Excel workbook, read as a CSV is (see [`crate::xlsx`]).
    #[serde(default)]
    pub format: Format,
    pub files: String,
    pub account: String,
    /// OFX and camt.053: the account of each account number (an IBAN for camt.053) the file names; QIF: of each
    /// account name (`!Account`'s `N`, and `[Name]` in a category). One not listed is `account`'s.
    #[serde(default)]
    pub accounts: std::collections::BTreeMap<String, String>,
    /// CSV: the currency of a row with no currency column; QIF: of every amount. OFX: unused, each statement names
    /// its own.
    #[serde(default)]
    pub currency: String,
    /// QIF: how its dates are written (strftime), `%m/%d/%Y` unless given.
    pub date_format: Option<String>,
    /// PDF: how its statement's text is read (see [`crate::pdf`]).
    pub pdf: Option<crate::pdf::Profile>,
    /// QIF and PDF: the decimal mark of its amounts, `.` unless given; the other of `.` and `,` is then a thousands
    /// separator, dropped.
    pub decimal: Option<char>,
    /// QIF: the account of each category (`L` and `S`).
    #[serde(default)]
    pub categories: std::collections::BTreeMap<String, String>,
    #[serde(default = "star")]
    pub flag: String,
    #[serde(default = "utf8")]
    pub encoding: String,
    #[serde(default)]
    pub skip_lines: usize,
    #[serde(default = "yes")]
    pub header: bool,
    #[serde(default = "comma")]
    pub delimiter: char,
    #[serde(default = "double_quote")]
    pub quote: char,
    #[serde(default = "hash")]
    pub comments: String,
    pub order: Option<Order>,
    /// CSV: rows with nothing like a day where the date should be (totals, notes) are passed over.
    #[serde(default)]
    pub skip_undated: bool,
    /// A workbook's sheet; unset, the first one shown that has a statement on it.
    pub sheet: Option<String>,
    /// CSV and workbooks only, and required there.
    pub columns: Option<Columns>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    #[default]
    Csv,
    Ofx,
    Qif,
    /// ISO 20022 camt.053, written `format = "camt053"`.
    Camt053,
    Pdf,
    Xlsx,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Order {
    Ascending,
    Descending,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Columns {
    pub date: DateColumn,
    pub amount: Option<AmountColumn>,
    /// Instead of `amount`, two columns without signs: what went out of the account, and what came in.
    pub out: Option<AmountColumn>,
    #[serde(rename = "in")]
    pub into: Option<AmountColumn>,
    /// Which way `amount` goes, when another column says it.
    pub direction: Option<Direction>,
    pub narration: TextColumn,
    pub payee: Option<TextColumn>,
    pub balance: Option<AmountColumn>,
    pub account: Option<TextColumn>,
    pub currency: Option<TextColumn>,
    pub flag: Option<TextColumn>,
    pub tag: Option<TextColumn>,
    pub link: Option<TextColumn>,
}

/// A column by its header or its number.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum Name {
    Index(usize),
    Header(String),
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DateColumn {
    pub column: Name,
    #[serde(default = "iso")]
    pub format: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AmountColumn {
    pub column: Name,
    /// Regex substitutions, in order, before the number is read.
    #[serde(default)]
    pub subs: Vec<(String, String)>,
}

/// The words for each way. A row with another word (`not counted`, a payment that failed) moved nothing: it is passed
/// over.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Direction {
    pub column: Name,
    pub out: Vec<String>,
    #[serde(rename = "in")]
    pub into: Vec<String>,
}

/// A text field: one column, or several joined.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub enum TextColumn {
    Name(Name),
    One {
        column: Name,
        /// Taken when the cell is empty.
        default: Option<String>,
    },
    Many {
        columns: Vec<Name>,
        #[serde(default = "space")]
        sep: String,
    },
}

fn star() -> String {
    "*".into()
}
fn utf8() -> String {
    "utf8".into()
}
fn yes() -> bool {
    true
}
fn comma() -> char {
    ','
}
fn double_quote() -> char {
    '"'
}
fn hash() -> String {
    "#".into()
}
fn iso() -> String {
    "%Y-%m-%d".into()
}
fn space() -> String {
    " ".into()
}

impl Config {
    pub fn parse(text: &str) -> Result<Self, String> {
        let c: Self = toml::from_str(text).map_err(|e| e.to_string())?;
        for i in &c.importers {
            let wrong = |what: &str| Err(format!("importer {:?}: {what}", i.name));
            let csv = matches!(i.format, Format::Csv | Format::Xlsx);
            let qif = i.format == Format::Qif;
            let pdf = i.format == Format::Pdf;
            if csv && i.columns.is_none() {
                return wrong("a CSV or XLSX importer needs `columns`");
            }
            if let Some(c) = &i.columns {
                if c.amount.is_some() == (c.out.is_some() || c.into.is_some()) {
                    return wrong("`columns` needs either `amount`, or `out` and `in`");
                }
                if c.direction.is_some() && c.amount.is_none() {
                    return wrong("`direction` is for `amount`");
                }
            }
            if !csv && i.columns.is_some() {
                return wrong("only a CSV or XLSX importer has `columns`");
            }
            if (csv || qif || pdf) && i.currency.is_empty() {
                return wrong("a CSV, XLSX, QIF or PDF importer needs `currency`");
            }
            if i.sheet.is_some() && i.format != Format::Xlsx {
                return wrong("`sheet` is for XLSX");
            }
            if pdf != i.pdf.is_some() {
                return wrong("a PDF importer, and only one, has a `pdf` profile");
            }
            if let Some(p) = &i.pdf {
                crate::pdf::compile_check(p).map_err(|e| format!("importer {:?}: {e}", i.name))?;
            }
            if !(qif || pdf) && i.decimal.is_some() {
                return wrong("`decimal` is for QIF and PDF");
            }
            if csv && !i.accounts.is_empty() {
                return wrong("`accounts` is for OFX, QIF and camt.053");
            }
            if !qif && (i.date_format.is_some() || i.decimal.is_some() || !i.categories.is_empty())
            {
                return wrong("`date_format`, `decimal` and `categories` are for QIF");
            }
            if !matches!(i.decimal, None | Some('.' | ',')) {
                return wrong("`decimal` is \".\" or \",\"");
            }
        }
        Ok(c)
    }

    /// The importer whose `files` matches the file's name; an error if more than one does (beangulp's identify).
    pub fn identify(&self, path: &str) -> Result<Option<&Importer>, String> {
        let name = path.rsplit('/').next().unwrap_or(path);
        let matching: Vec<&Importer> = self
            .importers
            .iter()
            .filter(|i| glob(&i.files, name))
            .collect();
        match matching.as_slice() {
            [] => Ok(None),
            [one] => Ok(Some(one)),
            many => Err(format!(
                "{path}: more than one importer matches: {}",
                many.iter()
                    .map(|i| i.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
        }
    }
}

/// Python's `fnmatch.fnmatchcase(name, pattern)`: `*`, `?`, `[seq]` and `[!seq]` over the whole name, a `[` with no
/// closing `]` taken as itself.
pub fn glob(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let mut re = String::new();
    let mut i = 0;
    while i < p.len() {
        let c = p[i];
        i += 1;
        match c {
            '*' => re.push_str(".*"),
            '?' => re.push('.'),
            '[' => {
                let mut j = i;
                if p.get(j) == Some(&'!') {
                    j += 1;
                }
                if p.get(j) == Some(&']') {
                    j += 1;
                }
                while j < p.len() && p[j] != ']' {
                    j += 1;
                }
                if j >= p.len() {
                    re.push_str("\\[");
                    continue;
                }
                let set: Vec<char> = p[i..j].to_vec();
                i = j + 1;
                let (negate, set) = match set.split_first() {
                    Some(('!', rest)) => (true, rest.to_vec()),
                    _ => (false, set),
                };
                if set.is_empty() {
                    // `[!]` is any character; `[]` none
                    re.push_str(if negate { "." } else { "[^\\s\\S]" });
                    continue;
                }
                re.push('[');
                if negate {
                    re.push('^');
                }
                for ch in set {
                    match ch {
                        '-' => re.push('-'),
                        '\\' | '[' | ']' | '&' | '~' | '^' => {
                            re.push('\\');
                            re.push(ch);
                        }
                        _ => re.push(ch),
                    }
                }
                re.push(']');
            }
            c => re.push_str(&regex::escape(&c.to_string())),
        }
    }
    regex::Regex::new(&format!("^(?s:{re})$")).is_ok_and(|r| r.is_match(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_config() {
        let c = Config::parse(
            r#"
[[importer]]
name = "bank"
files = "*bank*.csv"
account = "Assets:Bank"
currency = "CNY"
[importer.columns]
date = { column = "Date", format = "%d/%m/%Y" }
amount = { column = 2, subs = [[",", ""]] }
narration = { columns = ["Desc", "Memo"] }
payee = "Who"
tag = { column = "Tag", default = "none" }
"#,
        )
        .unwrap();
        let i = &c.importers[0];
        assert_eq!(
            (i.delimiter, i.header, i.encoding.as_str()),
            (',', true, "utf8")
        );
        assert!(matches!(
            i.columns.as_ref().unwrap().amount.as_ref().unwrap().column,
            Name::Index(2)
        ));
        assert!(
            matches!(i.columns.as_ref().unwrap().narration, TextColumn::Many { ref sep, .. } if sep == " ")
        );
        assert!(matches!(
            i.columns.as_ref().unwrap().tag,
            Some(TextColumn::One {
                default: Some(_),
                ..
            })
        ));
        assert!(c.identify("/x/my-bank-2024.csv").unwrap().is_some());
        assert!(c.identify("/x/other.csv").unwrap().is_none());
    }

    #[test]
    fn globs_as_fnmatch_reads_them() {
        // each expectation is Python's `fnmatch.fnmatchcase(name, pattern)`
        let cases = [
            ("stmt[0-9].csv", "stmt3.csv", true),
            ("stmt[0-9].csv", "stmtx.csv", false),
            ("stmt[!0-9].csv", "stmtx.csv", true),
            ("stmt[!0-9].csv", "stmt3.csv", false),
            ("a[].csv", "a].csv", false),
            ("a[]].csv", "a].csv", true),
            ("a[!]].csv", "ab.csv", true),
            ("a[.csv", "a[.csv", true),
            ("a[^b].csv", "a^.csv", true),
            ("*.CSV", "x.csv", false),
            ("a?c", "abc", true),
            ("a[&~]c", "a~c", true),
        ];
        for (pattern, name, want) in cases {
            assert_eq!(glob(pattern, name), want, "{pattern} {name}");
        }
    }
}
