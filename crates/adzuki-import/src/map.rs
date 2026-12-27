//! A CSV statement or a workbook nobody has described yet: what its columns seem to be, and the `[[importer]]` table that says so
//! once each has been settled.

use std::collections::HashMap;
use std::fmt::Write as _;

use adzuki_core::pystr::strip;
use adzuki_core::pytime::strptime;

use crate::text::{decode, rows};
use crate::xlsx;

/// What a column is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    None,
    Date,
    Payee,
    Narration,
    /// An amount with its sign, or one whose direction another column says.
    Amount,
    /// What went out, without a sign.
    Out,
    In,
    Direction,
    Currency,
    Balance,
}

impl Role {
    pub const ALL: [(&'static str, Self); 10] = [
        ("", Self::None),
        ("date", Self::Date),
        ("payee", Self::Payee),
        ("narration", Self::Narration),
        ("amount", Self::Amount),
        ("out", Self::Out),
        ("in", Self::In),
        ("direction", Self::Direction),
        ("currency", Self::Currency),
        ("balance", Self::Balance),
    ];

    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.iter().find(|(n, _)| *n == name).map(|(_, r)| *r)
    }

    pub fn name(self) -> &'static str {
        let all = Self::ALL.iter().find(|(_, r)| *r == self);
        all.map_or("", |(n, _)| n)
    }
}

/// How the file is laid out.
pub struct Sheet {
    /// The encoding and the delimiter of a text; none is a workbook's.
    pub text: Option<(&'static str, char)>,
    /// The lines before the columns' names, or before the first row where they have none.
    pub skip: usize,
    pub header: bool,
    pub names: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

/// Runs of digits and of letters, each one sign: `2026-01-05 9:30` is `9-9-9 9:9`.
fn shape(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        let c = match c {
            '0'..='9' => '9',
            c if c.is_ascii_alphabetic() => 'a',
            c => c,
        };
        if !(matches!(c, '9' | 'a') && out.ends_with(c)) {
            out.push(c);
        }
    }
    out
}

/// A cell's day and its time of day: their shapes, and where the time starts.
fn dated(s: &str) -> Option<(String, &'static str, &str)> {
    let s = strip(s);
    if s.len() < 6 || s.len() > 40 {
        return None;
    }
    let whole = shape(s);
    let mut day = whole.as_str();
    let mut time = "";
    for (t, format) in [
        (" 9:9:9.9", " %H:%M:%S.%f"),
        (" 9:9:9", " %H:%M:%S"),
        (" 9:9", " %H:%M"),
        ("9:9:9", "T%H:%M:%S"),
    ] {
        if let Some(d) = whole.strip_suffix(t) {
            // `9T9:9:9`: the letter between the two
            match format.strip_prefix('T') {
                Some(_) => match d.strip_suffix('a').filter(|_| s.contains('T')) {
                    Some(d) => (day, time) = (d, format),
                    None => continue,
                },
                None => (day, time) = (d, format),
            }
            break;
        }
    }
    let at = match time.chars().next() {
        Some(c) => s.rfind(c)?,
        None => s.len(),
    };
    let text = &s[..at];
    let known = match day {
        "9-9-9" | "9/9/9" | "9.9.9" | "9年9月9日" | "9 a 9" | "9-a-9" | "a 9, 9" => true,
        "9" => text.len() == 8 && (text.starts_with("19") || text.starts_with("20")),
        _ => false,
    };
    known.then(|| (day.to_owned(), time, text))
}

/// Whether a cell seems to hold a day, in whatever order it is written.
pub fn looks_dated(s: &str) -> bool {
    dated(s).is_some()
}

/// How days like these are written, the likeliest first: more than one when the month and the day could be either.
pub fn formats<'a>(cells: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let all: Vec<_> = cells.into_iter().filter_map(dated).collect();
    let mut counts: HashMap<(&str, &str), usize> = HashMap::new();
    for (day, time, _) in &all {
        *counts.entry((day, time)).or_default() += 1;
    }
    let Some(((day, time), _)) = counts.into_iter().max_by_key(|(k, n)| (*n, *k)) else {
        return Vec::new();
    };
    let days: Vec<&str> = (all.iter())
        .filter(|(d, t, _)| (d.as_str(), *t) == (day, time))
        .map(|(_, _, s)| *s)
        .collect();
    let orders: Vec<String> = match day {
        "9年9月9日" => vec!["%Y年%m月%d日".into()],
        "9" => vec!["%Y%m%d".into()],
        "9 a 9" => ["%d %b %Y", "%d %B %Y", "%d %b %y"].map(Into::into).into(),
        "9-a-9" => ["%d-%b-%Y", "%d-%B-%Y", "%d-%b-%y"].map(Into::into).into(),
        "a 9, 9" => ["%b %d, %Y", "%B %d, %Y"].map(Into::into).into(),
        _ => {
            let sep = &day[1..2];
            ["%Y %m %d", "%d %m %Y", "%m %d %Y", "%d %m %y", "%m %d %y"]
                .iter()
                .map(|f| f.replace(' ', sep))
                .collect()
        }
    };
    let numbers = |s: &str| -> Vec<u32> {
        s.split(|c: char| !c.is_ascii_digit())
            .filter_map(|n| n.parse().ok())
            .collect()
    };
    let fits = |f: &String| {
        // the order alone rules most out, without making a pattern for each cell
        let four = |s: &str| s.split(|c: char| !c.is_ascii_digit()).any(|n| n.len() == 4);
        let month = match f.get(..2) {
            Some("%d") if !f.contains("%b") && !f.contains("%B") => Some(1),
            Some("%m") => Some(0),
            _ => None,
        };
        let quick = |s: &&str| {
            (day.contains('a') || day == "9" || f.contains("%Y") == four(s))
                && month.is_none_or(|i| numbers(s).get(i).is_some_and(|m| *m <= 12))
        };
        days.iter().all(quick) && days.iter().take(20).all(|s| strptime(s, f).is_some())
    };
    orders.into_iter().filter(fits).map(|f| f + time).collect()
}

