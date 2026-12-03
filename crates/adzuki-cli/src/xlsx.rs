//! `adzuki query --format xlsx`: a result as an Excel workbook (docs/query-formats.md).

use std::path::Path;

use adzuki_core::Decimal;
use adzuki_core::data::Date;
use adzuki_core::display::DisplayPrecision;
use adzuki_query::exec::Table;
use adzuki_query::{Type, Value, render};
use rust_xlsxwriter::{ExcelDateTime, Format, Workbook, Worksheet, XlsxError};

/// Writes `table` to `path`, a new file (`output::publish`): the column names in row 1, then a row per result row,
/// each value as a typed cell.
pub fn write(
    table: &Table,
    display: &DisplayPrecision,
    commas: bool,
    path: &Path,
) -> std::io::Result<()> {
    let bytes = workbook(table, display, commas).map_err(std::io::Error::other)?;
    crate::output::publish(path, &bytes)
}

fn workbook(table: &Table, display: &DisplayPrecision, commas: bool) -> Result<Vec<u8>, XlsxError> {
    let mut book = Workbook::new();
    let sheet = book.add_worksheet();
    sheet.set_name("Result")?;
    for (col, (name, _)) in table.columns.iter().enumerate() {
        sheet.write_string(0, col as u16, name)?;
    }
    let date = Format::new().set_num_format("yyyy-mm-dd");
    for (r, row) in table.rows.iter().enumerate() {
        let r = r as u32 + 1;
        for (c, (v, (_, ty))) in row.iter().zip(&table.columns).enumerate() {
            cell(sheet, r, c as u16, v, *ty, display, commas, &date)?;
        }
    }
    book.save_to_buffer()
}

#[allow(clippy::too_many_arguments)]
fn cell(
    sheet: &mut Worksheet,
    r: u32,
    c: u16,
    v: &Value,
    ty: Type,
    display: &DisplayPrecision,
    commas: bool,
    date: &Format,
) -> Result<(), XlsxError> {
    match v {
        Value::Null => {}
        Value::Bool(b) => {
            sheet.write_boolean(r, c, *b)?;
        }
        Value::Int(n) => {
            sheet.write_number(r, c, *n as f64)?;
        }
        Value::Decimal(d) => {
            let format = Format::new().set_num_format(decimals(own_digits(*d)));
            sheet.write_number_with_format(r, c, number(*d), &format)?;
        }
        Value::Amount(n, currency) => {
            let digits = display
                .most_common(currency)
                .map_or_else(|| own_digits(*n), |d| d.max(0) as usize);
            let format =
                Format::new().set_num_format(format!("{} \"{currency}\"", decimals(digits)));
            sheet.write_number_with_format(r, c, number(*n), &format)?;
        }
        Value::Date(d) => match excel_date(*d) {
            Some(x) => {
                sheet.write_datetime_with_format(r, c, &x, date)?;
            }
            // before 1900, which Excel has no dates for
            None => {
                sheet.write_string(r, c, d.to_string())?;
            }
        },
        Value::Str(s) => {
            sheet.write_string(r, c, s)?;
        }
        Value::Entry(d) => {
            sheet.write_string(r, c, adzuki_edit::print::entry(d, commas))?;
        }
        other => {
            sheet.write_string(r, c, render::cell_text(other, ty))?;
        }
    }
    Ok(())
}

/// The double closest to `d`: parsed from its exact text, which Rust rounds correctly.
fn number(d: Decimal) -> f64 {
    d.to_string().parse().unwrap_or(f64::NAN)
}

/// The decimals `d` is written with.
fn own_digits(d: Decimal) -> usize {
    (-d.exponent()).max(0) as usize
}

/// A number format with `digits` decimals: `0`, `0.00`.
fn decimals(digits: usize) -> String {
    if digits == 0 {
        "0".to_owned()
    } else {
        format!("0.{}", "0".repeat(digits))
    }
}

fn excel_date(d: Date) -> Option<ExcelDateTime> {
    if d.year < 1900 {
        return None;
    }
    ExcelDateTime::from_ymd(d.year, d.month, d.day).ok()
}
