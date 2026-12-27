//! An Excel workbook's sheet as rows of text, the way a CSV of it would hold them: a day as `2026-01-05`, with a time as
//! `2026-01-05 09:30:00`, a number without separators or signs of currency, a row for every row of the sheet.

use std::collections::HashMap;
use std::io::{Cursor, Read};

use adzuki_core::Date;
use roxmltree::{Document, Node};
use zip::ZipArchive;

use crate::map::looks_dated;

/// More than a statement holds: a small file may unpack to anything.
const UNPACKED: u64 = 128 * 1024 * 1024;
const CELLS: usize = 4_000_000;

/// An `.xls`, or a workbook with a password: neither is a zip.
pub const OLD: &str = "an old .xls workbook, or one with a password: save it as .xlsx without one";

/// Whether the bytes are a zip, as a workbook is.
pub fn is(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK\x03\x04")
}

/// Whether they are the container of an `.xls` or of an encrypted workbook.
pub fn is_old(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1])
}

struct Book<'a> {
    zip: ZipArchive<Cursor<&'a [u8]>>,
    left: u64,
}

impl Book<'_> {
    fn part(&mut self, name: &str) -> Result<Option<String>, String> {
        let bad = |e: &dyn std::fmt::Display| format!("{name}: {e}");
        // names are compared without case
        let mut names = self.zip.file_names().flatten();
        let found = names.find(|n| n.eq_ignore_ascii_case(name));
        let Some(found) = found.map(|n| n.into_owned()) else {
            return Ok(None);
        };
        drop(names);
        let file = self.zip.by_name(&found).map_err(|e| bad(&e))?;
        let mut bytes = Vec::new();
        file.take(self.left + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| bad(&e))?;
        let len = bytes.len() as u64;
        self.left = (self.left.checked_sub(len)).ok_or("the workbook is too large")?;
        let text = match bytes.as_slice() {
            [0xFF, 0xFE, rest @ ..] => encoding_rs::UTF_16LE.decode(rest).0.into_owned(),
            [0xFE, 0xFF, rest @ ..] => encoding_rs::UTF_16BE.decode(rest).0.into_owned(),
            _ => String::from_utf8(bytes).map_err(|e| bad(&e))?,
        };
        Ok(Some(text))
    }

    /// The parts `name` points to: their ids, kinds and names.
    fn related(&mut self, name: &str) -> Result<Vec<(String, String, String)>, String> {
        let (dir, file) = name.rsplit_once('/').unwrap_or(("", name));
        let rels = if dir.is_empty() {
            format!("_rels/{file}.rels")
        } else {
            format!("{dir}/_rels/{file}.rels")
        };
        let Some(text) = self.part(&rels)? else {
            return Ok(Vec::new());
        };
        let xml = read(&text)?;
        let all = xml.descendants().filter(|n| is_named(*n, "Relationship"));
        Ok(all
            .filter_map(|n| {
                let kind = n.attribute("Type")?.rsplit('/').next()?;
                let to = joined(dir, n.attribute("Target")?);
                Some((n.attribute("Id")?.to_owned(), kind.to_owned(), to))
            })
            .collect())
    }
}

/// `target` as a part's name: from the top when it starts with a slash, else from `dir`.
fn joined(dir: &str, target: &str) -> String {
    let (mut at, rest): (Vec<&str>, &str) = match target.strip_prefix('/') {
        Some(rest) => (Vec::new(), rest),
        None => (dir.split('/').filter(|p| !p.is_empty()).collect(), target),
    };
    for p in rest.split('/') {
        match p {
            "" | "." => {}
            ".." => drop(at.pop()),
            p => at.push(p),
        }
    }
    at.join("/")
}

fn read(text: &str) -> Result<Document<'_>, String> {
    Document::parse(text).map_err(|e| format!("not a workbook: {e}"))
}

/// Elements go by their local names: a strict workbook has other namespaces.
fn is_named(n: Node, name: &str) -> bool {
    n.is_element() && n.tag_name().name() == name
}

fn children<'a, 'i>(n: Node<'a, 'i>, name: &'static str) -> impl Iterator<Item = Node<'a, 'i>> {
    n.children().filter(move |c| is_named(*c, name))
}

fn attribute<'a>(n: Node<'a, '_>, name: &str) -> Option<&'a str> {
    n.attributes().find(|a| a.name() == name).map(|a| a.value())
}

