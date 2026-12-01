//! A recursive-descent reader for BQL. Precedence, loosest first: `OR`, `AND`, `NOT`, one comparison (`=`, `!=`, `<`,
//! `<=`, `>`, `>=`, `~`, `!~`, `?~`, `[NOT] IN`, `IS [NOT] NULL`, `[NOT] BETWEEN … AND …`; comparisons don't chain),
//! `+ -`, `* / %`, unary `- +`, then `.name` and `[…]`.

use super::ParseError;
use super::ast::*;
use super::lexer::{Tok, Token, lex};

/// Words that end an expression: never a column's name.
const RESERVED: &[&str] = &[
    "SELECT", "DISTINCT", "FROM", "WHERE", "GROUP", "BY", "HAVING", "ORDER", "ASC", "DESC",
    "LIMIT", "PIVOT", "AS", "AND", "OR", "NOT", "IN", "IS", "NULL", "TRUE", "FALSE", "BETWEEN",
];

pub fn parse(src: &str) -> Result<Statement, ParseError> {
    let mut p = Parser {
        toks: lex(src)?,
        at: 0,
    };
    let s = p.statement()?;
    if !matches!(p.peek().tok, Tok::End) {
        return Err(p.error("unexpected text after the statement"));
    }
    Ok(s)
}

struct Parser {
    toks: Vec<Token>,
    at: usize,
}

impl Parser {
    fn peek(&self) -> &Token {
        &self.toks[self.at]
    }

    fn peek_at(&self, n: usize) -> &Tok {
        &self.toks[(self.at + n).min(self.toks.len() - 1)].tok
    }

    fn next(&mut self) -> Token {
        let t = self.toks[self.at].clone();
        if self.at + 1 < self.toks.len() {
            self.at += 1;
        }
        t
    }

    fn error(&self, message: &str) -> ParseError {
        ParseError {
            at: self.peek().start,
            message: message.into(),
        }
    }

    fn word_is(t: &Tok, w: &str) -> bool {
        matches!(t, Tok::Word(x) if x.eq_ignore_ascii_case(w))
    }

    fn at_word(&self, w: &str) -> bool {
        Self::word_is(&self.peek().tok, w)
    }

    fn eat_word(&mut self, w: &str) -> bool {
        if self.at_word(w) {
            self.next();
            true
        } else {
            false
        }
    }

    fn expect_word(&mut self, w: &str) -> Result<(), ParseError> {
        if self.eat_word(w) {
            Ok(())
        } else {
            Err(self.error(&format!("expected {w}")))
        }
    }

    fn at_sym(&self, s: &str) -> bool {
        matches!(self.peek().tok, Tok::Sym(x) if x == s)
    }

    fn eat_sym(&mut self, s: &str) -> bool {
        if self.at_sym(s) {
            self.next();
            true
        } else {
            false
        }
    }

    fn expect_sym(&mut self, s: &str) -> Result<Token, ParseError> {
        if self.at_sym(s) {
            Ok(self.next())
        } else {
            Err(self.error(&format!("expected {s}")))
        }
    }

    fn name(&mut self) -> Result<String, ParseError> {
        match &self.peek().tok {
            Tok::Word(w) if !RESERVED.iter().any(|r| r.eq_ignore_ascii_case(w)) => {
                let w = w.clone();
                self.next();
                Ok(w)
            }
            _ => Err(self.error("expected a name")),
        }
    }

