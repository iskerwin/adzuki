//! `adzuki query --format xlsx` and Rava's downloads: a result as an Excel workbook (docs/query-formats.md).

use adzuki_core::Decimal;
use adzuki_core::data::Date;
use adzuki_core::display::DisplayPrecision;
use adzuki_query::exec::Table;
use adzuki_query::{Type, Value, render};
use rust_xlsxwriter::{
    ExcelDateTime, Format, FormatAlign, FormatBorder, Formula, Workbook, Worksheet, XlsxError,
};

/// `table` as a workbook's bytes: the column names in row 1, then a row per result row, each value as a typed cell.
pub fn workbook(
    table: &Table,
    display: &DisplayPrecision,
    commas: bool,
) -> Result<Vec<u8>, XlsxError> {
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

/// A line of a claim: its texts are cells of text, whatever they begin with.
pub struct Line {
    pub date: Date,
    /// Payee, narration, paid with, category, voucher.
    pub texts: [String; 5],
    pub amount: Decimal,
    pub currency: String,
    pub documents: String,
}

/// A claim to hand in: what it is, its lines, and a sum for each currency, which follows when a line is changed.
pub fn claim(
    name: &str,
    title: &[String],
    head: [&str; 9],
    lines: &[Line],
    total: &str,
    totals: &[(String, Decimal)],
) -> Result<Vec<u8>, XlsxError> {
    let mut book = Workbook::new();
    let sheet = book.add_worksheet();
    sheet.set_name(name)?;
    let bold = Format::new().set_bold();
    let mut r = 0;
    for (i, t) in title.iter().enumerate() {
        let plain = Format::new();
        let format = if i == 0 { &bold } else { &plain };
        sheet.write_string_with_format(r, 0, t, format)?;
        r += 1;
    }
    r += 1;
    let wrap = Format::new().set_text_wrap().set_align(FormatAlign::Top);
    let date = Format::new()
        .set_num_format("yyyy-mm-dd")
        .set_align(FormatAlign::Top);
    let money = |digits: usize| {
        Format::new()
            .set_num_format(format!("#,##{}", decimals(digits)))
            .set_align(FormatAlign::Top)
    };
    let under = bold.clone().set_border_bottom(FormatBorder::Thin);
    for (c, (h, width)) in head
        .iter()
        .zip([11, 20, 28, 14, 22, 10, 13, 9, 30])
        .enumerate()
    {
        let c = c as u16;
        let right = under.clone().set_align(FormatAlign::Right);
        sheet.write_string_with_format(r, c, *h, if c == 6 { &right } else { &under })?;
        sheet.set_column_width(c, width)?;
    }
    sheet.set_repeat_rows(r, r)?;
    let first = r + 1;
    for l in lines {
        r += 1;
        match excel_date(l.date) {
            Some(x) => sheet.write_datetime_with_format(r, 0, &x, &date)?,
            None => sheet.write_string(r, 0, l.date.to_string())?,
        };
        for (c, t) in l.texts.iter().enumerate() {
            sheet.write_string_with_format(r, c as u16 + 1, t, &wrap)?;
        }
        let digits = own_digits(l.amount).max(2);
        sheet.write_number_with_format(r, 6, number(l.amount), &money(digits))?;
        sheet.write_string_with_format(r, 7, &l.currency, &wrap)?;
        sheet.write_string_with_format(r, 8, &l.documents, &wrap)?;
    }
    let last = r;
    for (currency, n) in totals {
        r += 1;
        sheet.write_string_with_format(r, 0, total, &bold)?;
        let (a, z) = (first + 1, last + 1);
        let sum = format!("=SUMIFS(G{a}:G{z},H{a}:H{z},H{})", r + 1);
        let sum = Formula::new(sum).set_result(number(*n).to_string());
        let format = money(own_digits(*n).max(2)).set_bold();
        sheet.write_formula_with_format(r, 6, sum, &format)?;
        sheet.write_string_with_format(r, 7, currency, &bold)?;
    }
    sheet.set_landscape().set_paper_size(9);
    sheet.set_print_fit_to_pages(1, 0);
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
