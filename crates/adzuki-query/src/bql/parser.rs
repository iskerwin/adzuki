//! A reader for BQL that reads what beanquery 0.2.0 reads and puts a syntax error where it does.
//!
//! beanquery's parser is a PEG: it reads the text itself (no token stream), tries each alternative in order and
//! backtracks, and reports the furthest position at which a *named part* of the language failed. Where a statement
//! does not parse, that position is what the user sees, so it is kept here:
//!
//! - Each `part` (a clause, an operand, a literal, a comparison, …) is a [`Parser::part`]: when it fails, its
//!   failure position is noted in `furthest`. A word, a symbol or a pattern tried directly inside an optional clause
//!   that is then left out is not a part's failure and is not noted: `ORDER` not followed by `BY` puts the error at
//!   `ORDER`, where reading stopped.
//! - A pattern (a number, a date, a string, a name) failing is noted only by the part around it.
//! - A reserved word where a name is wanted fails at the end of the word.
//! - After `+ - * / %` and a list's comma there's no going back (a *cut*): what follows must parse.
//! - The error is the furthest noted position.
//!
//! Positions were matched against beanquery's on generated broken queries (`oracle/parse_errors.bql`).

use std::collections::HashMap;

use super::ParseError;
use super::ast::*;

/// Words that are never a name.
const KEYWORDS: &[&str] = &[
    "AND", "AS", "ASC", "BY", "DESC", "DISTINCT", "FALSE", "FROM", "GROUP", "HAVING", "IN", "IS",
    "LIMIT", "NOT", "OR", "ORDER", "PIVOT", "SELECT", "TRUE", "WHERE", "CREATE", "TABLE", "USING",
    "INSERT", "INTO", "BALANCES", "JOURNAL", "PRINT",
];

pub fn parse(src: &str) -> Result<Statement, ParseError> {
    let mut p = Parser {
        s: src,
        pos: 0,
        furthest: 0,
        cut: false,
        sums: HashMap::new(),
    };
    p.part(|p| {
        let s = p.statement()?;
        p.attempt(|p| p.word(";"))?;
        p.skip();
        if p.pos < p.s.len() {
            return Err(p.here());
        }
        Ok(s)
    })
    .map_err(|_| ParseError {
        at: p.furthest,
        message: "syntax error".into(),
    })
}

/// Where something failed.
#[derive(Clone, Copy, Debug)]
struct Fail {
    at: usize,
}

type R<T> = Result<T, Fail>;

struct Parser<'a> {
    s: &'a str,
    pos: usize,
    /// The furthest failure of a part.
    furthest: usize,
    /// Whether the innermost alternative being tried has passed a cut.
    cut: bool,
    /// Operands (`a + b - c`) read at each position, which every comparison tries again.
    sums: HashMap<usize, R<(Expr, usize)>>,
}

