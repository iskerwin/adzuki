//! Reading a journal's text, as the tool it was written for does.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use adzuki_core::data::Date;
use adzuki_engine::{FileSource, FsSource};
use regex::{Regex, RegexBuilder};

use crate::{
    Account, Amount, Assertion, At, Cost, Dialect, Item, Journal, Lot, Posting, Real, Res, Rule,
    Transaction, number, refuse,
};

pub(crate) fn read(path: &str, dialect: Dialect) -> Res<Journal> {
    let mut r = Reader {
        dialect,
        journal: Journal {
            dialect,
            items: Vec::new(),
            accounts: Vec::new(),
            commodities: Vec::new(),
            told: Vec::new(),
        },
        styles: HashMap::new(),
        symbols: HashMap::new(),
        payees: Vec::new(),
        unknown: Vec::new(),
        bucket: None,
        aliases: Vec::new(),
        open: Vec::new(),
        places: Vec::new(),
        at: At {
            file: path.into(),
            line: 0,
        },
    };
    let path = std::path::absolute(path).unwrap_or_else(|_| PathBuf::from(path));
    r.file(&path, &mut Scope::default())?;
    Ok(r.journal)
}

/// What holds for the rest of a file and the files it includes.
#[derive(Clone, Default)]
struct Scope {
    aliases: Vec<Alias>,
    /// What `apply` opened, innermost last.
    applied: Vec<Applied>,
    year: Option<i64>,
    commodity: Option<String>,
    mark: Option<char>,
}

#[derive(Clone)]
enum Applied {
    Account(String),
    Tag(String),
    Year(Option<i64>),
    Other,
}

impl Applied {
    fn word(&self) -> &'static str {
        match self {
            Self::Account(_) => "account",
            Self::Tag(_) => "tag",
            Self::Year(_) => "year",
            Self::Other => "fixed",
        }
    }
}

#[derive(Clone)]
enum Alias {
    Name(String, String),
    Pattern(Regex, String),
}

/// How a commodity is written, so far.
#[derive(Clone, Copy, Default)]
struct Style {
    /// hledger: the declared decimal mark.
    mark: Option<char>,
    /// ledger: written with a decimal comma.
    comma: bool,
    /// ledger: the most decimal places seen.
    places: u32,
    /// ledger: declared, so what is seen no longer counts.
    fixed: bool,
}

struct Reader {
    dialect: Dialect,
    journal: Journal,
    styles: HashMap<String, Style>,
    /// Other names of commodities.
    symbols: HashMap<String, String>,
    payees: Vec<(Regex, String)>,
    /// ledger's `payee` under an account: what `Unknown` stands for.
    unknown: Vec<(Regex, String)>,
    bucket: Option<String>,
    /// ledger's, which hold for all that follows.
    aliases: Vec<Alias>,
    /// The files being read.
    open: Vec<PathBuf>,
    /// The decimal places written in this transaction, by commodity.
    places: Vec<(String, u32)>,
    at: At,
}

/// A worked-out expression.
struct Value {
    q: adzuki_core::Decimal,
    c: String,
    places: u32,
    rounded: bool,
}

struct Text<'a> {
    s: &'a str,
}

impl<'a> Text<'a> {
    fn space(&mut self) -> &mut Self {
        self.s = self.s.trim_start();
        self
    }
    fn peek(&self) -> Option<char> {
        self.s.chars().next()
    }
    fn eat(&mut self, w: &str) -> bool {
        match self.s.strip_prefix(w) {
            Some(rest) => {
                self.s = rest;
                true
            }
            None => false,
        }
    }
    fn take(&mut self, n: usize) -> &'a str {
        let (a, b) = self.s.split_at(n);
        self.s = b;
        a
    }
    fn until(&mut self, end: &str) -> Option<&'a str> {
        let i = self.s.find(end)?;
        let a = &self.s[..i];
        self.s = &self.s[i + end.len()..];
        Some(a)
    }
}

fn blank(line: &str) -> bool {
    line.trim().is_empty()
}

fn indented(line: &str) -> bool {
    line.starts_with([' ', '\t']) && !blank(line)
}

/// The first word, and what follows it.
fn word(s: &str) -> (&str, &str) {
    let s = s.trim();
    s.split_once(char::is_whitespace)
        .map_or((s, ""), |(a, b)| (a, b.trim()))
}

/// Without a comment that stands after two spaces or a tab.
fn uncommented(s: &str) -> (&str, Option<&str>) {
    for (i, _) in s.match_indices(';') {
        let before = &s[..i];
        if i == 0 || before.ends_with("  ") || before.ends_with('\t') {
            return (before.trim(), Some(s[i + 1..].trim()));
        }
    }
    (s.trim(), None)
}

impl Reader {
    fn no<T>(&self, why: impl Into<String>) -> Res<T> {
        refuse(&self.at, why)
    }

    fn hledger(&self) -> bool {
        self.dialect == Dialect::Hledger
    }

    fn tell(&mut self, what: impl Into<String>) {
        self.journal.told.push((self.at.clone(), what.into()));
    }