    fn statement(&mut self) -> Result<Statement, ParseError> {
        if self.at_word("SELECT") {
            return Ok(Statement::Select(Box::new(self.select()?)));
        }
        if self.eat_word("BALANCES") {
            let at = self.at_clause()?;
            let from = if self.eat_word("FROM") {
                Some(self.from()?)
            } else {
                None
            };
            let filter = if self.eat_word("WHERE") {
                Some(self.expr()?)
            } else {
                None
            };
            return Ok(Statement::Balances { at, from, filter });
        }
        if self.eat_word("JOURNAL") {
            let account = match &self.peek().tok {
                Tok::Str(s) => {
                    let s = s.clone();
                    self.next();
                    Some(s)
                }
                _ => None,
            };
            let at = self.at_clause()?;
            let from = if self.eat_word("FROM") {
                Some(self.from()?)
            } else {
                None
            };
            return Ok(Statement::Journal { account, at, from });
        }
        if self.eat_word("PRINT") {
            let from = if self.eat_word("FROM") {
                Some(self.from()?)
            } else {
                None
            };
            return Ok(Statement::Print { from });
        }
        if self.eat_word("CREATE") {
            self.expect_word("TABLE")?;
            let name = self.name()?;
            self.expect_sym("(")?;
            let mut columns = Vec::new();
            loop {
                let c = self.name()?;
                let t = self.name()?;
                columns.push((c, t));
                if !self.eat_sym(",") {
                    break;
                }
            }
            self.expect_sym(")")?;
            return Ok(Statement::CreateTable { name, columns });
        }
        Err(self.error("expected a statement"))
    }

    fn at_clause(&mut self) -> Result<Option<String>, ParseError> {
        if self.eat_word("AT") {
            Ok(Some(self.name()?))
        } else {
            Ok(None)
        }
    }

    fn select(&mut self) -> Result<Select, ParseError> {
        self.expect_word("SELECT")?;
        let distinct = self.eat_word("DISTINCT");
        let targets = if self.eat_sym("*") {
            Targets::All
        } else {
            let mut list = Vec::new();
            loop {
                let expr = self.expr()?;
                let alias = if self.eat_word("AS") {
                    match &self.peek().tok {
                        Tok::Str(s) => {
                            let s = s.clone();
                            self.next();
                            Some(s)
                        }
                        _ => Some(self.name()?),
                    }
                } else {
                    None
                };
                list.push(Target { expr, alias });
                if !self.eat_sym(",") {
                    break;
                }
            }
            Targets::List(list)
        };
        let from = if self.eat_word("FROM") {
            Some(self.from()?)
        } else {
            None
        };
        let filter = if self.eat_word("WHERE") {
            Some(self.expr()?)
        } else {
            None
        };
        let (mut group_by, mut having) = (None, None);
        if self.eat_word("GROUP") {
            self.expect_word("BY")?;
            group_by = Some(self.expr_list()?);
            if self.eat_word("HAVING") {
                having = Some(self.expr()?);
            }
        }
        let mut order_by = Vec::new();
        if self.eat_word("ORDER") {
            self.expect_word("BY")?;
            loop {
                let expr = self.expr()?;
                let descending = if self.eat_word("DESC") {
                    true
                } else {
                    self.eat_word("ASC");
                    false
                };
                order_by.push(OrderBy { expr, descending });
                if !self.eat_sym(",") {
                    break;
                }
            }
        }
        let limit = if self.eat_word("LIMIT") {
            match self.next().tok {
                Tok::Int(n) => Some(n.parse().map_err(|_| self.error("expected a number"))?),
                _ => return Err(self.error("expected a number")),
            }
        } else {
            None
        };
        let pivot_by = if self.eat_word("PIVOT") {
            self.expect_word("BY")?;
            Some(self.expr_list()?)
        } else {
            None
        };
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
    }

    fn expr_list(&mut self) -> Result<Vec<Expr>, ParseError> {
        let mut out = vec![self.expr()?];
        while self.eat_sym(",") {
            out.push(self.expr()?);
        }
        Ok(out)
    }

    fn from(&mut self) -> Result<From, ParseError> {
        if self.at_sym("#") {
            let hash = self.next();
            let name = self.name()?;
            let end = self.toks[self.at - 1].end;
            return Ok(From::Table(
                name,
                Span {
                    start: hash.start,
                    end,
                },
            ));
        }
        if self.at_sym("(") && Self::word_is(self.peek_at(1), "SELECT") {
            self.next();
            let s = self.select()?;
            self.expect_sym(")")?;
            return Ok(From::Subquery(Box::new(s)));
        }
        let keyword = |p: &Self| {
            (p.at_word("OPEN") && Self::word_is(p.peek_at(1), "ON"))
                || p.at_word("CLOSE")
                || p.at_word("CLEAR")
        };
        let filter = if keyword(self) {
            None
        } else {
            Some(self.expr()?)
        };
        let open = if self.at_word("OPEN") && Self::word_is(self.peek_at(1), "ON") {
            self.next();
            self.next();
            Some(self.expr()?)
        } else {
            None
        };
        let close = if self.eat_word("CLOSE") {
            if self.eat_word("ON") {
                Some(Some(self.expr()?))
            } else {
                Some(None)
            }
        } else {
            None
        };
        let clear = self.eat_word("CLEAR");
        Ok(From::Entries {
            filter,
            open,
            close,
            clear,
        })
    }

