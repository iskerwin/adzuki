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
//! Each setting is one of beangulp's `CSVImporter` (`beangulp.importers.csvbase`): `files` is its `identify`,
//! `header` its `names`, `delimiter` and `quote` its `dialect`, the columns its `Column`, `Columns`, `Date` and
//! `Amount` fields. A column is named by its header or numbered from 0. Substitutions are Rust regular expressions
//! (`$1` in a replacement).

use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default, rename = "importer")]
    pub importers: Vec<Importer>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Importer {
    pub name: String,
    pub files: String,
    pub account: String,
    pub currency: String,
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
    pub columns: Columns,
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
    pub amount: AmountColumn,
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
        toml::from_str(text).map_err(|e| e.to_string())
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

/// Shell-style `*` and `?` over a whole name.
fn glob(pattern: &str, name: &str) -> bool {
    let re = pattern
        .chars()
        .map(|c| match c {
            '*' => ".*".to_owned(),
            '?' => ".".to_owned(),
            c => regex::escape(&c.to_string()),
        })
        .collect::<String>();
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
        assert!(matches!(i.columns.amount.column, Name::Index(2)));
        assert!(matches!(i.columns.narration, TextColumn::Many { ref sep, .. } if sep == " "));
        assert!(matches!(
            i.columns.tag,
            Some(TextColumn::One {
                default: Some(_),
                ..
            })
        ));
        assert!(c.identify("/x/my-bank-2024.csv").unwrap().is_some());
        assert!(c.identify("/x/other.csv").unwrap().is_none());
    }
}
