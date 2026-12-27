//! A query's result as text: the table beanquery prints (`render_text` with the shell's defaults), or its CSV
//! (`render_csv`).
//!
//! Each column is formatted by its declared type. Numbers line up on the decimal point; an amount's number is shown
//! with its currency's precision in the ledger (see [`DisplayPrecision`]) and its currencies line up too; an
//! inventory is a row of positions, one slot per currency. Null is blank. Widths count characters, as Python does.

use std::collections::HashMap;

use adzuki_core::Decimal;
use adzuki_core::data::Cost;
use adzuki_core::display::DisplayPrecision;
use adzuki_core::inventory::{Inventory, Position};

use crate::exec::{Table, truthy};
use crate::value::{py_str, set_repr};
use crate::{Type, Value};

/// Between columns, and between list items (an inventory's positions, a set's strings) in text.
const SEP: &str = "  ";

/// The columns' renderers, having seen every value, with their widths.
fn columns(
    table: &Table,
    display: &DisplayPrecision,
    sep: &'static str,
) -> (Vec<Column>, Vec<usize>) {
    let mut columns: Vec<Column> = table
        .columns
        .iter()
        .map(|(_, ty)| Column::new(*ty, sep))
        .collect();
    for row in &table.rows {
        for (c, v) in columns.iter_mut().zip(row) {
            if *v != Value::Null {
                c.update(v, display);
            }
        }
    }
    let widths = columns
        .iter_mut()
        .map(|c| c.prepare().max(1) as usize)
        .collect();
    (columns, widths)
}

/// The table as text; nothing at all when there are no rows.
pub fn text(table: &Table, display: &DisplayPrecision) -> String {
    if table.rows.is_empty() {
        return String::new();
    }
    let (columns, widths) = columns(table, display, SEP);

    let mut out = String::new();
    let header: Vec<String> = table
        .columns
        .iter()
        .zip(&widths)
        .map(|((name, _), w)| center(&name.chars().take(*w).collect::<String>(), *w))
        .collect();
    out.push_str(&header.join(SEP));
    out.push('\n');
    let rule: Vec<String> = widths.iter().map(|w| "-".repeat(*w)).collect();
    out.push_str(&rule.join(SEP));
    out.push('\n');
    for row in &table.rows {
        let cells: Vec<String> = columns
            .iter()
            .zip(row)
            .zip(&widths)
            .map(|((c, v), w)| {
                let cell = if *v == Value::Null {
                    String::new()
                } else {
                    c.format(v)
                };
                if c.right() {
                    rjust(&cell, *w)
                } else {
                    ljust(&cell, *w)
                }
            })
            .collect();
        out.push_str(&cells.join(SEP));
        out.push('\n');
    }
    out
}

/// The table as CSV, as Python's `csv.writer` writes beanquery's cells: the column names, then each row (also when
/// there are none). Cells are formatted as in text, list items joined by commas, but not padded to the column.
pub fn csv(table: &Table, display: &DisplayPrecision) -> String {
    let (columns, _) = columns(table, display, ",");
    let mut out = String::new();
    csv_row(table.columns.iter().map(|(name, _)| name.clone()), &mut out);
    for row in &table.rows {
        csv_row(
            columns.iter().zip(row).map(|(c, v)| {
                if *v == Value::Null {
                    String::new()
                } else {
                    c.format(v)
                }
            }),
            &mut out,
        );
    }
    out
}

/// One CSV line, as `csv.writer` writes it with the default dialect: a cell with a comma, a quote or a line break
/// quoted, its quotes doubled; a row of a single empty cell as `""`; `\r\n` at the end.
pub fn csv_row(cells: impl Iterator<Item = String>, out: &mut String) {
    let cells: Vec<String> = cells.collect();
    if let [only] = cells.as_slice()
        && only.is_empty()
    {
        out.push_str("\"\"\r\n");
        return;
    }
    for (i, c) in cells.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        if c.contains([',', '"', '\r', '\n']) {
            out.push('"');
            out.push_str(&c.replace('"', "\"\""));
            out.push('"');
        } else {
            out.push_str(c);
        }
    }
    out.push_str("\r\n");
}