    pub(super) fn expr(&mut self) -> Result<Expr, ParseError> {
        let mut left = self.and()?;
        while self.eat_word("OR") {
            let right = self.and()?;
            left = bin(BinaryOp::Or, left, right);
        }
        Ok(left)
    }

    fn and(&mut self) -> Result<Expr, ParseError> {
        let mut left = self.not()?;
        while self.eat_word("AND") {
            let right = self.not()?;
            left = bin(BinaryOp::And, left, right);
        }
        Ok(left)
    }

    fn not(&mut self) -> Result<Expr, ParseError> {
        if self.at_word("NOT") {
            let start = self.next().start;
            let e = self.not()?;
            let end = e.span.end;
            return Ok(Expr {
                kind: ExprKind::Unary(UnaryOp::Not, Box::new(e)),
                span: Span { start, end },
            });
        }
        self.comparison()
    }

    fn comparison(&mut self) -> Result<Expr, ParseError> {
        let left = self.additive()?;
        let op = match &self.peek().tok {
            Tok::Sym("=") => Some(BinaryOp::Eq),
            Tok::Sym("!=") => Some(BinaryOp::Ne),
            Tok::Sym("<") => Some(BinaryOp::Lt),
            Tok::Sym("<=") => Some(BinaryOp::Le),
            Tok::Sym(">") => Some(BinaryOp::Gt),
            Tok::Sym(">=") => Some(BinaryOp::Ge),
            Tok::Sym("~") => Some(BinaryOp::Match),
            Tok::Sym("!~") => Some(BinaryOp::NotMatch),
            Tok::Sym("?~") => Some(BinaryOp::Matches),
            _ => None,
        };
        if let Some(op) = op {
            self.next();
            let right = self.additive()?;
            return Ok(bin(op, left, right));
        }
        if self.eat_word("IN") {
            let right = self.additive()?;
            return Ok(bin(BinaryOp::In, left, right));
        }
        if self.at_word("NOT") && Self::word_is(self.peek_at(1), "IN") {
            self.next();
            self.next();
            let right = self.additive()?;
            return Ok(bin(BinaryOp::NotIn, left, right));
        }
        if self.eat_word("IS") {
            let not = self.eat_word("NOT");
            self.expect_word("NULL")?;
            let end = self.toks[self.at - 1].end;
            let start = left.span.start;
            return Ok(Expr {
                kind: ExprKind::IsNull(Box::new(left), not),
                span: Span { start, end },
            });
        }
        let not = self.at_word("NOT") && Self::word_is(self.peek_at(1), "BETWEEN");
        if not {
            self.next();
        }
        if self.eat_word("BETWEEN") {
            let low = self.additive()?;
            self.expect_word("AND")?;
            let high = self.additive()?;
            let span = Span {
                start: left.span.start,
                end: high.span.end,
            };
            return Ok(Expr {
                kind: ExprKind::Between {
                    value: Box::new(left),
                    low: Box::new(low),
                    high: Box::new(high),
                    not,
                },
                span,
            });
        }
        Ok(left)
    }

    fn additive(&mut self) -> Result<Expr, ParseError> {
        let mut left = self.multiplicative()?;
        loop {
            let op = if self.eat_sym("+") {
                BinaryOp::Add
            } else if self.eat_sym("-") {
                BinaryOp::Sub
            } else {
                return Ok(left);
            };
            let right = self.multiplicative()?;
            left = bin(op, left, right);
        }
    }

