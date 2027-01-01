//! Plain tables: a query's result, and the lists of prices, events, documents, options and errors.

use adzuki_core::Decimal;
use adzuki_query::exec::Table;
use adzuki_query::{Type, Value, render};
use adzuki_report::inventory::Totals;

use crate::journal::Text;
use crate::money::brief;
use crate::page::{Amount, Rows};

pub struct Grid {
    /// What the styles and the script know it by.
    pub class: &'static str,
    pub columns: Vec<Head>,
    pub rows: Vec<Line>,
}

pub struct Head {
    pub key: String,
    pub name: String,
    /// Whether it holds numbers, which stand on the right.
    pub number: bool,
}

pub struct Line {
    pub name: String,
    pub cells: Vec<Cell>,
}

#[derive(Default)]
pub struct Cell {
    pub text: Vec<Text>,
    pub amounts: Vec<Amount>,
    /// A number without a currency, exactly and as shown.
    pub number: Option<(String, String)>,
    /// `good` or `bad`; or `same`, which a narrow window leaves out: it says again how much there is.
    pub tone: &'static str,
    /// What the page says for the account that `text` names in full, as a downloaded table does.
    pub label: String,
}

impl Cell {
    pub fn text(s: impl Into<String>) -> Self {
        Self::link(s, None)
    }

    pub fn link(s: impl Into<String>, href: Option<String>) -> Self {
        Self {
            text: vec![Text {
                text: s.into(),
                href,
            }],
            ..Self::default()
        }
    }

    pub fn number(exact: impl ToString, shown: impl Into<String>) -> Self {
        Self {
            number: Some((exact.to_string(), shown.into())),
            ..Self::default()
        }
    }
}

pub fn head(key: &str, name: &str, number: bool) -> Head {
    Head {
        key: key.to_owned(),
        name: name.to_owned(),
        number,
    }
}

/// How much of each currency a value holds, whatever its lots.
pub fn held(v: &Value) -> Totals {
    let mut t = Totals::default();
    match v {
        Value::Amount(n, c) => t.add(c, *n),
        Value::Position(p) => t.add(&p.currency, p.number),
        Value::Inventory(i) => i.iter().for_each(|p| t.add(&p.currency, p.number)),
        _ => {}
    }
    t
}

fn cell(rows: &Rows, v: &Value, ty: Type) -> Cell {
    match v {
        Value::Null => Cell::default(),
        Value::Decimal(n) => Cell::number(n, brief(*n)),
        Value::Int(n) => Cell::number(n, n.to_string()),
        Value::Str(s) => Cell::link(s, rows.href(s)),
        Value::Amount(n, c) => Cell {
            amounts: vec![rows.named(*n, c)],
            ..Cell::default()
        },
        Value::Position(p) => {
            let cost = p.cost.clone().map(Value::Cost);
            Cell {
                amounts: vec![rows.named(p.number, &p.currency)],
                ..cost.map_or_else(Cell::default, |c| {
                    Cell::text(format!("{{{}}}", render::cell_text(&c, Type::Cost)))
                })
            }
        }
        Value::Inventory(_) => Cell {
            amounts: held(v).iter().map(|(c, n)| rows.named(*n, c)).collect(),
            ..Cell::default()
        },
        Value::Set(items) => Cell::text(items.join(", ")),
        other => Cell::text(render::cell_text(other, ty)),
    }
}

/// A query's result, up to `most` of its rows.
pub fn of(rows: &Rows, t: &Table, most: usize) -> Grid {
    let number = |ty: Type| {
        matches!(
            ty,
            Type::Decimal | Type::Int | Type::Amount | Type::Position | Type::Inventory
        )
    };
    Grid {
        class: "result",
        columns: t
            .columns
            .iter()
            .map(|(name, ty)| head(name, name, number(*ty)))
            .collect(),
        rows: t
            .rows
            .iter()
            .take(most)
            .map(|r| Line {
                name: match r.first() {
                    Some(Value::Str(s)) => s.clone(),
                    Some(Value::Date(d)) => d.to_string(),
                    _ => String::new(),
                },
                cells: r
                    .iter()
                    .zip(&t.columns)
                    .map(|(v, (_, ty))| cell(rows, v, *ty))
                    .collect(),
            })
            .collect(),
    }
}

/// Amounts with a sign, green when they are more than nothing.
pub fn signed(rows: &Rows, t: &Totals) -> Cell {
    let amounts: Vec<Amount> = t
        .iter()
        .filter(|(_, n)| !n.is_zero())
        .map(|(c, n)| Amount {
            text: rows.signed(*n, c),
            ..rows.named(*n, c)
        })
        .collect();
    Cell {
        tone: amounts.first().map_or("", |a| tone(a.exact)),
        amounts,
        ..Cell::default()
    }
}

pub fn tone(n: Decimal) -> &'static str {
    match n {
        n if n.is_zero() => "",
        n if n.is_sign_negative() => "bad",
        _ => "good",
    }
}