/// The table as JSON (docs/query-formats.md): its columns with their types, then its rows, each value typed; a
/// decimal a JSON number written exactly as Python's `str(Decimal)` writes it. Ends with a newline.
pub fn json(table: &Table) -> String {
    let mut out = String::from("{\"columns\":[");
    for (i, (name, ty)) in table.columns.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str("{\"name\":");
        json_str(name, &mut out);
        out.push_str(",\"type\":");
        json_str(ty.name(), &mut out);
        out.push('}');
    }
    out.push_str("],\"rows\":[");
    for (i, row) in table.rows.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        json_array(row.iter(), &mut out, json_value);
    }
    out.push_str("]}\n");
    out
}

fn json_value(v: &Value, out: &mut String) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Int(n) => out.push_str(&n.to_string()),
        Value::Decimal(d) => out.push_str(&d.to_string()),
        Value::Str(s) | Value::Booking(s) => json_str(s, out),
        Value::Date(d) => json_str(&d.to_string(), out),
        Value::Amount(n, c) => json_amount(*n, c, out),
        Value::Cost(c) => json_cost(c, out),
        Value::Position(p) => json_position(p, out),
        Value::Inventory(inv) => json_array(inv.iter(), out, json_position),
        Value::Set(items) => json_array(items.iter(), out, |s, out| json_str(s, out)),
        Value::List(items) => json_array(items.iter(), out, json_value),
        Value::Dict(items) => {
            out.push('{');
            for (i, (k, v)) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                json_str(k, out);
                out.push(':');
                json_value(v, out);
            }
            out.push('}');
        }
        Value::Interval(iv) => out.push_str(&format!(
            "{{\"years\":{},\"months\":{},\"days\":{}}}",
            iv.years, iv.months, iv.days
        )),
        Value::Entry(d) => {
            out.push_str("{\"type\":");
            json_str(d.type_name(), out);
            out.push_str(",\"date\":");
            json_str(&d.date.to_string(), out);
            out.push_str(",\"file\":");
            json_str(&d.meta.file, out);
            // an entry no file holds (a summary, a padding) has no line, as Python's lineno -1 says
            let line = if d.meta.line == u32::MAX {
                -1
            } else {
                i64::from(d.meta.line)
            };
            out.push_str(&format!(",\"line\":{line}}}"));
        }
    }
}

fn json_amount(n: Decimal, currency: &str, out: &mut String) {
    out.push_str(&format!("{{\"number\":{n},\"currency\":"));
    json_str(currency, out);
    out.push('}');
}

fn json_cost(c: &Cost, out: &mut String) {
    out.push_str(&format!("{{\"number\":{},\"currency\":", c.number));
    json_str(&c.currency, out);
    out.push_str(",\"date\":");
    match c.date {
        Some(d) => json_str(&d.to_string(), out),
        None => out.push_str("null"),
    }
    out.push_str(",\"label\":");
    match &c.label {
        Some(l) => json_str(l, out),
        None => out.push_str("null"),
    }
    out.push('}');
}

fn json_position(p: &Position, out: &mut String) {
    out.push_str("{\"units\":");
    json_amount(p.number, &p.currency, out);
    out.push_str(",\"cost\":");
    match &p.cost {
        Some(c) => json_cost(c, out),
        None => out.push_str("null"),
    }
    out.push('}');
}

fn json_array<T>(
    items: impl Iterator<Item = T>,
    out: &mut String,
    mut each: impl FnMut(T, &mut String),
) {
    out.push('[');
    for (i, x) in items.enumerate() {
        if i > 0 {
            out.push(',');
        }
        each(x, out);
    }
    out.push(']');
}

/// `s` as a JSON string (see [`json`]).
pub fn json_string(s: &str) -> String {
    let mut out = String::new();
    json_str(s, &mut out);
    out
}