/// A number as statements write it, with a currency's sign or name, separators and brackets.
fn numeric(s: &str) -> bool {
    let s = strip(s);
    let digits = s.bytes().filter(u8::is_ascii_digit).count();
    // a card's or an order's number is no amount
    (1..=12).contains(&digits)
        && s.chars().all(|c| {
            c.is_ascii_digit() || c.is_ascii_uppercase() || " ,.'()+-−–¥￥$€£\u{a0}".contains(c)
        })
        && !looks_dated(s)
}

/// The way a word points: out (`Some(true)`), in, or neither.
pub fn way(word: &str) -> Option<bool> {
    let w = word.to_lowercase();
    let has = |all: &[&str]| all.iter().any(|x| w.contains(x));
    let is = |all: &[&str]| all.contains(&w.as_str());
    let out = has(&["支", "借方", "转出", "debit", "withdraw", "paid out"])
        || is(&["借", "出", "out", "dr", "d", "-"]);
    let into = has(&["收", "贷方", "转入", "credit", "deposit", "paid in"])
        || is(&["贷", "入", "in", "cr", "c", "+"]);
    (out != into).then_some(out)
}

const HEADERS: usize = 60;

fn has_day(r: &[String]) -> bool {
    r.iter().any(|c| looks_dated(c))
}

impl Sheet {
    /// `header` is the line of the columns' names, from 1, when it was said.
    pub fn read(bytes: &[u8], header: Option<usize>) -> Result<Self, String> {
        if xlsx::is_old(bytes) {
            return Err(xlsx::OLD.into());
        }
        if xlsx::is(bytes) {
            let all = xlsx::rows(bytes, None)?;
            let at = Self::top(&all, all.len(), header)?;
            return Ok(Self::from(None, at, all.into_iter().skip(at)));
        }
        let known = ["utf-8-sig", "gb18030", "latin-1"];
        let mut read = known
            .iter()
            .filter_map(|e| Some((*e, decode(bytes, e).ok()?)));
        let (encoding, text) = read.next().ok_or("not a text")?;
        if text.contains('\0') {
            return Err("not a text".into());
        }
        let lines: Vec<&str> = text.split_inclusive('\n').collect();
        let split = |l: &str, d: char| rows([l], d, '"').pop().unwrap_or_default();
        let near = &lines[..lines.len().min(HEADERS)];
        // the one that makes the most lines alike
        let alike = |d: char| {
            let mut counts: HashMap<usize, usize> = HashMap::new();
            for n in near.iter().map(|l| split(l, d).len()).filter(|n| *n > 1) {
                *counts.entry(n).or_default() += 1;
            }
            // of two that make as many alike, the one with more columns: a tab may end each number
            counts.into_iter().map(|(n, lines)| (lines, n)).max()
        };
        let delimiter = [',', '|', '\t', ';'].into_iter().max_by_key(|d| alike(*d));
        let delimiter = delimiter.unwrap_or(',');
        let near: Vec<_> = near.iter().map(|l| split(l, delimiter)).collect();
        let at = Self::top(&near, lines.len(), header)?;
        let table = rows(lines[at..].iter().copied(), delimiter, '"').into_iter();
        Ok(Self::from(Some((encoding, delimiter)), at, table))
    }