    fn file(&mut self, path: &Path, scope: &mut Scope) -> Res<()> {
        let name: Rc<str> = path.to_string_lossy().into();
        if self.open.iter().any(|p| p == path) {
            return self.no(format!("{name} includes itself"));
        }
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(e) => return self.no(format!("{name}: {e}")),
        };
        let Ok(text) = String::from_utf8(bytes) else {
            return self.no(format!("{name} isn't UTF-8"));
        };
        self.open.push(path.to_owned());
        let before = self.at.clone();
        let text = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
        let lines: Vec<&str> = text.lines().collect();
        let mut i = 0;
        while i < lines.len() {
            self.at = At {
                file: name.clone(),
                line: i + 1,
            };
            let mut end = i + 1;
            if !blank(lines[i]) {
                while end < lines.len() && indented(lines[end]) {
                    end += 1;
                }
                end = self.entry(&lines, i, end, scope)?;
            }
            i = end;
        }
        self.at = before;
        self.open.pop();
        Ok(())
    }

    /// The entry at `lines[i]`, whose indented lines end before `end`. Returns where the next one may begin.
    fn entry(&mut self, lines: &[&str], i: usize, end: usize, scope: &mut Scope) -> Res<usize> {
        let line = lines[i];
        let first = line.chars().next().unwrap_or(' ');
        let marks = if self.hledger() { ";#*" } else { ";#%|*" };
        if marks.contains(first) {
            let t = line.trim_start_matches(first).trim();
            self.journal.items.push(Item::Comment(t.to_owned()));
            // an indented line after a comment stands alone
            return Ok(i + 1);
        }
        if first.is_whitespace() {
            if let Some(t) = line.trim().strip_prefix(';') {
                self.journal.items.push(Item::Comment(t.trim().to_owned()));
                return Ok(i + 1);
            }
            return self.no("an indented line belongs to nothing");
        }
        let block = &lines[i..end];
        if first.is_ascii_digit() {
            self.transaction(block, scope)?;
            return Ok(end);
        }
        match first {
            '~' => {
                self.left("periodic transaction", block);
                return Ok(end);
            }
            '=' if self.hledger() => {
                self.left("auto posting rule", block);
                return Ok(end);
            }
            '=' => {
                self.rule(block, scope)?;
                return Ok(end);
            }
            '-' if line.starts_with("--") && self.hledger() => {
                self.tell("an option in the journal does nothing in hledger");
                return Ok(end);
            }
            '-' if line.starts_with("--") => {
                return self.no("options in the journal aren't read");
            }
            _ => {}
        }
        let line = line.trim_start_matches(['!', '@']);
        let (key, rest) = word(line);
        self.directive(key, rest, lines, i, end, scope)
    }

    fn left(&mut self, what: &'static str, block: &[&str]) {
        self.journal.items.push(Item::Left(
            what,
            block.iter().map(|l| l.trim_end().to_owned()).collect(),
        ));
    }

    fn directive(
        &mut self,
        key: &str,
        rest: &str,
        lines: &[&str],
        i: usize,
        end: usize,
        scope: &mut Scope,
    ) -> Res<usize> {
        let block = &lines[i..end];
        match key {
            "comment" | "test" => {
                let mut text = Vec::new();
                for (n, l) in lines.iter().enumerate().skip(i + 1) {
                    let l = l.trim_end();
                    if l == "end comment" || (!self.hledger() && l.starts_with("end ")) {
                        self.comments(text);
                        return Ok(n + 1);
                    }
                    text.push(l);
                }
                self.comments(text);
                return Ok(lines.len());
            }
            "P" => self.price(rest, scope)?,
            "account" => self.account(rest, block, scope)?,
            "commodity" => self.commodity(rest, block, scope)?,
            "include" => self.include(rest, scope)?,
            "alias" => self.alias(rest, scope)?,
            "decimal-mark" if self.hledger() => match rest.chars().next() {
                Some(c @ ('.' | ',')) => scope.mark = Some(c),
                _ => return self.no("decimal-mark takes . or ,"),
            },
            "D" => {
                let (text, _) = uncommented(rest);
                let c = self.style(text, scope)?;
                if self.hledger() {
                    scope.commodity = Some(c);
                }
            }
            "Y" | "year" => scope.year = Some(self.year(rest)?),
            _ if key.starts_with('Y') && key[1..].parse::<i64>().is_ok() => {
                scope.year = Some(self.year(&key[1..])?);
            }
            "apply" => {
                let (what, arg) = word(rest);
                let applied = match what {
                    "account" => Applied::Account(arg.to_owned()),
                    "tag" => {
                        if self.hledger() {
                            self.tell("`apply tag` does nothing in hledger");
                        }
                        Applied::Tag(arg.to_owned())
                    }
                    "year" => Applied::Year(scope.year.replace(self.year(arg)?)),
                    "fixed" | "rate" => {
                        self.tell("fixed rates aren't kept: prices will follow the market");
                        Applied::Other
                    }
                    _ => return self.no(format!("`apply {what}` isn't read")),
                };
                scope.applied.push(applied);
            }
            "end" => self.end(rest, scope)?,
            "bucket" | "A" => {
                if self.hledger() {
                    self.tell(format!("`{key}` does nothing in hledger"));
                } else {
                    self.bucket = Some(self.named(rest, scope)?);
                }
            }
            "payee" => {
                let (name, _) = uncommented(rest);
                let name = name.trim_matches('"').to_owned();
                if !self.hledger() {
                    for l in &block[1..] {
                        match word(l) {
                            ("alias", p) => {
                                let p = self.pattern(p)?;
                                self.payees.push((p, name.clone()));
                            }
                            (w, _) if w.starts_with(';') => {}
                            (w, _) => return self.no(format!("`{w}` under a payee isn't read")),
                        }
                    }
                }
            }
            // declarations, which only stricter checks use
            "tag" | "N" => {}
            "C" if self.hledger() => self.tell("`C` does nothing in hledger"),
            "assert" | "check" | "define" | "def" | "eval" | "expr" | "value" | "python"
            | "capture" => {
                if key == "capture" && !self.hledger() {
                    return self.no("`capture` isn't read: use `alias`");
                }
                self.left("directive", block);
            }
            _ => return self.no(format!("`{key}` isn't read")),
        }
        Ok(end)
    }

    fn comments(&mut self, text: Vec<&str>) {
        let text = text.into_iter().map(|t| Item::Comment(t.to_owned()));
        self.journal.items.extend(text);
    }

    fn end(&mut self, rest: &str, scope: &mut Scope) -> Res<()> {
        let rest = rest.strip_prefix("apply").map_or(rest, str::trim);
        if rest == "aliases" && self.hledger() {
            scope.aliases.clear();
            return Ok(());
        }
        let Some(last) = scope.applied.pop() else {
            return self.no("`end` has nothing to end");
        };
        if !rest.is_empty() && rest != last.word() && !(rest == "rate" && last.word() == "fixed") {
            return self.no(format!("`end {rest}` ends an `apply {}`", last.word()));
        }
        if let Applied::Year(y) = last {
            scope.year = y;
        }
        Ok(())
    }

    fn year(&self, s: &str) -> Res<i64> {
        match word(s).0.parse::<i64>() {
            Ok(y) if (1000..=9999).contains(&y) => Ok(y),
            _ => self.no(format!("{s:?} isn't a year")),
        }
    }

    fn pattern(&self, s: &str) -> Res<Regex> {
        RegexBuilder::new(s)
            .case_insensitive(true)
            .build()
            .or_else(|_| self.no(format!("the pattern {s:?} isn't read")))
    }

    fn alias(&mut self, rest: &str, scope: &mut Scope) -> Res<()> {
        let a = if let Some(p) = rest.strip_prefix('/').filter(|_| self.hledger()) {
            let mut close = None;
            for (i, _) in p.match_indices('/') {
                if !p[..i].ends_with('\\') {
                    close = Some(i);
                    break;
                }
            }
            let Some((pattern, with)) = close.and_then(|i| {
                Some((
                    &p[..i],
                    p[i + 1..].trim_start().strip_prefix('=')?.trim_start(),
                ))
            }) else {
                return self.no("the alias has no replacement");
            };
            let mut to = String::new();
            let mut chars = with.chars().peekable();
            while let Some(c) = chars.next() {
                match (c, chars.peek()) {
                    ('\\', Some(d)) if d.is_ascii_digit() => {
                        to += &format!("${{{d}}}");
                        chars.next();
                    }
                    ('$', _) => to += "$$",
                    _ => to.push(c),
                }
            }
            Alias::Pattern(self.pattern(&pattern.replace("\\/", "/"))?, to)
        } else {
            let Some((old, new)) = rest.split_once('=') else {
                return self.no("the alias has no replacement");
            };
            Alias::Name(old.trim().to_owned(), new.trim().to_owned())
        };
        if self.hledger() {
            scope.aliases.push(a);
        } else {
            let Alias::Name(old, new) = a else {
                return self.no("the alias isn't read");
            };
            let new = prefixed(&new, scope);
            self.add_alias(old, new);
        }
        Ok(())
    }

    fn add_alias(&mut self, old: String, new: String) {
        self.aliases
            .retain(|a| !matches!(a, Alias::Name(o, _) if *o == old));
        self.aliases.push(Alias::Name(old, new));
    }

    /// The account that `name` stands for here.
    fn named(&self, name: &str, scope: &Scope) -> Res<String> {
        let name = name.trim();
        if name.contains('\t') {
            return self.no(format!(
                "the account {name:?} has a tab in it: hledger needs two spaces after an account"
            ));
        }
        let name = if self.hledger() {
            let mut name = prefixed(name, scope);
            for a in scope.aliases.iter().rev() {
                name = match a {
                    Alias::Name(old, new) => renamed(&name, old, new).unwrap_or(name),
                    Alias::Pattern(p, with) => p.replace_all(&name, with.as_str()).into_owned(),
                };
            }
            name
        } else {
            self.expanded(name).unwrap_or_else(|| prefixed(name, scope))
        };
        if name.is_empty() || name.split(':').any(|p| p.trim().is_empty()) {
            return self.no(format!("the account {name:?} has an empty part"));
        }
        Ok(name)
    }

    /// What ledger's alias for a whole account, or else for its first part, makes of it. Aliases of aliases are only
    /// followed with an option of ledger's.
    fn expanded(&self, name: &str) -> Option<String> {
        let to = |n: &str| {
            self.aliases.iter().find_map(|a| match a {
                Alias::Name(old, new) if old == n => Some(new.clone()),
                _ => None,
            })
        };
        to(name).or_else(|| {
            let (head, tail) = name.split_once(':')?;
            to(head).map(|new| format!("{new}:{tail}"))
        })
    }

    fn account(&mut self, rest: &str, block: &[&str], scope: &mut Scope) -> Res<()> {
        let (name, note) = uncommented(rest);
        let name = self.named(name, scope)?;
        let mut a = Account {
            name: name.clone(),
            kind: None,
            notes: Vec::new(),
        };
        let mut aliases = Vec::new();
        for l in note
            .into_iter()
            .chain(block[1..].iter().filter_map(|l| l.trim().strip_prefix(';')))
        {
            if self.hledger() {
                for (k, v) in tags(l) {
                    match k.as_str() {
                        "type" => a.kind = kind(&v),
                        "alias" => aliases.push(v),
                        _ => {}
                    }
                }
            }
            a.notes.push(l.trim().to_owned());
        }
        for l in block[1..].iter().filter(|l| !l.trim().starts_with(';')) {
            let (key, v) = word(l);
            match key {
                "alias" => aliases.push(v.to_owned()),
                "note" => a.notes.push(v.to_owned()),
                _ if self.hledger() => {}
                "payee" => {
                    let p = self.pattern(v)?;
                    self.unknown.push((p, name.clone()));
                }
                "default" => self.bucket = Some(name.clone()),
                _ => self.tell(format!("`{key}` under the account {name} isn't kept")),
            }
        }
        for old in aliases {
            if self.hledger() {
                scope.aliases.push(Alias::Name(old, name.clone()));
            } else {
                self.add_alias(old, name.clone());
            }
        }
        match self.journal.accounts.iter_mut().find(|x| x.name == name) {
            Some(x) => {
                x.kind = a.kind.or(x.kind);
                x.notes.extend(a.notes);
            }
            None => self.journal.accounts.push(a),
        }
        Ok(())
    }

    fn commodity(&mut self, rest: &str, block: &[&str], scope: &Scope) -> Res<()> {
        let (text, note) = uncommented(rest);
        let has_number = !text.starts_with('"') && text.contains(|c: char| c.is_ascii_digit())
            || text.starts_with('"') && text.rsplit('"').next().is_some_and(|t| !t.is_empty());
        let name = if has_number {
            self.style(text, scope)?
        } else {
            let mut t = Text { s: text };
            self.symbol(&mut t)?
        };
        let mut notes: Vec<String> = note.into_iter().map(str::to_owned).collect();
        for l in &block[1..] {
            let (key, v) = word(l);
            match key {
                "format" => {
                    let c = self.style(uncommented(v).0, scope)?;
                    if c != name {
                        return self.no(format!("the format is of {c:?}, not {name:?}"));
                    }
                }
                "alias" if !self.hledger() => {
                    self.symbols
                        .insert(v.trim_matches('"').to_owned(), name.clone());
                }
                "note" => notes.push(v.to_owned()),
                k if k.starts_with(';') => {
                    notes.push(l.trim().trim_start_matches(';').trim().to_owned());
                }
                "nomarket" | "default" => {}
                _ if self.hledger() => {}
                _ => self.tell(format!("`{key}` under the commodity {name} isn't kept")),
            }
        }
        if self.hledger() {
            for (k, v) in notes.iter().flat_map(|n| tags(n)) {
                match k.as_str() {
                    "lots" => {
                        return self.no(
                            "hledger chooses this commodity's lots itself (`lots:`): run `hledger print -x --lots`, \
                             and convert that",
                        );
                    }
                    "alias" => {
                        return self.no(format!("the commodity alias {v:?} isn't read"));
                    }
                    _ => {}
                }
            }
        }
        match (self.journal.commodities.iter_mut()).find(|c| c.0 == name) {
            Some(c) => c.1.extend(notes),
            None => self.journal.commodities.push((name, notes)),
        }
        Ok(())
    }

    /// Learns how a commodity is written from a sample amount; gives the commodity.
    fn style(&mut self, sample: &str, scope: &Scope) -> Res<String> {
        let mut t = Text { s: sample };
        let digits: String = sample.split('"').step_by(2).flat_map(str::chars).collect();
        let v = self.amount(&mut t, scope, !self.hledger())?;
        if self.hledger() {
            let last = digits.rfind(['.', ',']);
            let mark = last.and_then(|i| digits[i..].chars().next());
            // one that comes twice only groups digits
            if let Some(m) = mark.filter(|m| digits.matches(*m).count() == 1) {
                self.styles.entry(v.c.clone()).or_default().mark = Some(m);
            }
        } else {
            let s = self.styles.entry(v.c.clone()).or_default();
            s.places = v.places;
            s.fixed = true;
        }
        self.places.clear();
        Ok(v.c)
    }

    fn include(&mut self, rest: &str, scope: &mut Scope) -> Res<()> {
        let name = rest.trim().trim_matches('"');
        let extension = Path::new(name).extension().and_then(|e| e.to_str());
        let other = ["csv", "tsv", "ssv", "rules", "timeclock", "timedot"];
        let prefix = name.split_once(':').map(|(p, _)| p);
        if extension.is_some_and(|e| other.contains(&e)) || prefix.is_some() {
            return self.no(format!("{name} isn't a journal: only journals are read"));
        }
        let full = if let Some(rest) = name.strip_prefix("~/") {
            let Some(home) = std::env::var_os("HOME") else {
                return self.no("there is no home folder");
            };
            Path::new(&home).join(rest)
        } else {
            let here = self
                .open
                .last()
                .and_then(|p| p.parent())
                .unwrap_or(Path::new("/"));
            here.join(name)
        };
        let full = full.to_string_lossy().into_owned();
        let full = adzuki_core::path::normalize(&full);
        let mut files = if !self.hledger() {
            self.matching(&full)?
        } else if full.contains(['*', '?', '[']) {
            // `**.journal` is any depth to hledger
            let full = match full.rsplit_once('/') {
                Some((up, name)) if name.starts_with("**") => format!("{up}/**/{}", &name[1..]),
                _ => full,
            };
            match FsSource.glob(&full) {
                Ok(f) => f,
                Err(e) => return self.no(format!("{name}: {e:?}")),
            }
        } else {
            vec![full]
        };
        files.sort();
        files.retain(|f| {
            Path::new(f).is_file() && self.open.last().is_none_or(|o| o != Path::new(f))
        });
        if files.is_empty() {
            return self.no(format!("{name} isn't there"));
        }
        for f in files {
            let mut inside = scope.clone();
            self.file(Path::new(&f), &mut inside)?;
            if !self.hledger() {
                // ledger has one year for all files
                scope.year = inside.year;
            }
        }
        Ok(())
    }

    /// The files ledger includes for a path: only the name can be a pattern, of which `*` takes hidden files too.
    fn matching(&self, full: &str) -> Res<Vec<String>> {
        let (up, name) = full.rsplit_once('/').unwrap_or(("", full));
        let mut p = String::from("(?i)^");
        let mut chars = name.chars();
        while let Some(c) = chars.next() {
            match c {
                '?' => p.push('.'),
                '*' => p += ".*",
                '[' => {
                    p.push('[');
                    p.extend(chars.by_ref().take_while(|c| *c != ']'));
                    p.push(']');
                }
                c => p += &regex::escape(&c.to_string()),
            }
        }
        let p = self.pattern(&(p + "$"))?;
        let files = std::fs::read_dir(format!("{up}/"))
            .into_iter()
            .flatten()
            .flatten();
        Ok(files
            .filter_map(|f| f.file_name().into_string().ok())
            .filter(|f| p.is_match(f))
            .map(|f| format!("{up}/{f}"))
            .collect())
    }

    fn date(&self, s: &str, year: Option<i64>) -> Res<Date> {
        let parts: Vec<&str> = s.split(['-', '/', '.']).collect();
        let n: Option<Vec<i64>> = parts
            .iter()
            .map(|p| {
                p.parse()
                    .ok()
                    .filter(|_| p.bytes().all(|b| b.is_ascii_digit()))
            })
            .collect();
        let date = match n.as_deref() {
            Some(&[y, m, d]) if y >= 1000 => Date::new(y, m, d),
            // two digits of a year, which only ledger takes
            Some(&[y, m, d]) if !self.hledger() && parts[0].len() == 2 => {
                Date::new(if y < 69 { 2000 + y } else { 1900 + y }, m, d)
            }
            Some(&[m, d]) => match year {
                Some(y) => Date::new(y, m, d),
                None => return self.no(format!("the date {s} has no year, and no `Y` gives one")),
            },
            _ => None,
        };
        match date {
            Some(d) => Ok(d),
            None => self.no(format!("{s:?} isn't a date")),
        }
    }

    fn price(&mut self, rest: &str, scope: &Scope) -> Res<()> {
        let (d, mut rest) = word(rest);
        let date = self.date(d, scope.year)?;
        let (time, after) = word(rest);
        if time.contains(':') && time.starts_with(|c: char| c.is_ascii_digit()) {
            rest = after;
        }
        let mut t = Text { s: rest };
        let commodity = self.symbol(&mut t)?;
        let v = self.amount(t.space(), scope, false)?;
        let rest = t.s.trim();
        if !rest.is_empty() && !rest.starts_with([';', '#']) {
            return self.no(format!("{rest:?} follows the price"));
        }
        self.places.clear();
        self.journal.items.push(Item::Price {
            date,
            commodity,
            amount: Amount { q: v.q, c: v.c },
        });
        Ok(())
    }

    fn symbol(&self, t: &mut Text) -> Res<String> {
        if t.eat("\"") {
            return match t.until("\"") {
                Some(s) => Ok(self.symbols.get(s).cloned().unwrap_or_else(|| s.to_owned())),
                None => self.no("a commodity's quote isn't closed"),
            };
        }
        let stops: &[char] = if self.hledger() {
            &[
                '-', '+', '.', ',', ';', '@', '*', '"', '{', '}', '=', '(', ')', '/', '[', ']',
            ]
        } else {
            &[
                '!', '&', '(', ')', '*', '+', ',', '-', '.', '/', ':', ';', '<', '=', '>', '?',
                '@', '[', ']', '^', '{', '|', '}', '~', '"',
            ]
        };
        let n = (t.s)
            .find(|c: char| c.is_whitespace() || c.is_ascii_digit() || stops.contains(&c))
            .unwrap_or(t.s.len());
        let s = t.take(n);
        Ok(self.symbols.get(s).cloned().unwrap_or_else(|| s.to_owned()))
    }

    /// The digits and marks of a number.
    fn digits<'a>(&self, t: &mut Text<'a>) -> &'a str {
        let mut end = 0;
        let chars: Vec<(usize, char)> = t.s.char_indices().collect();
        let digit = |k: usize| chars.get(k).is_some_and(|c| c.1.is_ascii_digit());
        let mut k = 0;
        while let Some(&(i, c)) = chars.get(k) {
            let part = if self.hledger() {
                c.is_ascii_digit()
                    || ".,".contains(c)
                    || (k > 0 && digit(k + 1) && ("'_".contains(c) || c.is_whitespace()))
            } else {
                c.is_ascii_digit() || ".,".contains(c)
            };
            if !part {
                break;
            }
            k += 1;
            end = i + c.len_utf8();
        }
        if self.hledger() && t.s[end..].starts_with(['e', 'E']) {
            let sign = usize::from(chars.get(k + 1).is_some_and(|c| "+-".contains(c.1)));
            if digit(k + 1 + sign) {
                k += 1 + sign;
                while digit(k) {
                    k += 1;
                }
                end = chars.get(k).map_or(t.s.len(), |c| c.0);
            }
        }
        if !self.hledger() {
            end = t.s[..end].trim_end_matches(['.', ',']).len();
        }
        t.take(end)
    }

    /// One amount. `counts` says that it shows how its commodity is written.
    fn amount(&mut self, t: &mut Text, scope: &Scope, counts: bool) -> Res<Value> {
        let start = t.space().s;
        let sign = |t: &mut Text| {
            if t.eat("-") {
                t.space();
                Some(true)
            } else if t.s.starts_with('+') {
                t.eat("+");
                t.space();
                Some(false)
            } else {
                None
            }
        };
        let mut negative = sign(t);
        let number_first = t
            .peek()
            .is_some_and(|c| c.is_ascii_digit() || ".,".contains(c));
        let (digits, c);
        if number_first {
            digits = self.digits(t);
            let mut after = Text { s: t.s };
            c = self.symbol(after.space())?;
            if !c.is_empty() || after.s.len() < t.s.trim_start().len() {
                t.s = after.s;
            }
        } else {
            c = self.symbol(t)?;
            t.space();
            if let Some(n) = sign(t) {
                negative = Some(negative.unwrap_or(false) ^ n);
            }
            digits = self.digits(t);
        }
        if !digits.bytes().any(|b| b.is_ascii_digit()) {
            return self.no(format!("{:?} isn't an amount", start.trim()));
        }
        let style = self.styles.entry(c.clone()).or_default();
        let read = match self.dialect {
            Dialect::Hledger => {
                // a number with no commodity will get the default one, and is written as that is
                let mark = scope.mark.or(style.mark).or_else(|| {
                    let d = scope.commodity.as_ref().filter(|_| c.is_empty())?;
                    self.styles.get(d)?.mark
                });
                number::hledger(digits, mark)
            }
            Dialect::Ledger => {
                let mut comma = style.comma;
                let r = number::ledger(digits, &mut comma);
                if counts && !style.fixed {
                    style.comma = comma;
                }
                r
            }
        };
        let q = match read {
            Ok(q) => q,
            Err(why) => return self.no(why),
        };
        let places = q.exponent().min(0).unsigned_abs();
        if counts && !self.hledger() {
            let style = self.styles.entry(c.clone()).or_default();
            if !style.fixed {
                style.places = style.places.max(places);
            }
        }
        Ok(Value {
            q: if negative == Some(true) { -q } else { q },
            c,
            places,
            rounded: false,
        })
    }

    /// `+` and `-` over [`Self::product`]s.
    fn sum(&mut self, t: &mut Text, scope: &Scope, counts: bool) -> Res<Value> {
        let mut a = self.product(t, scope, counts)?;
        loop {
            t.space();
            let minus = match t.peek() {
                Some('+') => false,
                Some('-') => true,
                _ => return Ok(a),
            };
            t.take(1);
            let b = self.product(t, scope, counts)?;
            if a.c.is_empty() {
                a.c.clone_from(&b.c);
            }
            if !b.c.is_empty() && a.c != b.c {
                return self.no(format!("{} and {} can't be added", a.c, b.c));
            }
            a.q = if minus { a.q - b.q } else { a.q + b.q };
            a.places = a.places.max(b.places);
            a.rounded |= b.rounded;
        }
    }

    fn product(&mut self, t: &mut Text, scope: &Scope, counts: bool) -> Res<Value> {
        let mut a = self.factor(t, scope, counts)?;
        loop {
            t.space();
            let divide = match t.peek() {
                Some('*') => false,
                Some('/') => true,
                _ => return Ok(a),
            };
            t.take(1);
            let b = self.factor(t, scope, counts)?;
            if !a.c.is_empty() && !b.c.is_empty() {
                return self.no("two amounts can't be multiplied or divided");
            }
            if a.c.is_empty() {
                a.places = b.places;
            }
            a.q = if divide {
                let Ok(q) = a.q.checked_div(b.q) else {
                    return self.no("something is divided by zero");
                };
                if !self.hledger() && q * b.q != a.q {
                    return self
                        .no("this division has no end, and ledger rounds only what it shows");
                }
                q
            } else {
                a.q * b.q
            };
            if a.c.is_empty() {
                a.c = b.c;
            }
            a.rounded = true;
        }
    }

    fn factor(&mut self, t: &mut Text, scope: &Scope, counts: bool) -> Res<Value> {
        t.space();
        let mut rest = Text { s: t.s };
        let minus = rest.eat("-");
        if rest.space().eat("(") {
            t.s = rest.s;
            let mut v = self.sum(t, scope, counts)?;
            if !t.space().eat(")") {
                return self
                    .no("a parenthesis isn't closed, or the expression isn't plain arithmetic");
            }
            if minus {
                v.q = -v.q;
            }
            return Ok(v);
        }
        self.amount(t, scope, counts)
    }

    /// An amount or arithmetic, where the tool takes both.
    fn value(&mut self, t: &mut Text, scope: &Scope, counts: bool) -> Res<Value> {
        let mut v = if self.hledger() {
            self.sum(t, scope, counts)?
        } else if t.space().s.starts_with('(') {
            // amounts in an expression don't show how they are written
            self.factor(t, scope, false)?
        } else {
            self.amount(t, scope, counts)?
        };
        if v.c.is_empty()
            && let Some(d) = &scope.commodity
        {
            v.c.clone_from(d);
        }
        Ok(v)
    }

    fn place(&mut self, c: &str, places: u32) {
        match self.places.iter_mut().find(|p| p.0 == c) {
            Some(p) => p.1 = p.1.max(places),
            None => self.places.push((c.to_owned(), places)),
        }
    }

    /// `@ PRICE` and its kin, if one is next.
    fn cost(&mut self, t: &mut Text, scope: &Scope) -> Res<Option<Cost>> {
        let total = if t.space().eat("(@@)") || t.eat("@@") {
            true
        } else if t.eat("(@)") || t.eat("@") {
            false
        } else {
            return Ok(None);
        };
        if t.space().eat("=") {
            if self.hledger() {
                return self.no("hledger has no fixed prices");
            }
            self.tell("a fixed price isn't kept as fixed: it will follow the market");
        }
        let v = self.value(t, scope, false)?;
        if v.q.is_sign_negative() && !v.q.is_zero() {
            return self.no("negative prices aren't read");
        }
        let a = Amount {
            q: v.q.abs(),
            c: v.c,
        };
        Ok(Some(if total { Cost::Total(a) } else { Cost::Unit(a) }))
    }

    fn lot(&mut self, t: &mut Text, scope: &Scope) -> Res<Option<Lot>> {
        let mut lot = Lot::default();
        let mut any = false;
        loop {
            t.space();
            if t.s.starts_with("(@") {
                break;
            }
            if t.eat("{") {
                any = true;
                let total = t.eat("{");
                let Some(inside) = t.until(if total { "}}" } else { "}" }) else {
                    return self.no("a lot's brace isn't closed");
                };
                let mut inside = Text { s: inside.trim() };
                if inside.eat("=") {
                    if self.hledger() {
                        return self.no("hledger has no fixed prices");
                    }
                    self.tell("a fixed price isn't kept as fixed: it will follow the market");
                }
                if self.hledger() {
                    // {DATE, "LABEL", COST}
                    let head = inside.s.split(',').next().unwrap_or("").trim();
                    if head.len() == 10 && head.as_bytes()[4] == b'-' {
                        lot.date = Some(self.date(head, None)?);
                        inside.take(inside.s.find(',').map_or(inside.s.len(), |i| i + 1));
                    }
                    if inside.space().eat("\"") {
                        lot.label = inside.until("\"").map(str::to_owned);
                        inside.space().eat(",");
                    }
                }
                if !inside.space().s.is_empty() {
                    let mut v = self.amount(&mut inside, scope, false)?;
                    if v.c.is_empty() {
                        v.c = scope.commodity.clone().unwrap_or_default();
                    }
                    if !inside.s.trim().is_empty() || (v.q.is_sign_negative() && !v.q.is_zero()) {
                        return self.no("the lot's cost isn't read");
                    }
                    let a = Amount {
                        q: v.q.abs(),
                        c: v.c,
                    };
                    lot.price = Some(if total { Cost::Total(a) } else { Cost::Unit(a) });
                }
            } else if t.eat("[") {
                any = true;
                let Some(d) = t.until("]") else {
                    return self.no("a lot's date isn't closed");
                };
                lot.date = Some(self.date(d.trim(), scope.year)?);
            } else if t.eat("((") {
                return self.no("a lot's valuation expression isn't read");
            } else if t.eat("(") {
                any = true;
                let Some(l) = t.until(")") else {
                    return self.no("a lot's note isn't closed");
                };
                lot.label = Some(l.trim_matches('"').to_owned());
            } else {
                break;
            }
        }
        if !any {
            return Ok(None);
        }
        if lot.price.is_none() {
            if self.hledger() {
                return self.no(
                    "the lot's cost isn't written, so hledger looks for it: run `hledger print -x --lots`, and convert \
                     that",
                );
            }
            // to ledger these are only remarks
            self.tell("a lot's date or note without its cost isn't kept");
            return Ok(None);
        }
        Ok(Some(lot))
    }

    fn transaction(&mut self, block: &[&str], scope: &Scope) -> Res<()> {
        self.places.clear();
        let at = self.at.clone();
        let line = block[0];
        let n = line.find(char::is_whitespace).unwrap_or(line.len());
        // hledger's comment may follow the date at once
        let n = line[..n].find(';').unwrap_or(n);
        let (dates, mut rest) = (&line[..n], line[n..].trim());
        let (d, d2) = dates
            .split_once('=')
            .map_or((dates, None), |(a, b)| (a, Some(b)));
        let date = self.date(d, scope.year)?;
        let date2 = match d2 {
            Some(s) => Some(self.date(s, Some(i64::from(date.year)))?),
            None => None,
        };
        let mut flag = None;
        if let Some(f) = rest.chars().next().filter(|c| "*!".contains(*c)) {
            flag = Some(f);
            rest = rest[1..].trim_start();
        }
        let mut code = "";
        if let Some(r) = rest.strip_prefix('(')
            && let Some((c, r)) = r.split_once(')')
        {
            (code, rest) = (c, r.trim_start());
        }
        let (text, note) = if self.hledger() {
            let (a, b) = rest
                .split_once(';')
                .map_or((rest, None), |(a, b)| (a, Some(b)));
            (a.trim(), b.map(str::trim))
        } else {
            uncommented(rest)
        };
        let (payee, text) = match text.split_once('|').filter(|_| self.hledger()) {
            Some((p, n)) => (Some(p.trim().to_owned()), n.trim().to_owned()),
            None => (None, text.to_owned()),
        };
        let text = match self.payees.iter().find(|p| p.0.is_match(&text)) {
            Some((_, name)) => name.clone(),
            None => text,
        };
        let mut x = Transaction {
            at: at.clone(),
            date,
            date2,
            flag,
            code: code.to_owned(),
            payee,
            text,
            notes: note.into_iter().map(str::to_owned).collect(),
            postings: Vec::new(),
            places: Vec::new(),
        };
        for (i, l) in block.iter().enumerate().skip(1) {
            self.at.line = at.line + i;
            let l = l.trim();
            if let Some(note) = l.strip_prefix(';') {
                let note = note.trim().to_owned();
                match x.postings.last_mut() {
                    Some(p) => p.notes.push(note),
                    None => x.notes.push(note),
                }
                continue;
            }
            if !self.hledger() && ["assert", "check", "expr"].contains(&word(l).0) {
                self.tell(format!("`{}` in a transaction isn't kept", word(l).0));
                continue;
            }
            let p = self.posting(l, &x.text, scope)?;
            x.postings.push(p);
        }
        self.at = at;
        if !self.hledger() {
            for a in &scope.applied {
                if let Applied::Tag(t) = a {
                    let bare = !t.contains(':');
                    x.notes
                        .push(if bare { format!(":{t}:") } else { t.clone() });
                }
            }
            if let (Some(b), [p]) = (&self.bucket, &x.postings[..])
                && p.real != Real::Free
            {
                let mut p = p.clone();
                p.account.clone_from(b);
                p.real = Real::Yes;
                (p.amount, p.price, p.lot, p.assertion) = (None, None, None, None);
                p.notes.clear();
                x.postings.push(p);
            }
            if x.notes.iter().any(|n| bracketed(n, false).is_some()) {
                return self.no("a date in a transaction's note isn't read: write it as the date");
            }
        }
        for p in &mut x.postings {
            p.date = self.own_date(&p.notes, x.date)?;
        }
        x.places = std::mem::take(&mut self.places);
        if !self.hledger() {
            // every commodity in it, as widely as it has been written so far
            let names = x.postings.iter().flat_map(|p| {
                let lot = p.lot.as_ref().and_then(|l| l.price.as_ref());
                (p.amount.iter().map(|a| a.c.clone()))
                    .chain(p.assertion.iter().map(|a| a.amount.c.clone()))
                    .chain(
                        [&p.price, &lot.cloned()]
                            .into_iter()
                            .flatten()
                            .map(|c| c.commodity().to_owned()),
                    )
                    .collect::<Vec<_>>()
            });
            let names: std::collections::BTreeSet<String> = names.collect();
            x.places = (names.into_iter())
                .map(|c| {
                    let n = self.styles.get(&c).map_or(0, |s| s.places);
                    (c, n)
                })
                .collect();
        }
        self.journal.items.push(Item::Transaction(x));
        Ok(())
    }

    /// A posting's own date, from its notes.
    fn own_date(&self, notes: &[String], date: Date) -> Res<Option<Date>> {
        let year = Some(i64::from(date.year));
        let mut own = None;
        for n in notes {
            if let Some(d) = bracketed(n, self.hledger()) {
                own = Some(self.date(d, year)?);
            }
            if self.hledger() {
                for (k, v) in tags(n) {
                    if k == "date" && !v.is_empty() {
                        own = Some(self.date(&v, year)?);
                    }
                }
            }
        }
        Ok(own.filter(|d| *d != date))
    }

    fn posting(&mut self, l: &str, payee: &str, scope: &Scope) -> Res<Posting> {
        let mut t = Text { s: l };
        let mut flag = None;
        if let Some(c) = t.peek().filter(|c| "*!".contains(*c)) {
            flag = Some(c);
            t.take(1);
            t.space();
        }
        let end = if self.hledger() {
            let two = |w: &[u8]| w[0].is_ascii_whitespace() && w[1].is_ascii_whitespace();
            t.s.as_bytes().windows(2).position(two)
        } else {
            [t.s.find("  "), t.s.find('\t')].into_iter().flatten().min()
        };
        let name = t.take(end.unwrap_or(t.s.len())).trim();
        let (real, name) = match (name.chars().next(), name.chars().last()) {
            (Some('('), Some(')')) => (Real::Free, &name[1..name.len() - 1]),
            (Some('['), Some(']')) => (Real::Balanced, &name[1..name.len() - 1]),
            (Some('<'), Some('>')) if !self.hledger() => {
                return self.no("deferred postings aren't read");
            }
            _ => (Real::Yes, name),
        };
        // `--lots` writes the lot in the account too
        let name = match name.find(":{") {
            Some(n) if self.hledger() && name.ends_with('}') && t.s.contains('{') => &name[..n],
            Some(_) if self.hledger() => {
                return self.no("a lot is written only as a subaccount: run `hledger print -x --lots`, and convert that");
            }
            _ => name,
        };
        let mut account = self.named(name, scope)?;
        if account.rsplit(':').next() == Some("Unknown")
            && let Some((_, a)) = self.unknown.iter().find(|u| u.0.is_match(payee))
        {
            account.clone_from(a);
        }
        let mut p = Posting {
            at: self.at.clone(),
            flag,
            account,
            real,
            amount: None,
            rounded: false,
            price: None,
            lot: None,
            assertion: None,
            notes: Vec::new(),
            date: None,
            made: false,
        };
        t.space();
        if !t.s.is_empty() && !t.s.starts_with([';', '=']) {
            let v = self.value(&mut t, scope, true)?;
            self.place(&v.c, v.places);
            p.rounded = v.rounded;
            p.amount = Some(Amount { q: v.q, c: v.c });
            p.lot = self.lot(&mut t, scope)?;
            p.price = self.cost(&mut t, scope)?;
            if p.lot.is_none() {
                p.lot = self.lot(&mut t, scope)?;
            }
        }
        if t.space().eat("=") {
            let sole = self.hledger() && t.eat("=");
            let deep = self.hledger() && t.eat("*");
            let v = self.value(&mut t, scope, true)?;
            self.place(&v.c, v.places);
            if self.hledger() {
                self.lot(&mut t, scope)?;
            }
            let price = self.cost(&mut t, scope)?;
            p.assertion = Some(Assertion {
                amount: Amount { q: v.q, c: v.c },
                price,
                sole,
                deep,
            });
        }
        if t.space().eat(";") {
            p.notes.push(t.s.trim().to_owned());
        } else if !t.s.is_empty() {
            return self.no(format!("{:?} isn't read here", t.s));
        }
        Ok(p)
    }

    fn rule(&mut self, block: &[&str], scope: &Scope) -> Res<()> {
        let (query, _) = uncommented(&block[0][1..]);
        let mut patterns = Vec::new();
        for w in query.split_whitespace() {
            let inner = w.strip_prefix('/').and_then(|w| w.strip_suffix('/'));
            let other = [
                "and", "or", "not", "expr", "any", "all", "show", "bold", "for",
            ];
            let plain = inner.unwrap_or(w);
            if inner.is_none()
                && (other.contains(&w)
                    || w.contains([
                        '@', '#', '%', '=', '&', '!', '"', '\'', '~', '(', ')', '/', '<', '>',
                    ]))
            {
                return self.no(format!(
                    "only account patterns are read after `=`, not {query:?}"
                ));
            }
            patterns.push(self.pattern(plain)?);
        }
        if patterns.is_empty() {
            return self.no("the rule matches nothing");
        }
        let at = self.at.clone();
        let mut rule = Rule {
            at: at.clone(),
            patterns,
            postings: Vec::new(),
        };
        for (i, l) in block.iter().enumerate().skip(1) {
            self.at.line = at.line + i;
            let l = l.trim();
            if l.starts_with(';') {
                self.tell("a rule's note isn't kept");
                continue;
            }
            let p = self.posting(l, "", scope)?;
            if p.amount.is_none() || p.price.is_some() || p.lot.is_some() || p.assertion.is_some() {
                return self.no("only a plain amount is read in a rule's posting");
            }
            if p.account.contains(['$', '%']) {
                return self.no("an account worked out by a rule isn't read");
            }
            rule.postings.push(p);
        }
        self.at = at;
        self.places.clear();
        self.journal.items.push(Item::Rule(rule));
        Ok(())
    }
}