/// The text of a shared or inline string: its runs, without the reading above them.
fn string(n: Node) -> String {
    let mut out = String::new();
    for c in n.children() {
        if is_named(c, "t") {
            out.push_str(c.text().unwrap_or(""));
        } else if is_named(c, "r") {
            children(c, "t").for_each(|t| out.push_str(t.text().unwrap_or("")));
        }
    }
    unescaped(&out)
}

/// `_x000D_`, as Excel writes what XML can't hold.
fn unescaped(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find("_x") {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let code = rest.get(2..6).filter(|_| rest.get(6..7) == Some("_"));
        let code = code.filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit()));
        match code.and_then(|h| char::from_u32(u32::from_str_radix(h, 16).ok()?)) {
            Some(c) => {
                out.push(c);
                rest = &rest[7..];
            }
            None => {
                out.push_str("_x");
                rest = &rest[2..];
            }
        }
    }
    out + rest
}

/// What a number stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shown {
    Number,
    Day,
    /// A time, with a day or without.
    Time,
    /// A length of time.
    Elapsed,
}

fn built_in(id: u32) -> Shown {
    match id {
        14..=17 | 27..=31 | 36 | 50..=54 | 57 | 58 => Shown::Day,
        18..=22 | 32..=35 | 45 | 47 | 55 | 56 => Shown::Time,
        46 => Shown::Elapsed,
        _ => Shown::Number,
    }
}

fn custom(code: &str) -> Shown {
    let (mut day, mut time, mut month) = (false, false, false);
    let mut cs = code.chars();
    while let Some(c) = cs.next() {
        match c.to_ascii_lowercase() {
            // how a negative number looks says no more
            ';' => break,
            '"' => drop(cs.by_ref().find(|c| *c == '"')),
            '\\' | '_' | '*' => drop(cs.next()),
            '[' => {
                let inside: String = cs.by_ref().take_while(|c| *c != ']').collect();
                let inside = inside.to_ascii_lowercase();
                let same = |x: char| !inside.is_empty() && inside.chars().all(|c| c == x);
                if same('h') || same('m') || same('s') {
                    return Shown::Elapsed;
                }
            }
            'y' | 'd' => day = true,
            'h' | 's' => time = true,
            'm' => month = true,
            '0' | '#' | '?' if !(day || time || month) => return Shown::Number,
            _ => {}
        }
    }
    match (day, time, month) {
        (_, true, _) => Shown::Time,
        (true, ..) | (.., true) => Shown::Day,
        _ => Shown::Number,
    }
}

/// How each cell style shows a number.
fn styles(text: &str) -> Result<Vec<Shown>, String> {
    let xml = read(text)?;
    let id = |n: Node, name: &str| attribute(n, name).and_then(|v| v.parse::<u32>().ok());
    let own: HashMap<u32, Shown> = (xml.descendants())
        .filter(|n| is_named(*n, "numFmt"))
        .filter_map(|n| Some((id(n, "numFmtId")?, custom(attribute(n, "formatCode")?))))
        .collect();
    let cells = xml.descendants().find(|n| is_named(*n, "cellXfs"));
    Ok(cells.map_or_else(Vec::new, |c| {
        let shown = |n: Node| {
            let id = id(n, "numFmtId").unwrap_or(0);
            own.get(&id).copied().unwrap_or_else(|| built_in(id))
        };
        children(c, "xf").map(shown).collect()
    }))
}

/// A number as it was typed: Excel keeps 15 digits, and what binary adds to them is dropped.
fn plain(n: f64) -> String {
    let n: f64 = format!("{n:.14e}").parse().unwrap_or(n);
    if n == 0.0 {
        return "0".into();
    }
    // never with an exponent
    n.to_string()
}

fn moment(n: f64, shown: Shown, from_1904: bool) -> Option<String> {
    if !(0.0..2_958_466.0).contains(&n) {
        return None;
    }
    let seconds = (n * 86400.0).round() as i64;
    let (days, s) = (seconds / 86400, seconds % 86400);
    let clock = format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60);
    if shown == Shown::Time && days == 0 {
        return Some(clock);
    }
    let first = if from_1904 {
        Date::new(1904, 1, 1)?
    } else {
        // Excel has a 29 February 1900
        Date::new(1899, 12, if days < 60 { 31 } else { 30 })?
    };
    let day = first.add_days(days)?;
    Some(match shown {
        Shown::Time => format!("{day} {clock}"),
        _ => day.to_string(),
    })
}

struct Look {
    strings: Vec<String>,
    styles: Vec<Shown>,
    from_1904: bool,
}

