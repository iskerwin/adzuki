//! `option "key" "value"` handling, as `beancount.parser.options` and the
//! grammar builder do it.
//!
//! Python's option map is a dict whose values change type as options are
//! set: a list is appended to, a dict gets a key, a bool parses the string,
//! anything else is replaced (so `long_string_maxlines` becomes a string).
//! [`OptValue`] mirrors that, so dumps match key for key.

use adzuki_core::Decimal;
use adzuki_core::data::Booking;
use unicode_general_category::{GeneralCategory, get_general_category};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OptValue {
    Null,
    Bool(bool),
    Int(i64),
    Str(String),
    Decimal(Decimal),
    Booking(Booking),
    /// A `(name, config)` pair, from the `plugin` option.
    Plugin(String, Option<String>),
    List(Vec<OptValue>),
    /// A dict in insertion order.
    Dict(Vec<(String, Decimal)>),
    /// A set of strings (only `commodities`, which stays empty while parsing).
    Set(Vec<String>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Converter {
    None,
    Plugin,
    RootAccount,
    LeafAccount,
    ToleranceMap,
    Decimal,
    Boolean,
    ProcessingMode,
    BookingMethod,
}

struct Desc {
    name: &'static str,
    converter: Converter,
    deprecated: Option<&'static str>,
    alias: Option<&'static str>,
}

const fn opt(name: &'static str, converter: Converter) -> Desc {
    Desc {
        name,
        converter,
        deprecated: None,
        alias: None,
    }
}

/// Every option of Beancount 3.2.3, in its order.
const OPTIONS: &[Desc] = &[
    opt("filename", Converter::None),
    opt("include", Converter::None),
    opt("input_hash", Converter::None),
    opt("dcontext", Converter::None),
    opt("commodities", Converter::None),
    opt("plugin", Converter::Plugin),
    opt("title", Converter::None),
    opt("name_assets", Converter::RootAccount),
    opt("name_liabilities", Converter::RootAccount),
    opt("name_equity", Converter::RootAccount),
    opt("name_income", Converter::RootAccount),
    opt("name_expenses", Converter::RootAccount),
    opt("account_previous_balances", Converter::LeafAccount),
    opt("account_previous_earnings", Converter::LeafAccount),
    opt("account_previous_conversions", Converter::LeafAccount),
    opt("account_current_earnings", Converter::LeafAccount),
    opt("account_current_conversions", Converter::LeafAccount),
    opt("account_unrealized_gains", Converter::LeafAccount),
    opt("account_rounding", Converter::LeafAccount),
    opt("conversion_currency", Converter::None),
    opt("display_precision", Converter::ToleranceMap),
    opt("inferred_tolerance_default", Converter::ToleranceMap),
    opt("tolerance_multiplier", Converter::Decimal),
    Desc {
        name: "inferred_tolerance_multiplier",
        converter: Converter::Decimal,
        deprecated: Some("Renamed to 'tolerance_multiplier'."),
        alias: Some("tolerance_multiplier"),
    },
    opt("infer_tolerance_from_cost", Converter::None),
    opt("documents", Converter::None),
    opt("operating_currency", Converter::None),
    opt("render_commas", Converter::Boolean),
    opt("plugin_processing_mode", Converter::ProcessingMode),
    opt("long_string_maxlines", Converter::None),
    opt("booking_method", Converter::BookingMethod),
    Desc {
        name: "allow_pipe_separator",
        converter: Converter::Boolean,
        deprecated: Some("Allowing pipe separator temporarily; this will go away eventually."),
        alias: None,
    },
    Desc {
        name: "allow_deprecated_none_for_tags_and_links",
        converter: Converter::Boolean,
        deprecated: Some("Allowing None for tags and link will go away eventually."),
        alias: None,
    },
    opt("use_precise_interpolation", Converter::Boolean),
    opt("insert_pythonpath", Converter::Boolean),
];

const READ_ONLY: [&str; 2] = ["filename", "plugin"];

fn default(name: &str) -> OptValue {
    use OptValue::*;
    let s = |v: &str| Str(v.to_owned());
    match name {
        "filename" | "account_rounding" => Null,
        "include" | "plugin" | "documents" | "operating_currency" => List(Vec::new()),
        "input_hash" => s(""),
        // Python stores a DisplayContext here; dumps leave it out.
        "dcontext" => Null,
        "commodities" => Set(Vec::new()),
        "title" => s("Beancount"),
        "name_assets" => s("Assets"),
        "name_liabilities" => s("Liabilities"),
        "name_equity" => s("Equity"),
        "name_income" => s("Income"),
        "name_expenses" => s("Expenses"),
        "account_previous_balances" => s("Opening-Balances"),
        "account_previous_earnings" => s("Earnings:Previous"),
        "account_previous_conversions" => s("Conversions:Previous"),
        "account_current_earnings" => s("Earnings:Current"),
        "account_current_conversions" => s("Conversions:Current"),
        "account_unrealized_gains" => s("Earnings:Unrealized"),
        "conversion_currency" => s("NOTHING"),
        "display_precision" | "inferred_tolerance_default" => Dict(Vec::new()),
        "tolerance_multiplier" | "inferred_tolerance_multiplier" => {
            Decimal(adzuki_core::Decimal::new(false, 5, -1))
        }
        "plugin_processing_mode" => s("default"),
        "long_string_maxlines" => Int(64),
        "booking_method" => Booking(adzuki_core::data::Booking::Strict),
        _ => Bool(false),
    }
}

/// What setting an option produced, beyond the new value.
#[derive(Debug, PartialEq, Eq)]
pub enum OptionOutcome {
    Ok,
    /// A `ParserError` with this message.
    Error(String),
    /// A `DeprecatedError`, after which the option is still applied.
    Deprecated(String, Box<OptionOutcome>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Options {
    values: Vec<(&'static str, OptValue)>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            values: OPTIONS.iter().map(|d| (d.name, default(d.name))).collect(),
        }
    }
}

impl Options {
    pub fn get(&self, name: &str) -> Option<&OptValue> {
        self.values.iter().find(|(n, _)| *n == name).map(|(_, v)| v)
    }

    fn slot(&mut self, name: &str) -> &mut OptValue {
        &mut self
            .values
            .iter_mut()
            .find(|(n, _)| *n == name)
            .expect("known option")
            .1
    }

    /// All options in Python's order.
    pub fn iter(&self) -> impl Iterator<Item = (&'static str, &OptValue)> {
        self.values.iter().map(|(n, v)| (*n, v))
    }

    pub fn str(&self, name: &str) -> Option<&str> {
        match self.get(name) {
            Some(OptValue::Str(s)) => Some(s),
            _ => None,
        }
    }

    /// Python truthiness of a bool-like option.
    pub fn truthy(&self, name: &str) -> bool {
        match self.get(name) {
            Some(OptValue::Bool(b)) => *b,
            Some(OptValue::Str(s)) => !s.is_empty(),
            Some(OptValue::Int(i)) => *i != 0,
            _ => false,
        }
    }

    pub fn booking_method(&self) -> Booking {
        match self.get("booking_method") {
            Some(OptValue::Booking(b)) => *b,
            _ => Booking::Strict,
        }
    }

    /// The five root account names, for account validation.
    pub fn root_names(&self) -> [&str; 5] {
        [
            "name_assets",
            "name_liabilities",
            "name_equity",
            "name_income",
            "name_expenses",
        ]
        .map(|n| self.str(n).unwrap_or(""))
    }

    /// Replace a list option, as the loader does when it aggregates.
    pub fn set_list(&mut self, name: &str, values: Vec<OptValue>) {
        *self.slot(name) = OptValue::List(values);
    }

    /// The `include` directive: appended like `option "include"`.
    pub fn push_include(&mut self, file: &str) {
        if let OptValue::List(list) = self.slot("include") {
            list.push(OptValue::Str(file.to_owned()));
        }
    }

    /// The `plugin` directive.
    pub fn push_plugin(&mut self, name: &str, config: Option<&str>) {
        if let OptValue::List(list) = self.slot("plugin") {
            list.push(OptValue::Plugin(name.to_owned(), config.map(str::to_owned)));
        }
    }

    /// The files named by `include` directives and options, in order.
    pub fn includes(&self) -> Vec<&str> {
        match self.get("include") {
            Some(OptValue::List(list)) => list
                .iter()
                .filter_map(|v| match v {
                    OptValue::Str(s) => Some(s.as_str()),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        }
    }

    /// `Builder.option`: validate, convert and store one option.
    pub fn set(&mut self, key: &str, value: &str) -> OptionOutcome {
        let Some(desc) = OPTIONS.iter().find(|d| d.name == key) else {
            return OptionOutcome::Error(format!("Invalid option: '{key}'"));
        };
        if READ_ONLY.contains(&key) {
            return OptionOutcome::Error(format!("Option '{key}' may not be set"));
        }
        let applied = match desc.alias {
            Some(alias) => {
                let target = OPTIONS
                    .iter()
                    .find(|d| d.name == alias)
                    .expect("alias exists");
                self.apply(target, value)
            }
            None => self.apply(desc, value),
        };
        match desc.deprecated {
            Some(msg) => OptionOutcome::Deprecated(msg.to_owned(), Box::new(applied)),
            None => applied,
        }
    }

    fn apply(&mut self, desc: &Desc, raw: &str) -> OptionOutcome {
        let key = desc.name;
        let fail = |e: String| OptionOutcome::Error(format!("Error for option '{key}': {e}"));
        let value = match desc.converter {
            Converter::None => OptValue::Str(raw.to_owned()),
            // re.match("(.*):(.*)"): `.` stops at a newline, so only the first
            // line is split, at its last `:`.
            Converter::Plugin => match first_line(raw).rsplit_once(':') {
                Some((n, c)) => OptValue::Plugin(n.to_owned(), Some(c.to_owned())),
                None => OptValue::Plugin(raw.to_owned(), None),
            },
            Converter::RootAccount if !is_valid_root(raw) => {
                return fail(format!("Invalid root account name: {}", py_repr(raw)));
            }
            Converter::LeafAccount if !is_valid_leaf(raw) => {
                return fail(format!("Invalid leaf account name: {}", py_repr(raw)));
            }
            Converter::RootAccount | Converter::LeafAccount => OptValue::Str(raw.to_owned()),
            Converter::ToleranceMap => {
                // re.match(r"(.*):([\d\.]+)"): greedy, so the last `:` that is
                // followed by a number; anything after the number is ignored.
                let Some((currency, tolerance)) = split_tolerance(raw) else {
                    return fail(format!("Invalid value '{raw}'"));
                };
                let d = match py_d(&tolerance) {
                    Ok(d) => d,
                    Err(e) => return fail(e),
                };
                let OptValue::Dict(map) = self.slot(key) else {
                    unreachable!("tolerance maps are dicts")
                };
                match map.iter_mut().find(|(k, _)| *k == currency) {
                    Some(slot) => slot.1 = d,
                    None => map.push((currency, d)),
                }
                return OptionOutcome::Ok;
            }
            Converter::Decimal => match py_d(raw) {
                Ok(d) => OptValue::Decimal(d),
                Err(e) => return fail(e),
            },
            Converter::Boolean => {
                OptValue::Bool(matches!(raw.to_lowercase().as_str(), "1" | "true" | "yes"))
            }
            Converter::ProcessingMode if raw != "raw" && raw != "default" => {
                return fail(format!("Invalid value '{raw}'"));
            }
            Converter::ProcessingMode => OptValue::Str(raw.to_owned()),
            Converter::BookingMethod => match Booking::from_name(raw) {
                Some(b) => OptValue::Booking(b),
                None => return fail(format!("'{raw}'")),
            },
        };
        let slot = self.slot(key);
        match slot {
            OptValue::List(list) => list.push(value),
            OptValue::Bool(_) => {
                *slot = match value {
                    OptValue::Bool(b) => OptValue::Bool(b),
                    OptValue::Str(s) => OptValue::Bool(
                        matches!(s.to_lowercase().as_str(), "true" | "on") || s == "1",
                    ),
                    other => other,
                };
            }
            _ => *slot = value,
        }
        OptionOutcome::Ok
    }
}

/// The text before the first newline: what a regex `.` can reach.
fn first_line(s: &str) -> &str {
    s.split('\n').next().unwrap_or(s)
}

/// `re.match(r"(.*):([\d\.]+)", value)`: the last `:` on the first line
/// that is followed by at least one digit or dot.
fn split_tolerance(raw: &str) -> Option<(String, String)> {
    let line = first_line(raw);
    for (i, _) in line
        .match_indices(':')
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        let num: String = line[i + 1..]
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .collect();
        if !num.is_empty() {
            return Some((line[..i].to_owned(), num));
        }
    }
    None
}

/// `beancount.core.number.D` on a string: commas and spaces are dropped,
/// empty is zero, and failures are a `ValueError`.
fn py_d(raw: &str) -> Result<Decimal, String> {
    let cleaned: String = raw.chars().filter(|&c| c != ',' && c != ' ').collect();
    if cleaned.is_empty() {
        return Ok(Decimal::ZERO);
    }
    Decimal::from_python_str(&cleaned).ok_or_else(|| {
        format!(
            "Impossible to create Decimal instance from {raw}: [<class 'decimal.ConversionSyntax'>]"
        )
    })
}

/// Python's `repr()` of a string, for error messages.
fn py_repr(s: &str) -> String {
    if s.contains('\'') && !s.contains('"') {
        format!("\"{s}\"")
    } else {
        format!("'{}'", s.replace('\'', "\\'"))
    }
}

fn is_lu(c: char) -> bool {
    get_general_category(c) == GeneralCategory::UppercaseLetter
}

fn is_nd(c: char) -> bool {
    get_general_category(c) == GeneralCategory::DecimalNumber
}

fn is_letter(c: char) -> bool {
    use GeneralCategory::*;
    matches!(
        get_general_category(c),
        UppercaseLetter | LowercaseLetter | TitlecaseLetter | ModifierLetter | OtherLetter
    )
}

fn is_component_rest(c: char) -> bool {
    is_letter(c) || is_nd(c) || c == '-'
}

/// `[\p{Lu}][\p{L}\p{Nd}\-]*`, whole string.
pub fn is_valid_root(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(is_lu) && chars.all(is_component_rest)
}

/// Every `:`-separated part matches `[\p{Lu}\p{Nd}][\p{L}\p{Nd}\-]*`.
pub fn is_valid_leaf(s: &str) -> bool {
    s.split(':').all(|p| {
        let mut chars = p.chars();
        chars.next().is_some_and(|c| is_lu(c) || is_nd(c)) && chars.all(is_component_rest)
    })
}

/// The builder's account check: `re.match` (a prefix match) of
/// `(?:<root names>)(?::[\p{Lu}\p{Nd}][\p{L}\p{Nd}\-]*)+`. Only the first
/// component after the root decides.
pub fn is_valid_account(account: &str, roots: &[&str; 5]) -> bool {
    roots.iter().any(|root| {
        account
            .strip_prefix(root)
            .and_then(|rest| rest.strip_prefix(':'))
            .and_then(|rest| rest.chars().next())
            .is_some_and(|c| is_lu(c) || is_nd(c))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_validation() {
        let options = Options::default();
        let roots = options.root_names();
        assert!(is_valid_account("Assets:Cash", &roots));
        assert!(is_valid_account("Assets:CORP✨", &roots));
        assert!(is_valid_account("Assets:Bank:中国", &roots));
        assert!(is_valid_account("Assets:2024", &roots));
        assert!(!is_valid_account("Assets:中国", &roots));
        assert!(!is_valid_account("Foo:Bar", &roots));
        assert!(!is_valid_account("AssetsX:Bar", &roots));
    }

    #[test]
    fn option_types_follow_python() {
        let mut o = Options::default();
        assert_eq!(o.set("long_string_maxlines", "10"), OptionOutcome::Ok);
        assert_eq!(
            o.get("long_string_maxlines"),
            Some(&OptValue::Str("10".into()))
        );
        assert_eq!(o.set("infer_tolerance_from_cost", "On"), OptionOutcome::Ok);
        assert_eq!(
            o.get("infer_tolerance_from_cost"),
            Some(&OptValue::Bool(true))
        );
        assert_eq!(o.set("operating_currency", "USD"), OptionOutcome::Ok);
        assert_eq!(o.set("display_precision", "USD:0.01"), OptionOutcome::Ok);
        assert_eq!(
            o.set("bogus", "x"),
            OptionOutcome::Error("Invalid option: 'bogus'".into())
        );
        assert_eq!(
            o.set("plugin", "x"),
            OptionOutcome::Error("Option 'plugin' may not be set".into())
        );
        assert!(matches!(
            o.set("inferred_tolerance_multiplier", "0.6"),
            OptionOutcome::Deprecated(_, _)
        ));
        assert_eq!(
            o.get("tolerance_multiplier")
                .map(|v| matches!(v, OptValue::Decimal(_))),
            Some(true)
        );
        assert!(matches!(
            o.set("tolerance_multiplier", "abc"),
            OptionOutcome::Error(_)
        ));
        assert!(matches!(
            o.set("name_assets", "assets"),
            OptionOutcome::Error(_)
        ));
    }
}