impl Parser<'_> {
    fn rest(&self) -> &str {
        &self.s[self.pos..]
    }

    fn here(&self) -> Fail {
        Fail { at: self.pos }
    }

    fn note(&mut self, at: usize) {
        self.furthest = self.furthest.max(at);
    }

    /// Spaces and comments: `/* … */`, and `; …` when nothing but a final newline follows it.
    fn skip(&mut self) {
        loop {
            let before = self.pos;
            let rest = self.rest();
            if let Some(after) = rest.strip_prefix(';') {
                match after.find('\n') {
                    None => self.pos = self.s.len(),
                    Some(i) if i + 1 == after.len() => self.pos += 1 + i,
                    Some(_) => {}
                }
            }
            if let Some(end) = self.rest().strip_prefix("/*").and_then(|r| r.find("*/")) {
                self.pos += 2 + end + 2;
            }
            let ws = self
                .rest()
                .char_indices()
                .find(|(_, c)| !c.is_whitespace())
                .map_or(self.rest().len(), |(i, _)| i);
            self.pos += ws;
            if self.pos == before {
                return;
            }
        }
    }

    /// A named part: a failure inside it is noted, and reading goes back to where it started.
    fn part<T>(&mut self, f: impl FnOnce(&mut Self) -> R<T>) -> R<T> {
        let start = self.pos;
        self.skip();
        f(self).inspect_err(|e| {
            self.pos = start;
            self.note(e.at);
        })
    }

    /// One alternative: `None` (and back to the start) if it fails before a cut.
    fn attempt<T>(&mut self, f: impl FnOnce(&mut Self) -> R<T>) -> R<Option<T>> {
        let start = self.pos;
        let outer = std::mem::replace(&mut self.cut, false);
        let r = f(self);
        let cut = std::mem::replace(&mut self.cut, outer);
        match r {
            Ok(v) => Ok(Some(v)),
            Err(e) => {
                self.pos = start;
                if cut { Err(e) } else { Ok(None) }
            }
        }
    }

    fn cut(&mut self) {
        self.cut = true;
    }

    /// A word or symbol, any case; a word must not run on into letters or digits. Returns where it starts.
    fn word(&mut self, w: &str) -> R<usize> {
        self.skip();
        let start = self.pos;
        let rest = self.rest();
        let found = rest
            .get(..w.len())
            .is_some_and(|x| x.eq_ignore_ascii_case(w));
        if !found {
            return Err(self.here());
        }
        let guarded = w.starts_with(|c: char| c.is_ascii_alphabetic())
            && w.chars().all(|c| c.is_ascii_alphanumeric())
            && rest[w.len()..]
                .chars()
                .next()
                .is_some_and(char::is_alphanumeric);
        if guarded {
            return Err(self.here());
        }
        self.pos += w.len();
        Ok(start)
    }

    /// A run of ASCII bytes matching `ok`, at least `min` long.
    fn run(&self, from: usize, ok: impl Fn(u8) -> bool) -> usize {
        self.s.as_bytes()[from..]
            .iter()
            .take_while(|b| ok(**b))
            .count()
    }

    /// `[0-9]+`
    fn integer(&mut self) -> R<Expr> {
        self.skip();
        let n = self.run(self.pos, |b| b.is_ascii_digit());
        if n == 0 {
            return Err(self.here());
        }
        Ok(self.take(n, |t| ExprKind::Literal(Literal::Int(t.into()))))
    }

    /// `[0-9]+\.[0-9]*` or `[0-9]*\.[0-9]+`
    fn decimal(&mut self) -> R<Expr> {
        self.skip();
        let whole = self.run(self.pos, |b| b.is_ascii_digit());
        if self.s.as_bytes().get(self.pos + whole) != Some(&b'.') {
            return Err(self.here());
        }
        let frac = self.run(self.pos + whole + 1, |b| b.is_ascii_digit());
        if whole == 0 && frac == 0 {
            return Err(self.here());
        }
        Ok(self.take(whole + 1 + frac, |t| {
            ExprKind::Literal(Literal::Decimal(t.into()))
        }))
    }

    /// `[0-9]{4}-[0-9]{2}-[0-9]{2}`
    fn date(&mut self) -> R<Expr> {
        self.skip();
        let b = self.s.as_bytes();
        let digits =
            |at: usize, n: usize| (at..at + n).all(|i| b.get(i).is_some_and(u8::is_ascii_digit));
        let p = self.pos;
        if !(digits(p, 4)
            && b.get(p + 4) == Some(&b'-')
            && digits(p + 5, 2)
            && b.get(p + 7) == Some(&b'-')
            && digits(p + 8, 2))
        {
            return Err(self.here());
        }
        Ok(self.take(10, |t| ExprKind::Literal(Literal::Date(t.into()))))
    }

    /// The length of a quoted run at the current position: `q`, then any characters but `q` (and `qq` where
    /// `doubled`), then `q`; at least `min` characters inside.
    fn quoted(&self, q: char, doubled: bool, min: usize) -> Option<usize> {
        let rest = self.rest();
        let inner = rest.strip_prefix(q)?;
        let mut i = 0;
        // where a doubled quote could instead have closed the string
        let mut last_pair = None;
        loop {
            match inner[i..].chars().next() {
                None => break,
                Some(c) if c != q => i += c.len_utf8(),
                Some(_) if doubled && inner[i + 1..].starts_with(q) => {
                    last_pair = Some(i);
                    i += 2;
                }
                Some(_) => return (i >= min).then_some(i + 2),
            }
        }
        last_pair.filter(|&i| i >= min).map(|i| i + 2)
    }

    /// `"…"` or `'…'` (`''` inside); the text between the quotes as written.
    fn string(&mut self) -> R<(String, bool, Span)> {
        self.skip();
        let (n, double) = match self.quoted('"', false, 0) {
            Some(n) => (n, true),
            None => (self.quoted('\'', true, 0).ok_or(self.here())?, false),
        };
        let start = self.pos;
        self.pos += n;
        Ok((
            self.s[start + 1..start + n - 1].to_owned(),
            double,
            Span {
                start,
                end: self.pos,
            },
        ))
    }

    /// The next `n` bytes as an expression.
    fn take(&mut self, n: usize, kind: impl FnOnce(&str) -> ExprKind) -> Expr {
        let start = self.pos;
        self.pos += n;
        Expr {
            kind: kind(&self.s[start..self.pos]),
            span: Span {
                start,
                end: self.pos,
            },
        }
    }

    /// A name: a word that isn't reserved (lowercased), or `"…"` (`""` inside, case kept).
    fn identifier(&mut self) -> R<(String, Span)> {
        self.part(|p| {
            if let Some(n) = p.attempt(Self::bare_name)? {
                return Ok(n);
            }
            if let Some(n) = p.quoted('"', true, 1) {
                let start = p.pos;
                p.pos += n;
                return Ok((
                    p.s[start + 1..p.pos - 1].to_owned(),
                    Span { start, end: p.pos },
                ));
            }
            Err(p.here())
        })
    }

    fn bare_name(&mut self) -> R<(String, Span)> {
        let before = self.pos;
        self.skip();
        let start = self.pos;
        let b = self.s.as_bytes();
        if !b
            .get(start)
            .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_')
        {
            return Err(self.here());
        }
        let end = start + self.run(start, |c| c.is_ascii_alphanumeric() || c == b'_');
        let name = &self.s[start..end];
        if KEYWORDS.iter().any(|k| k.eq_ignore_ascii_case(name)) {
            self.pos = before;
            self.note(end);
            return Err(Fail { at: end });
        }
        self.pos = end;
        // beanquery lowercases names not in quotes
        Ok((name.to_lowercase(), Span { start, end }))
    }

    /// `item (sep item)*`; after a separator, an item must follow.
    fn list1<T>(&mut self, item: impl Fn(&mut Self) -> R<T>, sep: &str) -> R<Vec<T>> {
        let mut out = vec![item(self)?];
        self.more(&mut out, item, sep)?;
        Ok(out)
    }

    /// Like [`Self::list1`], with no first item allowed (`f(, 1)` is `f(1)`, as in beanquery).
    fn list0<T>(&mut self, item: impl Fn(&mut Self) -> R<T>, sep: &str) -> R<Vec<T>> {
        let mut out: Vec<T> = self.attempt(&item)?.into_iter().collect();
        self.more(&mut out, item, sep)?;
        Ok(out)
    }

    fn more<T>(&mut self, out: &mut Vec<T>, item: impl Fn(&mut Self) -> R<T>, sep: &str) -> R<()> {
        while let Some(v) = self.attempt(|p| {
            p.word(sep)?;
            p.cut();
            item(p)
        })? {
            out.push(v);
        }
        Ok(())
    }

    fn statement(&mut self) -> R<Statement> {
        self.part(|p| {
            if let Some(s) = p.attempt(Self::select)? {
                return Ok(Statement::Select(Box::new(s)));
            }
            for f in [
                Self::balances,
                Self::journal,
                Self::print,
                Self::create_table,
                Self::insert,
            ] {
                if let Some(s) = p.attempt(f)? {
                    return Ok(s);
                }
            }
            Err(p.here())
        })
    }

    fn select(&mut self) -> R<Select> {
        self.part(|p| {
            p.word("SELECT")?;
            let distinct = p.attempt(|p| p.word("DISTINCT"))?.is_some();
            let targets = if let Some(t) = p.attempt(|p| p.list1(Self::target, ","))? {
                Targets::List(t)
            } else if p.attempt(|p| p.part(|p| p.word("*")))?.is_some() {
                Targets::All
            } else {
                return Err(p.here());
            };
            let from = p.attempt(|p| {
                p.word("FROM")?;
                if let Some(t) = p.attempt(Self::table)? {
                    return Ok(t);
                }
                if let Some(s) = p.attempt(Self::subselect)? {
                    return Ok(From::Subquery(Box::new(s)));
                }
                if let Some(f) = p.attempt(Self::from)? {
                    return Ok(f);
                }
                Err(p.here())
            })?;
            let filter = p.attempt(|p| {
                p.word("WHERE")?;
                p.expression()
            })?;
            let (group_by, having) = p
                .attempt(|p| {
                    p.word("GROUP")?;
                    p.word("BY")?;
                    p.group_by()
                })?
                .map_or((None, None), |(g, h)| (Some(g), h));
            let order_by = p
                .attempt(|p| {
                    p.word("ORDER")?;
                    p.word("BY")?;
                    p.list1(Self::order_item, ",")
                })?
                .unwrap_or_default();
            let pivot_by = p.attempt(|p| {
                p.word("PIVOT")?;
                p.word("BY")?;
                p.pivot_by()
            })?;
            let limit = p.attempt(|p| {
                p.word("LIMIT")?;
                p.integer()
            })?;
            let limit = limit.map(|e| match e.kind {
                ExprKind::Literal(Literal::Int(n)) => n.parse().unwrap_or(u64::MAX),
                _ => unreachable!("integer() reads an integer"),
            });
            Ok(Select {
                distinct,
                targets,
                from,
                filter,
                group_by,
                having,
                order_by,
                limit,
                pivot_by,
            })
        })
    }

    fn target(&mut self) -> R<Target> {
        self.part(|p| {
            let expr = p.expression()?;
            let alias = p.attempt(|p| {
                p.word("AS")?;
                p.identifier()
            })?;
            Ok(Target {
                expr,
                alias: alias.map(|a| a.0),
            })
        })
    }

    /// `#name`, `#`, or `"name"`
    fn table(&mut self) -> R<From> {
        self.part(|p| {
            if p.rest().starts_with('#') {
                let start = p.pos;
                let b = p.s.as_bytes();
                let n = if b
                    .get(start + 1)
                    .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_')
                {
                    p.run(start + 1, |c| c.is_ascii_alphanumeric() || c == b'_')
                } else {
                    0
                };
                p.pos = start + 1 + n;
                let name = p.s[start + 1..p.pos].to_owned();
                return Ok(From::Table(name, Span { start, end: p.pos }));
            }
            if let Some(n) = p.quoted('"', true, 1) {
                let start = p.pos;
                p.pos += n;
                let name = p.s[start + 1..p.pos - 1].to_owned();
                return Ok(From::Table(name, Span { start, end: p.pos }));
            }
            Err(p.here())
        })
    }

    fn subselect(&mut self) -> R<Select> {
        self.part(|p| {
            p.word("(")?;
            let s = p.select()?;
            p.word(")")?;
            Ok(s)
        })
    }

    /// `FROM`'s other forms: an expression over entries, then `OPEN ON date`, `CLOSE [ON date]` and `CLEAR`.
    fn from(&mut self) -> R<From> {
        self.part(|p| {
            let entries = |filter, open, close, clear| From::Entries {
                filter,
                open,
                close,
                clear,
            };
            if let Some(f) = p.attempt(|p| {
                p.word("OPEN")?;
                p.cut();
                p.word("ON")?;
                let open = p.date()?;
                let close = p.attempt(Self::close)?;
                let clear = p.attempt(|p| p.word("CLEAR"))?.is_some();
                Ok(entries(None, Some(open), close, clear))
            })? {
                return Ok(f);
            }
            if let Some(f) = p.attempt(|p| {
                p.word("CLOSE")?;
                p.cut();
                let close = p.close_date()?;
                let clear = p.attempt(|p| p.word("CLEAR"))?.is_some();
                Ok(entries(None, None, Some(close), clear))
            })? {
                return Ok(f);
            }
            if let Some(f) = p.attempt(|p| {
                p.word("CLEAR")?;
                p.cut();
                Ok(entries(None, None, None, true))
            })? {
                return Ok(f);
            }
            if let Some(f) = p.attempt(|p| {
                let filter = p.expression()?;
                let open = p.attempt(|p| {
                    p.word("OPEN")?;
                    p.word("ON")?;
                    p.date()
                })?;
                let close = p.attempt(Self::close)?;
                let clear = p.attempt(|p| p.word("CLEAR"))?.is_some();
                Ok(entries(Some(filter), open, close, clear))
            })? {
                return Ok(f);
            }
            Err(p.here())
        })
    }

    /// `CLOSE [ON date]`
    fn close(&mut self) -> R<Option<Expr>> {
        self.word("CLOSE")?;
        self.close_date()
    }

    fn close_date(&mut self) -> R<Option<Expr>> {
        self.attempt(|p| {
            p.word("ON")?;
            p.date()
        })
    }

    /// An integer, else `other`: `ORDER BY 1.5` reads `1` and stops, as in beanquery.
    fn integer_or(&mut self, other: impl FnOnce(&mut Self) -> R<Expr>) -> R<Expr> {
        if let Some(n) = self.attempt(Self::integer)? {
            return Ok(n);
        }
        if let Some(e) = self.attempt(other)? {
            return Ok(e);
        }
        Err(self.here())
    }

    fn group_by(&mut self) -> R<(Vec<Expr>, Option<Expr>)> {
        self.part(|p| {
            let columns = p.list1(|p| p.integer_or(Self::expression), ",")?;
            let having = p.attempt(|p| {
                p.word("HAVING")?;
                p.expression()
            })?;
            Ok((columns, having))
        })
    }

    fn order_item(&mut self) -> R<OrderBy> {
        self.part(|p| {
            let expr = p.integer_or(Self::expression)?;
            let descending = p.part(|p| {
                Ok(if p.attempt(|p| p.word("DESC"))?.is_some() {
                    true
                } else {
                    p.attempt(|p| p.word("ASC"))?;
                    false
                })
            })?;
            Ok(OrderBy { expr, descending })
        })
    }

    /// Exactly two columns, each an integer or a name.
    fn pivot_by(&mut self) -> R<Vec<Expr>> {
        self.part(|p| {
            let a = p.integer_or(Self::column)?;
            p.word(",")?;
            let b = p.integer_or(Self::column)?;
            Ok(vec![a, b])
        })
    }

    fn column(&mut self) -> R<Expr> {
        self.part(|p| {
            let (name, span) = p.identifier()?;
            Ok(Expr {
                kind: ExprKind::Name(name),
                span,
            })
        })
    }

    fn balances(&mut self) -> R<Statement> {
        self.part(|p| {
            p.word("BALANCES")?;
            let at = p.at()?;
            let from = p.statement_from()?;
            let filter = p.attempt(|p| {
                p.word("WHERE")?;
                p.expression()
            })?;
            Ok(Statement::Balances { at, from, filter })
        })
    }

    fn journal(&mut self) -> R<Statement> {
        self.part(|p| {
            p.word("JOURNAL")?;
            let account = p.attempt(Self::string)?.map(|s| s.0);
            let at = p.at()?;
            let from = p.statement_from()?;
            Ok(Statement::Journal { account, at, from })
        })
    }

    fn print(&mut self) -> R<Statement> {
        self.part(|p| {
            p.word("PRINT")?;
            let from = p.statement_from()?;
            Ok(Statement::Print { from })
        })
    }

    /// `[AT name]`
    fn at(&mut self) -> R<Option<String>> {
        Ok(self
            .attempt(|p| {
                p.word("AT")?;
                p.identifier()
            })?
            .map(|a| a.0))
    }

    /// `[FROM …]` after `BALANCES`, `JOURNAL` and `PRINT`: no table or subquery.
    fn statement_from(&mut self) -> R<Option<From>> {
        self.attempt(|p| {
            p.word("FROM")?;
            p.from()
        })
    }

    fn create_table(&mut self) -> R<Statement> {
        self.part(|p| {
            p.word("CREATE")?;
            p.word("TABLE")?;
            p.cut();
            let name = p.identifier()?.0;
            let using = |p: &mut Self| -> R<()> {
                p.word("USING")?;
                p.string()?;
                Ok(())
            };
            if let Some(columns) = p.attempt(|p| {
                p.word("(")?;
                let columns = p.list0(|p| Ok((p.identifier()?.0, p.identifier()?.0)), ",")?;
                p.word(")")?;
                p.attempt(using)?;
                Ok(columns)
            })? {
                return Ok(Statement::CreateTable { name, columns });
            }
            if p.attempt(using)?.is_some()
                || p.attempt(|p| {
                    p.word("AS")?;
                    p.select()
                })?
                .is_some()
            {
                return Ok(Statement::CreateTable {
                    name,
                    columns: Vec::new(),
                });
            }
            Err(p.here())
        })
    }

    fn insert(&mut self) -> R<Statement> {
        self.part(|p| {
            p.word("INSERT")?;
            p.word("INTO")?;
            p.cut();
            let (table, span) = p.part(Self::identifier)?;
            p.attempt(|p| {
                p.word("(")?;
                p.list0(Self::column, ",")?;
                p.word(")")
            })?;
            p.word("VALUES")?;
            p.word("(")?;
            p.list0(Self::expression, ",")?;
            p.word(")")?;
            Ok(Statement::Insert { table, span })
        })
    }

    pub(super) fn expression(&mut self) -> R<Expr> {
        // an OR of ANDs, else one AND; each tried as its own part
        self.part(|p| {
            if let Some(e) =
                p.attempt(|p| p.part(|p| p.chain("OR", BinaryOp::Or, Self::conjunction)))?
            {
                return Ok(e);
            }
            if let Some(e) = p.attempt(Self::conjunction)? {
                return Ok(e);
            }
            Err(p.here())
        })
    }

    fn conjunction(&mut self) -> R<Expr> {
        self.part(|p| {
            if let Some(e) = p.attempt(|p| p.chain("AND", BinaryOp::And, Self::inversion))? {
                return Ok(e);
            }
            if let Some(e) = p.attempt(Self::inversion)? {
                return Ok(e);
            }
            Err(p.here())
        })
    }

    /// `x (word x)+`: at least two; a word not followed by an `x` ends the chain before the word.
    fn chain(&mut self, word: &str, op: BinaryOp, x: fn(&mut Self) -> R<Expr>) -> R<Expr> {
        self.part(|p| {
            let mut e = x(p)?;
            p.word(word)?;
            e = bin(op, e, x(p)?);
            while let Some(r) = p.attempt(|p| {
                p.word(word)?;
                x(p)
            })? {
                e = bin(op, e, r);
            }
            Ok(e)
        })
    }

    fn inversion(&mut self) -> R<Expr> {
        self.part(|p| {
            if let Some(e) = p.attempt(|p| {
                p.part(|p| {
                    let start = p.word("NOT")?;
                    let e = p.inversion()?;
                    Ok(unary(UnaryOp::Not, start, e))
                })
            })? {
                return Ok(e);
            }
            if let Some(e) = p.attempt(Self::comparison)? {
                return Ok(e);
            }
            Err(p.here())
        })
    }

    /// One comparison, or none: each form is tried in turn, as its own part.
    fn comparison(&mut self) -> R<Expr> {
        const SYMBOLS: [(&str, BinaryOp); 9] = [
            ("<", BinaryOp::Lt),
            ("<=", BinaryOp::Le),
            (">", BinaryOp::Gt),
            (">=", BinaryOp::Ge),
            ("=", BinaryOp::Eq),
            ("!=", BinaryOp::Ne),
            ("~", BinaryOp::Match),
            ("!~", BinaryOp::NotMatch),
            ("?~", BinaryOp::Matches),
        ];
        self.part(|p| {
            for all in [false, true] {
                if let Some(e) = p.attempt(|p| p.part(|p| p.quantified(all, &SYMBOLS)))? {
                    return Ok(e);
                }
            }
            let forms: [(&[&str], BinaryOp); 11] = [
                (&["<"], BinaryOp::Lt),
                (&["<="], BinaryOp::Le),
                (&[">"], BinaryOp::Gt),
                (&[">="], BinaryOp::Ge),
                (&["="], BinaryOp::Eq),
                (&["!="], BinaryOp::Ne),
                (&["IN"], BinaryOp::In),
                (&["NOT", "IN"], BinaryOp::NotIn),
                (&["~"], BinaryOp::Match),
                (&["!~"], BinaryOp::NotMatch),
                (&["?~"], BinaryOp::Matches),
            ];
            for (words, op) in forms {
                if let Some(e) = p.attempt(|p| {
                    p.part(|p| {
                        let l = p.sum()?;
                        for w in words {
                            p.word(w)?;
                        }
                        Ok(bin(op, l, p.sum()?))
                    })
                })? {
                    return Ok(e);
                }
            }
            for not in [false, true] {
                if let Some(e) = p.attempt(|p| {
                    p.part(|p| {
                        let l = p.sum()?;
                        p.word("IS")?;
                        if not {
                            p.word("NOT")?;
                        }
                        p.word("NULL")?;
                        let span = Span {
                            start: l.span.start,
                            end: p.pos,
                        };
                        Ok(Expr {
                            kind: ExprKind::IsNull(Box::new(l), not),
                            span,
                        })
                    })
                })? {
                    return Ok(e);
                }
            }
            if let Some(e) = p.attempt(|p| {
                p.part(|p| {
                    let value = p.sum()?;
                    p.word("BETWEEN")?;
                    let low = p.sum()?;
                    p.word("AND")?;
                    let high = p.sum()?;
                    let span = Span {
                        start: value.span.start,
                        end: high.span.end,
                    };
                    Ok(Expr {
                        kind: ExprKind::Between {
                            value: Box::new(value),
                            low: Box::new(low),
                            high: Box::new(high),
                        },
                        span,
                    })
                })
            })? {
                return Ok(e);
            }
            if let Some(e) = p.attempt(Self::sum)? {
                return Ok(e);
            }
            Err(p.here())
        })
    }

    /// `x op ANY(expression)` or `x op ALL(expression)`
    fn quantified(&mut self, all: bool, symbols: &[(&str, BinaryOp)]) -> R<Expr> {
        let left = self.sum()?;
        let op = self.part(|p| {
            for (s, op) in symbols {
                if p.attempt(|p| p.word(s))?.is_some() {
                    return Ok(*op);
                }
            }
            Err(p.here())
        })?;
        self.word(if all { "all" } else { "any" })?;
        self.word("(")?;
        let right = self.expression()?;
        self.word(")")?;
        let span = Span {
            start: left.span.start,
            end: self.pos,
        };
        Ok(Expr {
            kind: ExprKind::Quantified {
                op,
                all,
                left: Box::new(left),
                right: Box::new(right),
            },
            span,
        })
    }

    /// Terms joined by `+` and `-`, read once per position.
    fn sum(&mut self) -> R<Expr> {
        let start = self.pos;
        if let Some(m) = self.sums.get(&start) {
            return match m.clone() {
                Ok((e, end)) => {
                    self.pos = end;
                    Ok(e)
                }
                Err(f) => {
                    self.note(f.at);
                    Err(f)
                }
            };
        }
        let r =
            self.part(|p| p.operators(&[("+", BinaryOp::Add), ("-", BinaryOp::Sub)], Self::term));
        self.sums.insert(start, r.clone().map(|e| (e, self.pos)));
        r
    }

    /// Factors joined by `*`, `/` and `%`.
    fn term(&mut self) -> R<Expr> {
        self.part(|p| {
            p.operators(
                &[
                    ("*", BinaryOp::Mul),
                    ("/", BinaryOp::Div),
                    ("%", BinaryOp::Mod),
                ],
                Self::factor,
            )
        })
    }

    /// `x (op x)*`, left to right; an operator not followed by an `x` ends it before the operator.
    fn operators(&mut self, ops: &[(&str, BinaryOp)], x: fn(&mut Self) -> R<Expr>) -> R<Expr> {
        let mut e = x(self)?;
        'grow: loop {
            for (s, op) in ops {
                let at = self.pos;
                // each operator is a part: its failure is noted
                let r = self.part(|p| {
                    p.word(s)?;
                    Ok(x(p).map_err(|f| (f, true)))
                });
                match r {
                    Ok(Ok(right)) => {
                        e = bin(*op, e, right);
                        continue 'grow;
                    }
                    // past the operator there's no going back
                    Ok(Err((f, _))) => {
                        self.pos = at;
                        self.note(f.at);
                        break 'grow;
                    }
                    Err(_) => {}
                }
            }
            break;
        }
        Ok(e)
    }

    fn factor(&mut self) -> R<Expr> {
        self.part(|p| {
            if let Some(e) = p.attempt(Self::unary)? {
                return Ok(e);
            }
            if let Some(e) = p.attempt(|p| {
                let start = p.word("(")?;
                let e = p.expression()?;
                p.word(")")?;
                Ok(Expr {
                    kind: ExprKind::Paren(Box::new(e)),
                    span: Span { start, end: p.pos },
                })
            })? {
                return Ok(e);
            }
            Err(p.here())
        })
    }

    /// `+atom`, `-factor`, or a primary
    fn unary(&mut self) -> R<Expr> {
        self.part(|p| {
            if let Some(e) = p.attempt(|p| {
                p.part(|p| {
                    let start = p.word("+")?;
                    let e = p.atom()?;
                    Ok(unary(UnaryOp::Plus, start, e))
                })
            })? {
                return Ok(e);
            }
            if let Some(e) = p.attempt(|p| {
                p.part(|p| {
                    let start = p.word("-")?;
                    let e = p.factor()?;
                    Ok(unary(UnaryOp::Neg, start, e))
                })
            })? {
                return Ok(e);
            }
            if let Some(e) = p.attempt(Self::primary)? {
                return Ok(e);
            }
            Err(p.here())
        })
    }

    /// An atom, then `.name` and `['key']` any number of times.
    fn primary(&mut self) -> R<Expr> {
        self.part(|p| {
            let mut e = p.atom()?;
            loop {
                let start = e.span.start;
                if let Ok(name) = p.part(|p| {
                    p.word(".")?;
                    p.identifier()
                }) {
                    e = Expr {
                        kind: ExprKind::Attribute(Box::new(e), name.0),
                        span: Span { start, end: p.pos },
                    };
                    continue;
                }
                if let Ok(key) = p.part(|p| {
                    p.word("[")?;
                    let (s, _, span) = p.string()?;
                    p.word("]")?;
                    Ok(Expr {
                        kind: ExprKind::Literal(Literal::Str(s)),
                        span,
                    })
                }) {
                    e = Expr {
                        kind: ExprKind::Subscript(Box::new(e), Box::new(key)),
                        span: Span { start, end: p.pos },
                    };
                    continue;
                }
                return Ok(e);
            }
        })
    }

    /// A subquery, a call, a constant, a column or a placeholder.
    fn atom(&mut self) -> R<Expr> {
        self.part(|p| {
            let start = p.pos;
            if let Some(s) = p.attempt(Self::select)? {
                return Ok(Expr {
                    kind: ExprKind::Select(Box::new(s)),
                    span: Span { start, end: p.pos },
                });
            }
            for f in [Self::call, Self::constant, Self::column, Self::placeholder] {
                if let Some(e) = p.attempt(f)? {
                    return Ok(e);
                }
            }
            Err(p.here())
        })
    }

    /// `name(expression, …)` or `name(*)`
    fn call(&mut self) -> R<Expr> {
        self.part(|p| {
            for star in [false, true] {
                if let Some(e) = p.attempt(|p| {
                    let (name, span) = p.identifier()?;
                    p.word("(")?;
                    let args = if star {
                        p.part(|p| p.word("*"))?;
                        Vec::new()
                    } else {
                        p.list0(Self::expression, ",")?
                    };
                    p.word(")")?;
                    Ok(Expr {
                        kind: ExprKind::Call { name, args, star },
                        span: Span {
                            start: span.start,
                            end: p.pos,
                        },
                    })
                })? {
                    return Ok(e);
                }
            }
            Err(p.here())
        })
    }

    /// A literal, or a list of literals.
    fn constant(&mut self) -> R<Expr> {
        self.part(|p| {
            if let Some(e) = p.attempt(Self::literal)? {
                return Ok(e);
            }
            if let Some(e) = p.attempt(Self::list)? {
                return Ok(e);
            }
            Err(p.here())
        })
    }

    fn literal(&mut self) -> R<Expr> {
        self.part(|p| {
            for f in [Self::date, Self::decimal, Self::integer] {
                if let Some(e) = p.attempt(f)? {
                    return Ok(e);
                }
            }
            if let Some((s, double, span)) = p.attempt(Self::string)? {
                let kind = if double {
                    ExprKind::Quoted(s)
                } else {
                    ExprKind::Literal(Literal::Str(s))
                };
                return Ok(Expr { kind, span });
            }
            let words: [(&str, Literal); 3] = [
                ("NULL", Literal::Null),
                ("TRUE", Literal::Bool(true)),
                ("FALSE", Literal::Bool(false)),
            ];
            for (w, l) in words {
                if let Some(start) = p.attempt(|p| p.part(|p| p.word(w)))? {
                    return Ok(Expr {
                        kind: ExprKind::Literal(l),
                        span: Span { start, end: p.pos },
                    });
                }
            }
            Err(p.here())
        })
    }

    /// `(literal, …)`: a comma after the first; empty items are left out.
    fn list(&mut self) -> R<Expr> {
        self.part(|p| {
            let start = p.word("(")?;
            // only if a literal and a comma come next
            let at = p.pos;
            let ahead = p.literal().and_then(|_| p.word(","));
            p.pos = at;
            ahead?;
            let items = p.list1(|p| p.attempt(Self::literal), ",")?;
            p.word(")")?;
            Ok(Expr {
                kind: ExprKind::Tuple(items.into_iter().flatten().collect()),
                span: Span { start, end: p.pos },
            })
        })
    }

    /// `%s` or `%(name)s`
    fn placeholder(&mut self) -> R<Expr> {
        self.part(|p| {
            let start = p.pos;
            let named = |p: &mut Self| -> R<()> {
                p.word("%(")?;
                p.identifier()?;
                p.word(")s")?;
                Ok(())
            };
            if p.attempt(|p| p.word("%s"))?.is_some() || p.attempt(named)?.is_some() {
                return Ok(Expr {
                    kind: ExprKind::Placeholder,
                    span: Span { start, end: p.pos },
                });
            }
            Err(p.here())
        })
    }
}

fn unary(op: UnaryOp, start: usize, e: Expr) -> Expr {
    let end = e.span.end;
    Expr {
        kind: ExprKind::Unary(op, Box::new(e)),
        span: Span { start, end },
    }
}

fn bin(op: BinaryOp, l: Expr, r: Expr) -> Expr {
    let span = Span {
        start: l.span.start,
        end: r.span.end,
    };
    Expr {
        kind: ExprKind::Binary(op, Box::new(l), Box::new(r)),
        span,
    }
}