    /// The row the table starts at, from 0, of the first ones of `count`.
    fn top(all: &[Vec<String>], count: usize, header: Option<usize>) -> Result<usize, String> {
        if let Some(n) = header {
            let last = count.checked_sub(1).ok_or("an empty file")?;
            return Ok(n.saturating_sub(1).min(last));
        }
        let near = &all[..all.len().min(HEADERS)];
        let full = |r: &[String]| r.iter().filter(|c| !strip(c).is_empty()).count();
        // names stand right above the first row
        let first = near.iter().position(|r| full(r) > 1 && has_day(r));
        let first = first.ok_or("no line with a day in it")?;
        let above = (0..first).rev().find(|i| full(&near[*i]) > 0);
        let names = |i: &usize| full(&near[*i]) > 1 && !near[*i].iter().any(|c| numeric(c));
        Ok(above.filter(names).unwrap_or(first))
    }

    fn from(
        text: Option<(&'static str, char)>,
        skip: usize,
        table: impl Iterator<Item = Vec<String>>,
    ) -> Self {
        let mut table = table.peekable();
        let named = table.next_if(|r| !has_day(r));
        let header = named.is_some();
        let names = named.unwrap_or_default();
        Self {
            text,
            skip,
            header,
            names: names.iter().map(|c| strip(c).to_owned()).collect(),
            rows: table.filter(|r| !r.is_empty()).collect(),
        }
    }

    pub fn width(&self) -> usize {
        // a line of notes may have more commas than there are columns
        let dated = self
            .rows
            .iter()
            .filter(|r| r.iter().any(|c| looks_dated(c)));
        let most = dated.map(Vec::len).max().unwrap_or(0);
        self.names.len().max(most)
    }

    /// The cells of a column that hold something, in the rows with a day in them.
    pub fn cells(&self, i: usize) -> impl Iterator<Item = &str> {
        let rows = self
            .rows
            .iter()
            .filter(|r| r.iter().any(|c| looks_dated(c)));
        rows.filter_map(move |r| r.get(i))
            .map(|c| strip(c))
            .filter(|c| !c.is_empty())
    }

    /// The words of a column that says which way an amount goes; none when there are too many.
    pub fn words(&self, i: usize) -> Vec<String> {
        let mut all: Vec<String> = Vec::new();
        for c in self.cells(i) {
            if !all.iter().any(|x| x == c) {
                all.push(c.to_owned());
            }
            if all.len() > 12 {
                return Vec::new();
            }
        }
        all
    }

    /// What each column seems to be.
    pub fn roles(&self) -> Vec<Role> {
        let width = self.width();
        let mut out = vec![Role::None; width];
        let name = |i: usize| {
            self.names
                .get(i)
                .map_or(String::new(), |n| n.to_lowercase())
        };
        let most = |i: usize, f: fn(&str) -> bool| {
            let (mut yes, mut all) = (0, 0);
            for c in self.cells(i) {
                all += 1;
                yes += usize::from(f(c));
            }
            all > 0 && yes * 10 >= all * 9
        };
        let named = |i: usize, all: &[&str]| all.iter().any(|w| name(i).contains(w));
        let take = |out: &mut Vec<Role>, role: Role, fits: &dyn Fn(usize) -> bool| {
            let i = (0..width).find(|i| out[*i] == Role::None && fits(*i));
            if let Some(i) = i {
                out[i] = role;
            }
            i.is_some()
        };
        let who = [
            "对方",
            "商户",
            "商家",
            "收款人",
            "户名",
            "payee",
            "merchant",
            "counterparty",
            "beneficiary",
            "name",
        ];
        let what = [
            "摘要",
            "说明",
            "商品",
            "用途",
            "附言",
            "备注",
            "description",
            "narration",
            "memo",
            "details",
            "particulars",
            "text",
            "reference",
        ];
        take(&mut out, Role::Date, &|i| most(i, looks_dated));
        let number = |i: usize| most(i, numeric);
        let balance = ["余额", "结余", "balance"];
        take(&mut out, Role::Balance, &|i| {
            number(i) && named(i, &balance)
        });
        // nothing may have come in at all
        let empty = |i: usize| self.cells(i).next().is_none();
        let sided = |i: usize, side: bool| (number(i) || empty(i)) && way(&name(i)) == Some(side);
        let spent = take(&mut out, Role::Out, &|i| sided(i, true));
        let received = take(&mut out, Role::In, &|i| sided(i, false));
        if !(spent && received) {
            for r in &mut out {
                if matches!(r, Role::Out | Role::In) {
                    *r = Role::None;
                }
            }
            let amount = ["金额", "amount", "sum", "value"];
            let _ = take(&mut out, Role::Amount, &|i| number(i) && named(i, &amount))
                || take(&mut out, Role::Amount, &|i| {
                    number(i) && self.cells(i).any(|c| c.contains(['.', ',']))
                })
                || take(&mut out, Role::Amount, &number);
            // when every amount has a sign, or one does, it says the way itself
            let at = out.iter().position(|r| *r == Role::Amount);
            let signed = at.is_some_and(|i| self.cells(i).any(|c| c.contains(['-', '−', '('])));
            let says = |i: usize, share: usize| {
                let words = self.words(i);
                let ways = words.iter().filter(|w| way(w).is_some()).count();
                !signed
                    && !number(i)
                    && (1..=8).contains(&words.len())
                    && ways * share >= words.len()
            };
            // its name says so, or nearly every word in it does: what was bought may have one by chance
            let ways = [
                "收/支",
                "收支",
                "借/贷",
                "借贷",
                "方向",
                "direction",
                "debit/credit",
                "dr/cr",
            ];
            let _ = take(&mut out, Role::Direction, &|i| {
                named(i, &ways) && says(i, 8)
            }) || take(&mut out, Role::Direction, &|i| {
                let of_names = named(i, &who) || named(i, &what);
                !of_names && says(i, 2)
            });
        }
        let ccy = |c: &str| c.len() == 3 && c.bytes().all(|b| b.is_ascii_uppercase());
        take(&mut out, Role::Currency, &|i| most(i, ccy));
        let account = ["账号", "帐号", "卡号", "account", "iban", "number"];
        take(&mut out, Role::Payee, &|i| {
            named(i, &who) && !named(i, &account) && !number(i)
        });
        for w in what {
            if take(&mut out, Role::Narration, &|i| {
                name(i).contains(w) && !number(i)
            }) {
                break;
            }
        }
        out
    }

    /// The column as the configuration names it.
    fn column(&self, i: usize) -> String {
        let name = self.names.get(i).filter(|n| !n.is_empty());
        let once = |n: &&String| self.names.iter().filter(|x| x == n).count() == 1;
        name.filter(once).map_or(i.to_string(), |n| quoted(n))
    }

    /// The substitutions that leave a plain number.
    fn subs(&self, i: usize) -> String {
        let cents = |c: &str, sep: char| {
            let tail = c.rsplit(sep).next().unwrap_or("");
            let digits = tail.bytes().take_while(u8::is_ascii_digit).count();
            c.contains(sep) && (1..=2).contains(&digits)
        };
        let comma = self.cells(i).any(|c| cents(c, ',')) && !self.cells(i).any(|c| cents(c, '.'));
        let mut all = vec![
            ("[−–]", "-"),
            (r"^[^0-9]*\((.*)\)[^0-9]*$", "-$1"),
            (if comma { "[^0-9,-]" } else { "[^0-9.-]" }, ""),
            ("^(.+)-$", "-$1"),
        ];
        if comma {
            all.push((",", "."));
        }
        let one = |(a, b): &(&str, &str)| format!("[{}, {}]", quoted(a), quoted(b));
        all.iter().map(one).collect::<Vec<_>>().join(", ")
    }
}

/// What was settled about a statement.
pub struct Mapping {
    pub name: String,
    pub files: String,
    pub account: String,
    pub currency: String,
    pub roles: Vec<Role>,
    /// The way its days are written.
    pub date: String,
    /// The direction column's words for what went out and what came in; a row with any other is passed over.
    pub out: Vec<String>,
    pub into: Vec<String>,
}

/// A TOML string.
fn quoted(s: &str) -> String {
    toml::Value::String(s.to_owned()).to_string()
}

fn list(all: &[String]) -> String {
    let all: Vec<String> = all.iter().map(|s| quoted(s)).collect();
    format!("[{}]", all.join(", "))
}

impl Mapping {
    /// The importer's table.
    pub fn block(&self, sheet: &Sheet) -> String {
        let mut s = String::from("[[importer]]\n");
        let mut line = |k: &str, v: String| {
            let _ = writeln!(s, "{k} = {v}");
        };
        line("name", quoted(&self.name));
        if sheet.text.is_none() {
            line("format", quoted("xlsx"));
        }
        line("files", quoted(&self.files));
        line("account", quoted(&self.account));
        line("currency", quoted(&self.currency));
        if let Some((encoding, _)) = sheet.text {
            line("encoding", quoted(encoding));
        }
        if sheet.skip > 0 {
            line("skip_lines", sheet.skip.to_string());
        }
        if !sheet.header {
            line("header", "false".into());
        }
        if let Some((_, delimiter)) = sheet.text.filter(|(_, d)| *d != ',') {
            line("delimiter", quoted(&delimiter.to_string()));
        }
        line("comments", quoted(""));
        line("skip_undated", "true".into());
        s.push_str("[importer.columns]\n");
        let of = |role: Role| {
            (0..self.roles.len())
                .filter(move |i| self.roles[*i] == role)
                .collect::<Vec<_>>()
        };
        let mut line = |k: &str, v: String| {
            let _ = writeln!(s, "{k} = {v}");
        };
        for i in of(Role::Date).into_iter().take(1) {
            let format = quoted(&self.date);
            line(
                "date",
                format!("{{ column = {}, format = {format} }}", sheet.column(i)),
            );
        }
        for (key, role) in [
            ("amount", Role::Amount),
            ("out", Role::Out),
            ("in", Role::In),
            ("balance", Role::Balance),
        ] {
            for i in of(role).into_iter().take(1) {
                line(
                    key,
                    format!(
                        "{{ column = {}, subs = [{}] }}",
                        sheet.column(i),
                        sheet.subs(i)
                    ),
                );
            }
        }
        for i in of(Role::Direction).into_iter().take(1) {
            let (out, into) = (list(&self.out), list(&self.into));
            line(
                "direction",
                format!(
                    "{{ column = {}, out = {out}, in = {into} }}",
                    sheet.column(i)
                ),
            );
        }
        let said: Vec<String> = of(Role::Narration)
            .into_iter()
            .map(|i| sheet.column(i))
            .collect();
        line(
            "narration",
            format!("{{ columns = [{}] }}", said.join(", ")),
        );
        for (key, role) in [("payee", Role::Payee), ("currency", Role::Currency)] {
            for i in of(role).into_iter().take(1) {
                line(key, format!("{{ column = {} }}", sheet.column(i)));
            }
        }
        s
    }
}

/// The names of statements like this one: its digits may be others next time.
pub fn like(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        match c {
            '0'..='9' if out.ends_with('*') => {}
            '0'..='9' => out.push('*'),
            '[' | '?' | '*' => {
                let _ = write!(out, "[{c}]");
            }
            c => out.push(c),
        }
    }
    // `2026-01-05`, and what stands between two of its numbers
    while let Some(i) = ["*-*", "*_*", "*.*", "* *"]
        .iter()
        .find_map(|p| out.find(p))
    {
        out.replace_range(i..i + 3, "*");
    }
    out
}