/// A JSON string: quotes, backslashes and control characters escaped, the rest as it is.
fn json_str(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Python's `str()` of a value as a column typed `ty` holds it: an entry's accounts (`set[str]`) are a `set`, the
/// other sets `frozenset`s. What a spreadsheet cell shows for a value without a cell type of its own.
pub fn cell_text(v: &Value, ty: Type) -> String {
    match (v, ty) {
        (Value::Set(items), Type::StrSet) => set_repr(items, false),
        _ => py_str(v),
    }
}

fn len(s: &str) -> usize {
    s.chars().count()
}

fn ljust(s: &str, w: usize) -> String {
    format!("{s}{}", " ".repeat(w.saturating_sub(len(s))))
}

fn rjust(s: &str, w: usize) -> String {
    format!("{}{s}", " ".repeat(w.saturating_sub(len(s))))
}

/// Python's `str.center`: an odd margin puts the extra space on the left only when the width is odd too.
fn center(s: &str, w: usize) -> String {
    let margin = w.saturating_sub(len(s));
    let left = margin / 2 + (margin & w & 1);
    format!("{}{s}{}", " ".repeat(left), " ".repeat(margin - left))
}

/// How a column's values are written, chosen by its type as beanquery chooses a renderer.
enum Column {
    /// `str()` of the value, left-aligned: strings and anything without a renderer of its own.
    Object(usize),
    /// `str()`, right-aligned.
    Int(usize),
    Bool(usize),
    /// Whether it has a date.
    Date(bool),
    /// Metadata without `filename`, `lineno` and internal keys.
    Metadata(usize),
    /// Most digits before the point (with the sign) and after it.
    Decimal {
        integral: i64,
        fractional: i64,
    },
    /// Its width, and the separator between its items.
    Set(i64, &'static str),
    Amount(Amounts),
    Position(Positions),
    Inventory(Inventories),
    Cost {
        amounts: Amounts,
        dated: bool,
        label: usize,
    },
    /// An enum by its name (an Open's booking method).
    Enum(usize),
}

impl Column {
    fn new(ty: Type, sep: &'static str) -> Self {
        match ty {
            Type::Int => Self::Int(0),
            Type::Bool => Self::Bool(0),
            Type::Date => Self::Date(false),
            Type::Metadata => Self::Metadata(0),
            Type::Decimal => Self::Decimal {
                integral: 0,
                fractional: 0,
            },
            Type::Set | Type::StrSet => Self::Set(0, sep),
            Type::Amount => Self::Amount(Amounts::default()),
            Type::Position => Self::Position(Positions::default()),
            Type::Inventory => Self::Inventory(Inventories {
                sep,
                ..Inventories::default()
            }),
            Type::Cost => Self::Cost {
                amounts: Amounts::default(),
                dated: false,
                label: 0,
            },
            Type::Booking => Self::Enum(0),
            _ => Self::Object(0),
        }
    }

    fn right(&self) -> bool {
        matches!(self, Self::Int(_))
    }

    fn update(&mut self, v: &Value, display: &DisplayPrecision) {
        match self {
            Self::Object(w) | Self::Int(w) | Self::Enum(w) => {
                *w = (*w).max(len(&plain(v)));
            }
            Self::Metadata(w) => *w = (*w).max(len(&metadata(v))),
            Self::Bool(w) => *w = (*w).max(if truthy(v) { 4 } else { 5 }),
            Self::Date(seen) => *seen = true,
            Self::Decimal {
                integral,
                fractional,
            } => {
                let d = decimal(v);
                let exp = i64::from(d.exponent());
                if exp > 0 {
                    *integral = (*integral).max(len(&d.to_string()) as i64);
                } else {
                    *integral =
                        (*integral).max(int_digits(d).max(1) + i64::from(d.is_sign_negative()));
                    *fractional = (*fractional).max(-exp);
                }
            }
            Self::Set(w, sep) => {
                let items = set_items(v);
                let total: i64 = items.iter().map(|s| (len(s) + sep.len()) as i64).sum();
                *w = (*w).max(total - sep.len() as i64);
            }
            Self::Amount(a) => {
                if let Value::Amount(n, c) = v {
                    a.update(*n, c, display);
                }
            }
            Self::Position(p) => {
                if let Value::Position(pos) = v {
                    p.update(pos, display);
                }
            }
            Self::Inventory(i) => {
                if let Value::Inventory(inv) = v {
                    i.update(inv, display);
                }
            }
            Self::Cost {
                amounts,
                dated,
                label,
            } => {
                if let Value::Cost(c) = v {
                    amounts.update(c.number, &c.currency, display);
                    *dated |= c.date.is_some();
                    if let Some(l) = &c.label {
                        *label = (*label).max(len(l) + 4);
                    }
                }
            }
        }
    }

    /// The column's width (negative for a set or inventory column with only empty values, as in Python).
    fn prepare(&mut self) -> i64 {
        match self {
            Self::Object(w) | Self::Int(w) | Self::Bool(w) | Self::Enum(w) | Self::Metadata(w) => {
                *w as i64
            }
            Self::Date(seen) => {
                if *seen {
                    10
                } else {
                    0
                }
            }
            Self::Decimal {
                integral,
                fractional,
            } => *integral + *fractional + i64::from(*fractional > 0),
            Self::Set(w, _) => *w,
            Self::Amount(a) => a.prepare() as i64,
            Self::Position(p) => p.prepare() as i64,
            Self::Inventory(i) => i.prepare(),
            Self::Cost {
                amounts,
                dated,
                label,
            } => (amounts.prepare() + if *dated { 12 } else { 0 } + *label) as i64,
        }
    }

    fn format(&self, v: &Value) -> String {
        match self {
            Self::Metadata(_) => metadata(v),
            Self::Object(_) | Self::Int(_) | Self::Enum(_) => plain(v),
            Self::Bool(_) => (if truthy(v) { "TRUE" } else { "FALSE" }).to_owned(),
            Self::Date(_) => plain(v),
            Self::Decimal {
                integral,
                fractional,
            } => {
                let d = decimal(v);
                let width = (*integral + *fractional + i64::from(*fractional > 0)) as usize;
                if d.exponent() > 0 {
                    return ljust(&rjust(&d.to_string(), *integral as usize), width);
                }
                let left = (*integral - (int_digits(d).max(1) + i64::from(d.is_sign_negative())))
                    .max(0) as usize;
                format!(
                    "{}{}",
                    " ".repeat(left),
                    ljust(&d.to_string(), width.saturating_sub(left))
                )
            }
            Self::Set(_, sep) => set_items(v).join(sep),
            Self::Amount(a) => match v {
                Value::Amount(n, c) => a.format(*n, c),
                _ => plain(v),
            },
            Self::Position(p) => match v {
                Value::Position(pos) => p.format(pos),
                _ => plain(v),
            },
            Self::Inventory(i) => match v {
                Value::Inventory(inv) => i.format(inv),
                _ => plain(v),
            },
            Self::Cost { amounts, .. } => match v {
                Value::Cost(c) => cost(amounts, c),
                _ => plain(v),
            },
        }
    }
}

fn cost(amounts: &Amounts, c: &Cost) -> String {
    let mut parts = vec![amounts.format(c.number, &c.currency)];
    if let Some(d) = c.date {
        parts.push(d.to_string());
    }
    if let Some(l) = &c.label {
        parts.push(format!("\"{l}\""));
    }
    parts.join(", ")
}

/// `str()` of metadata without the keys beanquery leaves out: `filename`, `lineno` and those starting with `__`.
fn metadata(v: &Value) -> String {
    match v {
        Value::Dict(d) => py_str(&Value::Dict(
            d.iter()
                .filter(|(k, _)| k != "filename" && k != "lineno" && !k.starts_with("__"))
                .cloned()
                .collect(),
        )),
        v => py_str(v),
    }
}

/// `str()` of a value; an enum by its name.
fn plain(v: &Value) -> String {
    match v {
        Value::Booking(b) => b.clone(),
        v => py_str(v),
    }
}

fn decimal(v: &Value) -> Decimal {
    match v {
        Value::Decimal(d) => *d,
        Value::Int(i) => crate::value::int_dec(*i),
        _ => Decimal::new(false, 0, 0),
    }
}

/// Digits before the decimal point, as `len(digits) + exponent`: negative for `0.05`.
fn int_digits(d: Decimal) -> i64 {
    i64::from(d.digit_count()) + i64::from(d.exponent())
}

fn set_items(v: &Value) -> Vec<String> {
    match v {
        Value::Set(s) => s.clone(),
        Value::List(l) => {
            let mut s: Vec<String> = l.iter().map(py_str).collect();
            s.sort();
            s
        }
        v => vec![py_str(v)],
    }
}

/// `format(d, " {width}.{digits}f")`: rounded half even, a space where a positive number has no sign.
fn fixed(d: Decimal, digits: i64, width: usize) -> String {
    let q = Decimal::new(false, 1, -(digits as i32));
    let text = d
        .quantize(q)
        .map_or_else(|_| d.to_fixed(), Decimal::to_fixed);
    let text = if text.starts_with('-') {
        text
    } else {
        format!(" {text}")
    };
    rjust(&text, width)
}

/// What a column's display context learns of one currency (Beancount's `_CurrencyContext`); a new one already counts
/// a sign and one integer digit.
#[derive(Clone)]
struct Seen {
    integer_max: i64,
    /// fractional digits → how many numbers had them
    fractional: Vec<(i64, u64)>,
}

impl Default for Seen {
    fn default() -> Self {
        Self {
            integer_max: 1,
            fractional: Vec::new(),
        }
    }
}

impl Seen {
    fn update(&mut self, d: Decimal) {
        self.integer_max = self.integer_max.max(int_digits(d));
        let f = -i64::from(d.exponent());
        match self.fractional.iter_mut().find(|(k, _)| *k == f) {
            Some((_, n)) => *n += 1,
            None => self.fractional.push((f, 1)),
        }
    }

    /// The fractional digits seen most often, the larger on a tie.
    fn most_common(&self) -> Option<i64> {
        let mut sorted = self.fractional.clone();
        sorted.sort_unstable();
        let mut best = None;
        let mut most = 0;
        for (f, n) in sorted {
            if n >= most {
                most = n;
                best = Some(f);
            }
        }
        best
    }
}

/// An amount column: numbers line up on the point across currencies, each currency shown with the precision its
/// numbers have here once rounded to the ledger's, and currencies padded to the longest.
#[derive(Default)]
struct Amounts {
    /// In the order first seen.
    currencies: Vec<(String, Seen)>,
    currency_width: usize,
    /// After `prepare`: each currency's fractional digits and padding after the number, and the numbers' width.
    built: HashMap<String, (i64, usize)>,
    width: usize,
    total: usize,
}

impl Amounts {
    fn update(&mut self, number: Decimal, currency: &str, display: &DisplayPrecision) {
        let n = match display.most_common(currency) {
            Some(f) => number
                .quantize(Decimal::new(false, 1, -f))
                .unwrap_or(number),
            None => number,
        };
        match self.currencies.iter_mut().find(|(c, _)| c == currency) {
            Some((_, s)) => s.update(n),
            None => {
                let mut s = Seen::default();
                s.update(n);
                self.currencies.push((currency.to_owned(), s));
            }
        }
        self.currency_width = self.currency_width.max(len(currency));
    }

    /// Beancount's dot-aligned formats; the empty default context takes part, so a sign and one digit always count.
    fn prepare(&mut self) -> usize {
        let integer = self
            .currencies
            .iter()
            .map(|(_, s)| s.integer_max)
            .max()
            .unwrap_or(1)
            .max(1);
        let fracs: Vec<Option<i64>> = self
            .currencies
            .iter()
            .map(|(_, s)| s.most_common())
            .collect();
        let mut fractional = fracs.iter().flatten().copied().max().unwrap_or(-1);
        let period = i64::from(fracs.iter().flatten().any(|f| *f > 0));
        if fractional == -1 {
            fractional = 8;
        }
        let width = (1 + integer + period + fractional) as usize;
        for ((c, _), f) in self.currencies.iter().zip(&fracs) {
            let f = f.unwrap_or(fractional);
            let mut padding = fractional - f;
            if fractional > 0 && f == 0 {
                padding += 1;
            }
            self.built.insert(c.clone(), (f, padding as usize));
        }
        self.width = width;
        self.total = if self.currencies.is_empty() {
            0
        } else {
            width + 1 + self.currency_width
        };
        self.total
    }

    fn format(&self, number: Decimal, currency: &str) -> String {
        let (digits, padding) = self.built.get(currency).copied().unwrap_or((8, 0));
        format!(
            "{}{} {}",
            fixed(number, digits, self.width.saturating_sub(padding)),
            " ".repeat(padding),
            ljust(currency, self.currency_width)
        )
    }
}

/// A position column: units and costs each line up as amounts do.
#[derive(Default)]
struct Positions {
    units: Amounts,
    costs: Amounts,
    width: usize,
}

impl Positions {
    fn update(&mut self, p: &Position, display: &DisplayPrecision) {
        self.units.update(p.number, &p.currency, display);
        if let Some(c) = &p.cost {
            self.costs.update(c.number, &c.currency, display);
        }
    }

    fn prepare(&mut self) -> usize {
        let units = self.units.prepare();
        let costs = self.costs.prepare();
        self.width = units + costs + if costs > 0 { 3 } else { 0 };
        self.width
    }

    fn format(&self, p: &Position) -> String {
        let units = self.units.format(p.number, &p.currency);
        match &p.cost {
            None => ljust(&units, self.width),
            Some(c) => format!("{units} {{{}}}", self.costs.format(c.number, &c.currency)),
        }
    }
}

/// An inventory column: one slot per position of each currency (as many as the most any value has of it), currencies
/// in order; past five slots, just the positions one after another.
#[derive(Default)]
struct Inventories {
    /// By currency, in the order first seen.
    positions: Vec<(String, Positions, usize)>,
    slots: usize,
    width: i64,
    /// Between positions.
    sep: &'static str,
}

impl Inventories {
    fn update(&mut self, inv: &Inventory, display: &DisplayPrecision) {
        let mut counts: Vec<(&str, usize)> = Vec::new();
        for p in inv.iter() {
            let i = match self.positions.iter().position(|(c, _, _)| *c == p.currency) {
                Some(i) => i,
                None => {
                    self.positions
                        .push((p.currency.clone(), Positions::default(), 0));
                    self.positions.len() - 1
                }
            };
            self.positions[i].1.update(p, display);
            match counts.iter_mut().find(|(c, _)| *c == p.currency) {
                Some((_, n)) => *n += 1,
                None => counts.push((&p.currency, 1)),
            }
        }
        for (c, n) in counts {
            if let Some(slot) = self.positions.iter_mut().find(|(k, _, _)| k == c) {
                slot.2 = slot.2.max(n);
            }
        }
    }

    fn prepare(&mut self) -> i64 {
        let mut width = 0;
        for (_, p, count) in &mut self.positions {
            let w = p.prepare();
            self.slots += *count;
            width += (*count * (w + self.sep.len())) as i64;
        }
        self.width = width - self.sep.len() as i64;
        self.width
    }

    fn renderer(&self, currency: &str) -> Option<&(String, Positions, usize)> {
        self.positions.iter().find(|(c, _, _)| c == currency)
    }

    fn format(&self, inv: &Inventory) -> String {
        let sorted = render_order(inv);
        if self.slots > 5 {
            let items: Vec<String> = sorted
                .iter()
                .filter_map(|p| self.renderer(&p.currency).map(|(_, r, _)| r.format(p)))
                .collect();
            return ljust(&items.join(self.sep), self.width.max(0) as usize);
        }
        let mut by_currency: Vec<&(String, Positions, usize)> = self.positions.iter().collect();
        by_currency.sort_by(|a, b| a.0.cmp(&b.0));
        let mut items = Vec::new();
        for (currency, r, count) in by_currency {
            let mine: Vec<&&Position> = sorted.iter().filter(|p| p.currency == *currency).collect();
            items.extend(mine.iter().map(|p| r.format(p)));
            items.extend(std::iter::repeat_n(
                " ".repeat(r.width),
                count.saturating_sub(mine.len()),
            ));
        }
        items.join(self.sep)
    }
}

/// The order beanquery shows an inventory's positions in: by currency, the largest number first, then those without
/// a cost, then by cost currency, the largest cost first, and the earliest date.
fn render_order(inv: &Inventory) -> Vec<&Position> {
    let mut v: Vec<&Position> = inv.iter().collect();
    v.sort_by(|a, b| {
        a.currency
            .cmp(&b.currency)
            .then_with(|| b.number.cmp_value(a.number))
            .then_with(|| match (&a.cost, &b.cost) {
                (None, None) => std::cmp::Ordering::Equal,
                (None, Some(_)) => std::cmp::Ordering::Less,
                (Some(_), None) => std::cmp::Ordering::Greater,
                (Some(x), Some(y)) => x
                    .currency
                    .cmp(&y.currency)
                    .then_with(|| y.number.cmp_value(x.number))
                    .then_with(|| x.date.cmp(&y.date)),
            })
    });
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_quotes_as_python() {
        let mut out = String::new();
        csv_row(
            ["a,b", "say \"hi\"", "x\ny", " a", ""]
                .map(String::from)
                .into_iter(),
            &mut out,
        );
        assert_eq!(out, "\"a,b\",\"say \"\"hi\"\"\",\"x\ny\", a,\r\n");
        let mut out = String::new();
        csv_row(std::iter::once(String::new()), &mut out);
        assert_eq!(out, "\"\"\r\n");
    }

    #[test]
    fn json_keeps_every_digit_and_escapes_strings() {
        let t = Table {
            columns: vec![
                ("s".into(), Type::Str),
                ("d".into(), Type::Decimal),
                ("a".into(), Type::Amount),
            ],
            rows: vec![vec![
                Value::Str("say \"hi\"\\\n\u{1}é".into()),
                Value::Decimal(Decimal::new(false, 1, 3)),
                Value::Amount(Decimal::new(true, 0, -2), "USD".into()),
            ]],
        };
        assert_eq!(
            json(&t),
            "{\"columns\":[{\"name\":\"s\",\"type\":\"str\"},{\"name\":\"d\",\"type\":\"decimal\"},\
             {\"name\":\"a\",\"type\":\"amount\"}],\"rows\":[[\"say \\\"hi\\\"\\\\\\n\\u0001é\",1E+3,\
             {\"number\":-0.00,\"currency\":\"USD\"}]]}\n"
        );
    }

    #[test]
    fn csv_without_rows_has_the_header() {
        let t = Table {
            columns: vec![("account".into(), Type::Str), ("n".into(), Type::Int)],
            rows: vec![],
        };
        assert_eq!(csv(&t, &DisplayPrecision::default()), "account,n\r\n");
        assert_eq!(text(&t, &DisplayPrecision::default()), "");
    }

    #[test]
    fn center_as_python() {
        assert_eq!(center("date", 10), "   date   ");
        assert_eq!(center("ab", 5), "  ab ");
        assert_eq!(center("abc", 6), " abc  ");
        assert_eq!(center("a", 4), " a  ");
    }

    #[test]
    fn fixed_rounds_half_even_and_keeps_the_sign_of_zero() {
        let d = |s| Decimal::from_literal(s).unwrap();
        assert_eq!(fixed(d("2.5"), 0, 3), "  2");
        assert_eq!(fixed(Decimal::new(true, 1, -3), 2, 6), " -0.00");
        assert_eq!(fixed(Decimal::new(false, 1, 2), 2, 8), "  100.00");
    }
}