impl Look {
    fn cell(&self, c: Node) -> String {
        let value = || children(c, "v").next().and_then(|v| v.text()).unwrap_or("");
        let style = attribute(c, "s").and_then(|s| s.parse::<usize>().ok());
        let shown = style.map_or(Shown::Number, |s| {
            self.styles.get(s).copied().unwrap_or(Shown::Number)
        });
        let text = match attribute(c, "t").unwrap_or("n") {
            "s" => {
                let i = value().trim().parse::<usize>().ok();
                i.and_then(|i| self.strings.get(i).cloned())
                    .unwrap_or_default()
            }
            "inlineStr" => children(c, "is").next().map(string).unwrap_or_default(),
            "str" => unescaped(value()),
            "b" => if value().trim() == "1" {
                "TRUE"
            } else {
                "FALSE"
            }
            .to_owned(),
            "d" => {
                let v = value().trim().trim_end_matches('Z').replace('T', " ");
                match shown {
                    Shown::Day => v.get(..10).unwrap_or(&v).to_owned(),
                    _ => v,
                }
            }
            "e" => value().to_owned(),
            _ => {
                let v = value().trim();
                match v.parse::<f64>().ok().filter(|n| n.is_finite()) {
                    None => v.to_owned(),
                    Some(n) => match shown {
                        Shown::Day | Shown::Time => moment(n, shown, self.from_1904),
                        _ => None,
                    }
                    .unwrap_or_else(|| plain(n)),
                }
            }
        };
        // a line within a cell is none of the file's
        if text.contains(['\n', '\r']) {
            let lines = text.split(['\n', '\r']).filter(|l| !l.is_empty());
            return lines.collect::<Vec<_>>().join(" ");
        }
        text
    }

    fn rows(&self, xml: &Document) -> Result<Vec<Vec<String>>, String> {
        let mut out: Vec<Vec<String>> = Vec::new();
        let data = xml.descendants().find(|n| is_named(*n, "sheetData"));
        let mut cells = 0;
        for r in data.iter().flat_map(|d| children(*d, "row")) {
            let mut row: Vec<String> = Vec::new();
            for c in children(r, "c") {
                // without a place, it is the next
                let at = attribute(c, "r").and_then(column).unwrap_or(row.len());
                let text = self.cell(c);
                if text.is_empty() && at >= row.len() && attribute(c, "r").is_some() {
                    continue;
                }
                if at >= row.len() {
                    row.resize(at + 1, String::new());
                }
                row[at] = text;
            }
            cells += row.len();
            let at = attribute(r, "r").and_then(|n| n.parse::<usize>().ok());
            let at = at.map_or(out.len(), |n| n.saturating_sub(1));
            if cells > CELLS || at >= 1 << 20 {
                return Err("the sheet is too large".into());
            }
            if at >= out.len() {
                out.resize(at + 1, Vec::new());
            }
            out[at] = row;
        }
        // a row ends where its last cell does; the columns are the sheet's
        for r in &mut out {
            while r.last().is_some_and(String::is_empty) {
                r.pop();
            }
        }
        while out.last().is_some_and(Vec::is_empty) {
            out.pop();
        }
        let width = out.iter().map(Vec::len).max().unwrap_or(0);
        if width * out.len() > CELLS {
            return Err("the sheet is too large".into());
        }
        // the first column is the first with anything in it: some leave a margin
        let blank = |r: &Vec<String>| r.iter().take_while(|c| c.is_empty()).count();
        let filled = out.iter().filter(|r| !r.is_empty());
        let margin = filled.map(blank).min().unwrap_or(0);
        for r in out.iter_mut().filter(|r| !r.is_empty()) {
            r.resize(width, String::new());
            r.drain(..margin);
        }
        Ok(out)
    }
}

/// `BC12`'s column, from 0.
fn column(place: &str) -> Option<usize> {
    let letters = place.bytes().take_while(u8::is_ascii_alphabetic);
    let n = letters.take(4).fold(0, |n, b| {
        n * 26 + usize::from(b.to_ascii_uppercase() - b'A') + 1
    });
    (1..=16384).contains(&n).then(|| n - 1)
}

/// Whether there is a statement on it: a row with a day and something else.
fn has_statement(rows: &[Vec<String>]) -> bool {
    rows.iter()
        .any(|r| r.iter().filter(|c| !c.is_empty()).count() > 1 && r.iter().any(|c| looks_dated(c)))
}