fn prefixed(name: &str, scope: &Scope) -> String {
    let mut out = String::new();
    for a in &scope.applied {
        if let Applied::Account(p) = a {
            out += p;
            out.push(':');
        }
    }
    out + name
}

fn renamed(name: &str, old: &str, new: &str) -> Option<String> {
    let rest = name.strip_prefix(old)?;
    (rest.is_empty() || rest.starts_with(':')).then(|| format!("{new}{rest}"))
}

/// What hledger's `type:` says.
fn kind(v: &str) -> Option<char> {
    Some(match v.to_ascii_lowercase().as_str() {
        "a" | "asset" | "c" | "cash" => 'A',
        "l" | "liability" => 'L',
        "e" | "equity" | "v" | "conversion" => 'E',
        "r" | "revenue" => 'R',
        "g" | "gain" => 'G',
        "x" | "expense" => 'X',
        _ => return None,
    })
}

/// hledger's tags in a comment: `name:value`, up to a comma.
pub(crate) fn tags(note: &str) -> Vec<(String, String)> {
    (note.split(','))
        .filter_map(|part| {
            let (before, value) = part.split_once(':')?;
            let name = before.split_whitespace().last()?;
            (before.ends_with(name)).then(|| (name.to_owned(), value.trim().to_owned()))
        })
        .collect()
}

/// `[DATE]` or `[DATE=DATE2]` in a note: the first.
fn bracketed(note: &str, hledger: bool) -> Option<&str> {
    // ledger looks for one only in a note without tags
    if !hledger && note.contains(':') {
        return None;
    }
    let (_, rest) = note.split_once('[')?;
    let (inside, _) = rest.split_once(']')?;
    let d = inside.split('=').next()?;
    let ok = d.starts_with(|c: char| c.is_ascii_digit())
        && (inside.chars()).all(|c| c.is_ascii_digit() || "-/.=".contains(c));
    ok.then_some(d)
}