    fn multiplicative(&mut self) -> Result<Expr, ParseError> {
        let mut left = self.unary()?;
        loop {
            let op = if self.eat_sym("*") {
                BinaryOp::Mul
            } else if self.eat_sym("/") {
                BinaryOp::Div
            } else if self.eat_sym("%") {
                BinaryOp::Mod
            } else {
                return Ok(left);
            };
            let right = self.unary()?;
            left = bin(op, left, right);
        }
    }

    fn unary(&mut self) -> Result<Expr, ParseError> {
        let op = if self.at_sym("-") {
            Some(UnaryOp::Neg)
        } else if self.at_sym("+") {
            Some(UnaryOp::Plus)
        } else {
            None
        };
        if let Some(op) = op {
            let start = self.next().start;
            let e = self.unary()?;
            let end = e.span.end;
            return Ok(Expr {
                kind: ExprKind::Unary(op, Box::new(e)),
                span: Span { start, end },
            });
        }
        self.postfix()
    }

    fn postfix(&mut self) -> Result<Expr, ParseError> {
        let mut e = self.primary()?;
        loop {
            if self.eat_sym(".") {
                let name = self.name()?;
                let end = self.toks[self.at - 1].end;
                let start = e.span.start;
                e = Expr {
                    kind: ExprKind::Attribute(Box::new(e), name),
                    span: Span { start, end },
                };
            } else if self.eat_sym("[") {
                // a key is a string written out, nothing else
                if !matches!(self.peek().tok, Tok::Str(_)) {
                    return Err(self.error("expected a string"));
                }
                let key = self.expr()?;
                let end = self.expect_sym("]")?.end;
                let start = e.span.start;
                e = Expr {
                    kind: ExprKind::Subscript(Box::new(e), Box::new(key)),
                    span: Span { start, end },
                };
            } else {
                return Ok(e);
            }
        }
    }

    fn primary(&mut self) -> Result<Expr, ParseError> {
        let t = self.peek().clone();
        let lit = |l: Literal| ExprKind::Literal(l);
        let kind = match &t.tok {
            Tok::Int(n) => lit(Literal::Int(n.clone())),
            Tok::Decimal(n) => lit(Literal::Decimal(n.clone())),
            Tok::Date(d) => lit(Literal::Date(d.clone())),
            Tok::Str(s) => lit(Literal::Str(s.clone())),
            Tok::Word(w) if w.eq_ignore_ascii_case("NULL") => lit(Literal::Null),
            Tok::Word(w) if w.eq_ignore_ascii_case("TRUE") => lit(Literal::Bool(true)),
            Tok::Word(w) if w.eq_ignore_ascii_case("FALSE") => lit(Literal::Bool(false)),
            Tok::Sym("(") => {
                self.next();
                let first = self.expr()?;
                if self.eat_sym(",") {
                    let mut items = vec![first];
                    if !self.at_sym(")") {
                        items.extend(self.expr_list()?);
                    }
                    let end = self.expect_sym(")")?.end;
                    return Ok(Expr {
                        kind: ExprKind::Tuple(items),
                        span: Span {
                            start: t.start,
                            end,
                        },
                    });
                }
                let end = self.expect_sym(")")?.end;
                return Ok(Expr {
                    kind: ExprKind::Paren(Box::new(first)),
                    span: Span {
                        start: t.start,
                        end,
                    },
                });
            }
            Tok::Word(_) => {
                let name = self.name()?;
                if self.eat_sym("(") {
                    let (args, star) = if self.eat_sym("*") {
                        (Vec::new(), true)
                    } else if self.at_sym(")") {
                        (Vec::new(), false)
                    } else {
                        (self.expr_list()?, false)
                    };
                    let end = self.expect_sym(")")?.end;
                    return Ok(Expr {
                        kind: ExprKind::Call { name, args, star },
                        span: Span {
                            start: t.start,
                            end,
                        },
                    });
                }
                return Ok(Expr {
                    kind: ExprKind::Name(name),
                    span: Span {
                        start: t.start,
                        end: t.end,
                    },
                });
            }
            _ => return Err(self.error("expected an expression")),
        };
        self.next();
        Ok(Expr {
            kind,
            span: Span {
                start: t.start,
                end: t.end,
            },
        })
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