/// The rows of the sheet named, or of the first one shown that has a statement on it. An empty row is an empty one; the
/// others are all as wide as the widest, from the first column with anything in it.
pub fn rows(bytes: &[u8], sheet: Option<&str>) -> Result<Vec<Vec<String>>, String> {
    if is_old(bytes) {
        return Err(OLD.into());
    }
    let zip = ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("not a workbook: {e}"))?;
    let mut book = Book {
        zip,
        left: UNPACKED,
    };
    let top = book.related("")?;
    let main = top.into_iter().find(|(_, k, _)| k == "officeDocument");
    let main = main.map_or_else(|| "xl/workbook.xml".to_owned(), |(.., to)| to);
    let text = book.part(&main)?.ok_or("not a workbook")?;
    let related = book.related(&main)?;
    let of = |kind: &str| related.iter().find(|(_, k, _)| k == kind).map(|r| &*r.2);

    let xml = read(&text)?;
    let from_1904 = xml.descendants().any(|n| {
        is_named(n, "workbookPr") && matches!(attribute(n, "date1904"), Some("1" | "true"))
    });
    let mut sheets = Vec::new();
    for n in xml.descendants().filter(|n| is_named(*n, "sheet")) {
        let name = attribute(n, "name").unwrap_or("");
        // `r:id`, whatever the prefix
        let id = n.attributes().find(|a| a.name() == "id").map(|a| a.value());
        let part = related.iter().find(|(i, ..)| Some(&**i) == id);
        let shown = attribute(n, "state").unwrap_or("visible") == "visible";
        let wanted = sheet.map_or(shown, |s| s == name);
        if let (Some((_, kind, part)), true) = (part, wanted)
            && kind == "worksheet"
        {
            sheets.push(part.as_str());
        }
    }
    if sheets.is_empty() {
        return Err(sheet.map_or("a workbook with no sheet".to_owned(), |s| {
            format!("no sheet {s:?}")
        }));
    }
    let strings = match of("sharedStrings").map(|p| book.part(p)).transpose()? {
        Some(Some(text)) => {
            let xml = read(&text)?;
            children(xml.root_element(), "si").map(string).collect()
        }
        _ => Vec::new(),
    };
    let look = Look {
        strings,
        styles: match of("styles").map(|p| book.part(p)).transpose()? {
            Some(Some(text)) => styles(&text)?,
            _ => Vec::new(),
        },
        from_1904,
    };
    let mut first = None;
    for part in sheets {
        let text = book.part(part)?.ok_or_else(|| format!("no {part}"))?;
        let rows = look.rows(&read(&text)?)?;
        if sheet.is_some() || has_statement(&rows) {
            return Ok(rows);
        }
        first = first.or(Some(rows));
    }
    Ok(first.unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

    /// A workbook of these parts, stored under `xl/` with the relations they need.
    fn workbook(attributes: &str, sheets: &[(&str, &str, &str)], more: &[(&str, &str)]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let mut put = |name: &str, text: &str| {
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        };
        let rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
        put(
            "_rels/.rels",
            &format!(
                r#"<Relationships><Relationship Id="a" Type="{rel}/officeDocument" Target="/xl/workbook.xml"/></Relationships>"#
            ),
        );
        let mut named = String::new();
        let mut rels = String::new();
        for (i, (name, state, data)) in sheets.iter().enumerate() {
            named += &format!(r#"<sheet name="{name}" sheetId="{i}" {state} r:id="s{i}"/>"#);
            // a name from the top, and one from where the workbook is
            let to = if i % 2 == 0 { "/xl/" } else { "./" };
            rels += &format!(
                r#"<Relationship Id="s{i}" Type="{rel}/worksheet" Target="{to}sheets/{i}.xml"/>"#
            );
            put(
                &format!("xl/sheets/{i}.xml"),
                &format!(
                    "<x:worksheet xmlns:x=\"u\"><x:sheetData>{data}</x:sheetData></x:worksheet>"
                ),
            );
        }
        for (name, text) in more {
            rels +=
                &format!(r#"<Relationship Id="{name}" Type="{rel}/{name}" Target="{name}.xml"/>"#);
            put(&format!("xl/{name}.xml"), text);
        }
        put(
            "xl/workbook.xml",
            &format!(
                r#"<workbook xmlns:r="{rel}"><workbookPr {attributes}/><sheets>{named}</sheets></workbook>"#
            ),
        );
        put(
            "xl/_rels/workbook.xml.rels",
            &format!("<Relationships>{rels}</Relationships>"),
        );
        zip.finish().unwrap().into_inner()
    }

    const STYLES: &str = r#"<styleSheet><numFmts><numFmt numFmtId="164" formatCode="yyyy&quot;年&quot;m&quot;月&quot;d&quot;日&quot;;@"/><numFmt numFmtId="165" formatCode="[$-804]yyyy/m/d h:mm"/><numFmt numFmtId="166" formatCode="[Red]&quot;USD &quot;#,##0.00_);\-0.00"/><numFmt numFmtId="167" formatCode="[h]:mm"/></numFmts><cellStyleXfs><xf numFmtId="14"/></cellStyleXfs><cellXfs><xf/><xf numFmtId="14"/><xf numFmtId="164"/><xf numFmtId="165"/><xf numFmtId="166"/><xf numFmtId="167"/><xf numFmtId="20"/><xf numFmtId="31"/></cellXfs></styleSheet>"#;

    #[test]
    fn cells_as_a_csv_would_have_them() {
        let data = concat!(
            // no places: one after another
            r#"<x:row><x:c t="inlineStr"><x:is><x:t>top</x:t></x:is></x:c><x:c><x:v>2</x:v></x:c></x:row>"#,
            // the third row is missing
            r#"<x:row r="2"/><x:row r="4"><x:c r="A4" s="1"><x:v>46027</x:v></x:c><x:c r="C4" t="s"><x:v>0</x:v></x:c>"#,
            r#"<x:c r="D4"><x:v>12.300000000000001</x:v></x:c><x:c r="AA4" s="1"/></x:row>"#,
            r#"<x:row r="5"><x:c r="A5" s="2"><x:v>46028.75</x:v></x:c><x:c r="B5" s="3"><x:v>46028</x:v></x:c>"#,
            r#"<x:c r="C5" t="str"><x:f>A1</x:f><x:v>a_x000A_b</x:v></x:c><x:c r="D5" s="4"><x:v>-1.0000000000000001E-5</x:v></x:c>"#,
            r#"<x:c r="E5" t="b"><x:v>1</x:v></x:c><x:c r="F5" s="5"><x:v>1.5</x:v></x:c><x:c r="G5" s="6"><x:v>0.39583333333333331</x:v></x:c><x:c r="H5" s="7"><x:v>46028</x:v></x:c></x:row>"#,
        );
        let shared = r#"<sst><si><r><t>two </t></r><r><t>runs</t></r><rPh sb="0" eb="1"><t>no</t></rPh></si></sst>"#;
        let b = workbook(
            "",
            &[("S", "", data)],
            &[("styles", STYLES), ("sharedStrings", shared)],
        );
        let all = rows(&b, None).unwrap();
        assert_eq!(all[0][..3], ["top", "2", ""]);
        assert!(all[1].is_empty() && all[2].is_empty());
        assert_eq!(all[3][..4], ["2026-01-05", "", "two runs", "12.3"]);
        assert_eq!(
            all[4],
            [
                "2026-01-06",
                "2026-01-06 00:00:00",
                "a b",
                "-0.00001",
                "TRUE",
                "1.5",
                "09:30:00",
                "2026-01-06"
            ]
        );
    }

    #[test]
    fn days_from_1904_and_before_march_1900() {
        let cell = |n: &str| format!(r#"<x:row><x:c s="1"><x:v>{n}</x:v></x:c></x:row>"#);
        let of = |attributes: &str, n: &str| {
            let b = workbook(attributes, &[("S", "", &cell(n))], &[("styles", STYLES)]);
            rows(&b, None).unwrap()[0][0].clone()
        };
        assert_eq!(of(r#"date1904="1""#, "44565"), "2026-01-05");
        assert_eq!(of("", "1"), "1900-01-01");
        assert_eq!(of("", "61"), "1900-03-01");
        // no day at all
        assert_eq!(of("", "-3"), "-3");
    }

    #[test]
    fn the_sheet_with_the_statement() {
        let row = |a: &str, b: &str| {
            format!("<x:row><x:c t=\"str\"><x:v>{a}</x:v></x:c><x:c><x:v>{b}</x:v></x:c></x:row>")
        };
        let (cover, old, new) = (
            row("Notes", "1"),
            row("2025-01-01", "5"),
            row("2026-01-01", "7"),
        );
        let b = workbook(
            "",
            &[
                ("Cover", "", &cover),
                ("Old", "state=\"hidden\"", &old),
                ("New", "", &new),
            ],
            &[],
        );
        assert_eq!(rows(&b, None).unwrap()[0], ["2026-01-01", "7"]);
        assert_eq!(rows(&b, Some("Old")).unwrap()[0], ["2025-01-01", "5"]);
        assert_eq!(rows(&b, Some("x")).unwrap_err(), "no sheet \"x\"");
        let old = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1, 0, 0];
        assert_eq!(rows(&old, None).unwrap_err(), OLD);
        assert!(rows(b"PK\x03\x04 cut", None).is_err());
    }
}
