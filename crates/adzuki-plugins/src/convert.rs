//! Entries as the plugin interface has them, and back.

use std::collections::{BTreeSet, HashMap};

use adzuki_core::data::{
    Amount, Booking, Cost, CustomType, Date, Directive, Kind, Meta, MetaValue, Posting, PostingCost,
};
use adzuki_core::{Decimal, FileId, Span};
use adzuki_syntax::options::{OptValue, Options};
use adzuki_syntax::{TokenKind, lex};

use crate::wit;

/// The engine's own metadata, which a plugin isn't given and can't give.
fn own(key: &str) -> bool {
    key.starts_with("__")
}

/// Text for a message: control characters would spoil a terminal.
pub fn plain(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(2000)
        .collect()
}

pub fn options(o: &Options) -> Vec<wit::Setting> {
    o.iter()
        // where the ledger is and what it runs are not the plugin's business
        .filter(|(name, _)| !matches!(*name, "filename" | "include" | "plugin"))
        .map(|(name, v)| {
            let mut values = Vec::new();
            setting(v, &mut values);
            wit::Setting {
                name: name.to_owned(),
                values,
            }
        })
        .collect()
}

fn setting(v: &OptValue, out: &mut Vec<String>) {
    match v {
        OptValue::Null | OptValue::Plugin(..) => {}
        OptValue::Bool(b) => out.push(if *b { "TRUE" } else { "FALSE" }.into()),
        OptValue::Int(i) => out.push(i.to_string()),
        OptValue::Str(s) => out.push(s.clone()),
        OptValue::Decimal(d) => out.push(d.to_string()),
        OptValue::Booking(b) => out.push(b.name().into()),
        OptValue::List(l) => l.iter().for_each(|v| setting(v, out)),
        OptValue::Dict(d) => out.extend(d.iter().map(|(k, n)| format!("{k}:{n}"))),
        OptValue::Set(s) => {
            let mut s = s.clone();
            s.sort();
            out.extend(s);
        }
    }
}

fn amount(a: &Amount) -> Option<wit::Amount> {
    Some(wit::Amount {
        number: a.number.as_option()?.to_string(),
        currency: a.currency.as_option()?.clone(),
    })
}

/// An amount the grammar only takes whole.
fn whole(a: &Amount) -> wit::Amount {
    amount(a).unwrap_or_else(|| wit::Amount {
        number: String::new(),
        currency: String::new(),
    })
}

fn value(v: &MetaValue) -> wit::Value {
    match v {
        MetaValue::Str(s) => wit::Value::Text(s.clone()),
        MetaValue::Account(s) => wit::Value::Account(s.clone()),
        MetaValue::Number(n) => wit::Value::Number(n.to_string()),
        MetaValue::Date(d) => wit::Value::Date(d.to_string()),
        MetaValue::Bool(b) => wit::Value::Bool(*b),
        MetaValue::Amount(a) => wit::Value::Amount(whole(a)),
        MetaValue::Null | MetaValue::Tolerances(_) => wit::Value::None,
    }
}

fn meta(m: &Meta) -> Vec<wit::Meta> {
    m.entries
        .iter()
        .filter(|(k, _)| !own(k))
        .map(|(k, v)| wit::Meta {
            key: k.clone(),
            value: value(v),
        })
        .collect()
}

fn posting(p: &Posting) -> wit::Posting {
    wit::Posting {
        account: p.account.clone(),
        units: p.units.as_ref().and_then(amount),
        cost: match &p.cost {
            Some(PostingCost::Cost(c)) => Some(wit::Cost {
                number: c.number.to_string(),
                currency: c.currency.clone(),
                date: c.date.map(|d| d.to_string()),
                label: c.label.clone(),
            }),
            _ => None,
        },
        price: p.price.as_ref().and_then(amount),
        flag: p.flag.map(String::from),
        meta: p.meta.as_ref().map(meta).unwrap_or_default(),
    }
}

fn list(s: &BTreeSet<String>) -> Vec<String> {
    s.iter().cloned().collect()
}

pub fn entry(d: &Directive) -> wit::Entry {
    use wit::Kind as W;
    let kind = match &d.kind {
        Kind::Open {
            account,
            currencies,
            booking,
        } => W::Open(wit::Open {
            account: account.clone(),
            currencies: currencies.clone().unwrap_or_default(),
            booking: booking.map(|b| b.name().to_owned()),
        }),
        Kind::Close { account } => W::Close(account.clone()),
        Kind::Commodity { currency } => W::Commodity(currency.clone()),
        Kind::Pad {
            account,
            source_account,
        } => W::Pad(wit::Pad {
            account: account.clone(),
            source: source_account.clone(),
        }),
        Kind::Balance {
            account,
            amount: a,
            tolerance,
            ..
        } => W::Balance(wit::Balance {
            account: account.clone(),
            amount: whole(a),
            tolerance: tolerance.map(|t| t.to_string()),
        }),
        Kind::Transaction {
            flag,
            payee,
            narration,
            tags,
            links,
            postings,
        } => W::Transaction(wit::Transaction {
            flag: flag.to_string(),
            payee: payee.clone(),
            narration: narration.clone(),
            tags: list(tags),
            links: list(links),
            postings: postings.iter().map(posting).collect(),
        }),
        Kind::Note {
            account,
            comment,
            tags,
            links,
        } => W::Note(wit::Note {
            account: account.clone(),
            comment: comment.clone(),
            tags: list(tags),
            links: list(links),
        }),
        Kind::Event { kind, description } => W::Event(wit::Event {
            name: kind.clone(),
            description: description.clone(),
        }),
        Kind::Query { name, query_string } => W::Query(wit::Query {
            name: name.clone(),
            text: query_string.clone(),
        }),
        Kind::Price {
            currency,
            amount: a,
        } => W::Price(wit::Price {
            currency: currency.clone(),
            amount: whole(a),
        }),
        Kind::Document {
            account,
            filename,
            tags,
            links,
        } => W::Document(wit::Document {
            account: account.clone(),
            file: filename.clone(),
            tags: list(tags),
            links: list(links),
        }),
        Kind::Custom { kind, values } => W::Custom(wit::Custom {
            name: kind.clone(),
            values: values
                .iter()
                .flatten()
                .map(|(v, t)| match (v, t) {
                    (MetaValue::Str(s), CustomType::Account) => wit::Value::Account(s.clone()),
                    _ => value(v),
                })
                .collect(),
        }),
    };
    wit::Entry {
        date: d.date.to_string(),
        kind,
        meta: meta(&d.meta),
    }
}

fn date(s: &str) -> Result<Date, String> {
    let parts: Vec<&str> = s.split('-').collect();
    match parts[..] {
        [y, m, d]
            if (y.len(), m.len(), d.len()) == (4, 2, 2)
                && s.bytes().all(|b| b.is_ascii_digit() || b == b'-') =>
        {
            let n = |s: &str| s.parse::<i64>().unwrap_or(0);
            Date::new(n(y), n(m), n(d))
        }
        _ => None,
    }
    .ok_or_else(|| format!("{s:?} is not a date"))
}

fn number(s: &str) -> Result<Decimal, String> {
    let ok = s
        .bytes()
        .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'+' | b'e' | b'E'));
    ok.then_some(s)
        .and_then(Decimal::from_python_str)
        .ok_or_else(|| format!("{s:?} is not a number"))
}

/// Text a ledger can hold: Beancount's strings have any character but NUL.
fn text(s: String) -> Result<String, String> {
    if s.contains('\0') {
        return Err("text with a NUL in it".into());
    }
    Ok(s)
}

fn flag(s: &str) -> Result<char, String> {
    let mut c = s.chars();
    match (c.next(), c.next()) {
        (Some(f), None) if f.is_ascii_uppercase() || "*!&#?%".contains(f) => Ok(f),
        _ => Err(format!("{s:?} is not a flag")),
    }
}

/// The entry something was made from, and that as the plugin was given it.
type Was<'a> = Option<(&'a Directive, &'a wit::Entry)>;

/// Reads what a plugin gives back, remembering the names it has seen to be good ones.
#[derive(Default)]
pub struct Reader {
    names: HashMap<String, TokenKind>,
}

impl Reader {
    /// `s` when it reads as one token of `kind`.
    fn name(&mut self, s: String, kind: TokenKind, what: &str) -> Result<String, String> {
        let written = match kind {
            TokenKind::Tag => format!("#{s}"),
            TokenKind::Link => format!("^{s}"),
            _ => s.clone(),
        };
        if self.names.get(&written) != Some(&kind) {
            let tokens = lex(FileId(0), &written);
            if !matches!(&tokens[..], [t] if t.kind == kind && t.span.range() == (0..written.len()))
            {
                return Err(format!("{s:?} is not {what}"));
            }
            self.names.insert(written, kind);
        }
        Ok(s)
    }

    fn account(&mut self, s: String) -> Result<String, String> {
        self.name(s, TokenKind::Account, "an account")
    }

    fn currency(&mut self, s: String) -> Result<String, String> {
        // one letter alone lexes as a flag might
        if matches!(s.as_bytes(), [b'A'..=b'Z']) {
            return Ok(s);
        }
        self.name(s, TokenKind::Currency, "a currency")
    }

    fn tags(&mut self, l: Vec<String>) -> Result<BTreeSet<String>, String> {
        l.into_iter()
            .map(|t| self.name(t, TokenKind::Tag, "a tag"))
            .collect()
    }

    fn links(&mut self, l: Vec<String>) -> Result<BTreeSet<String>, String> {
        l.into_iter()
            .map(|t| self.name(t, TokenKind::Link, "a link"))
            .collect()
    }

    fn amount(&mut self, a: wit::Amount) -> Result<Amount, String> {
        Ok(Amount::new(number(&a.number)?, self.currency(a.currency)?))
    }

    fn value(&mut self, v: wit::Value) -> Result<MetaValue, String> {
        Ok(match v {
            wit::Value::Text(s) => MetaValue::Str(text(s)?),
            wit::Value::Account(s) => MetaValue::Account(self.account(s)?),
            wit::Value::Number(n) => MetaValue::Number(number(&n)?),
            wit::Value::Date(d) => MetaValue::Date(date(&d)?),
            wit::Value::Bool(b) => MetaValue::Bool(b),
            wit::Value::Amount(a) => MetaValue::Amount(self.amount(a)?),
            wit::Value::None => MetaValue::Null,
        })
    }

    /// The metadata at a place, with the engine's own from the one there before.
    fn meta(&mut self, new: Vec<wit::Meta>, mut at: Meta) -> Result<Meta, String> {
        at.entries.retain(|(k, _)| own(k));
        let kept = std::mem::take(&mut at.entries);
        for m in new {
            let key = m.key;
            let mut c = key.chars();
            if !(c.next().is_some_and(|c| c.is_ascii_lowercase())
                && key.len() > 1
                && c.all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')))
                || matches!(&*key, "filename" | "lineno")
            {
                return Err(format!("{key:?} is not a key"));
            }
            if at.get(&key).is_some() {
                return Err(format!("it has {key:?} twice"));
            }
            let v = self.value(m.value)?;
            at.entries.push((key, v));
        }
        at.entries.extend(kept);
        Ok(at)
    }

    fn posting(
        &mut self,
        new: wit::Posting,
        was: Option<(&Posting, &wit::Posting)>,
        entry: &Meta,
    ) -> Result<Posting, String> {
        // what an error left unknown isn't told, so it stays unknown unless the plugin says otherwise
        let units = match (new.units, was) {
            (Some(a), _) => Some(self.amount(a)?),
            (None, Some((p, g))) if g.units.is_none() => p.units.clone(),
            (None, _) => return Err(format!("{} has no amount", new.account)),
        };
        let cost = match (new.cost, was) {
            (Some(c), _) => Some(PostingCost::Cost(Cost {
                number: number(&c.number)?,
                currency: self.currency(c.currency)?,
                date: c.date.map(|d| date(&d)).transpose()?,
                label: c.label.map(text).transpose()?,
            })),
            (None, Some((p, g))) if g.cost.is_none() => p.cost.clone(),
            (None, _) => None,
        };
        let price = match (new.price, was) {
            (Some(a), _) => Some(self.amount(a)?),
            (None, Some((p, g))) if g.price.is_none() => p.price.clone(),
            (None, _) => None,
        };
        let meta = match was.map(|(p, _)| &p.meta) {
            Some(None) if new.meta.is_empty() => None,
            Some(Some(m)) => {
                let mut m = self.meta(new.meta, m.clone())?;
                // an amount booking filled in is no longer that once another is given
                if was.is_some_and(|(p, _)| p.units != units) {
                    m.entries.retain(|(k, _)| k != "__automatic__");
                }
                Some(m)
            }
            _ => Some(self.meta(new.meta, Meta::new(entry.file.clone(), entry.line))?),
        };
        Ok(Posting {
            account: self.account(new.account)?,
            units,
            cost,
            price,
            flag: new.flag.map(|f| flag(&f)).transpose()?,
            meta,
            span: was.map_or(Span::new(FileId(u32::MAX), 0, 0), |(p, _)| p.span),
        })
    }

    pub fn entry(&mut self, new: wit::Entry, was: Was) -> Result<Directive, String> {
        use wit::Kind as W;
        let place = was.map_or_else(|| Meta::new("<plugin>", 0), |(d, _)| d.meta.clone());
        let meta = self.meta(new.meta, place)?;
        let kind = match new.kind {
            W::Open(o) => Kind::Open {
                account: self.account(o.account)?,
                currencies: if o.currencies.is_empty() {
                    None
                } else {
                    let all = o.currencies.into_iter().map(|c| self.currency(c));
                    Some(all.collect::<Result<_, _>>()?)
                },
                booking: match o.booking {
                    Some(b) => Some(
                        Booking::from_name(&b)
                            .ok_or_else(|| format!("{b:?} is not a booking method"))?,
                    ),
                    None => None,
                },
            },
            W::Close(a) => Kind::Close {
                account: self.account(a)?,
            },
            W::Commodity(c) => Kind::Commodity {
                currency: self.currency(c)?,
            },
            W::Pad(p) => Kind::Pad {
                account: self.account(p.account)?,
                source_account: self.account(p.source)?,
            },
            W::Balance(b) => Kind::Balance {
                account: self.account(b.account)?,
                amount: self.amount(b.amount)?,
                tolerance: b.tolerance.map(|t| number(&t)).transpose()?,
                diff_amount: None,
            },
            W::Transaction(t) => {
                let old = match was {
                    Some((
                        Directive {
                            kind: Kind::Transaction { postings, .. },
                            ..
                        },
                        wit::Entry {
                            kind: W::Transaction(given),
                            ..
                        },
                    )) => Some((postings, &given.postings)),
                    _ => None,
                };
                let postings = t.postings.into_iter().enumerate().map(|(i, p)| {
                    let was = old.and_then(|(o, g)| Some((o.get(i)?, g.get(i)?)));
                    // another account's posting isn't the same one changed
                    let was = was.filter(|(o, _)| o.account == p.account);
                    self.posting(p, was, &meta)
                });
                Kind::Transaction {
                    postings: postings.collect::<Result<_, _>>()?,
                    flag: flag(&t.flag)?,
                    payee: t.payee.map(text).transpose()?,
                    narration: text(t.narration)?,
                    tags: self.tags(t.tags)?,
                    links: self.links(t.links)?,
                }
            }
            W::Note(n) => Kind::Note {
                account: self.account(n.account)?,
                comment: text(n.comment)?,
                tags: self.tags(n.tags)?,
                links: self.links(n.links)?,
            },
            W::Event(e) => Kind::Event {
                kind: text(e.name)?,
                description: text(e.description)?,
            },
            W::Query(q) => Kind::Query {
                name: text(q.name)?,
                query_string: text(q.text)?,
            },
            W::Price(p) => Kind::Price {
                currency: self.currency(p.currency)?,
                amount: self.amount(p.amount)?,
            },
            W::Document(d) => Kind::Document {
                account: self.account(d.account)?,
                filename: {
                    if !d.file.starts_with('/') {
                        return Err(format!("{:?} is not a whole path", plain(&d.file)));
                    }
                    text(d.file)?
                },
                tags: self.tags(d.tags)?,
                links: self.links(d.links)?,
            },
            W::Custom(c) => Kind::Custom {
                kind: text(c.name)?,
                values: if c.values.is_empty() {
                    None
                } else {
                    let all = c.values.into_iter().map(|v| {
                        let v = self.value(v)?;
                        let t = match &v {
                            MetaValue::Str(_) => CustomType::Str,
                            MetaValue::Account(_) => CustomType::Account,
                            MetaValue::Number(_) => CustomType::Decimal,
                            MetaValue::Date(_) => CustomType::Date,
                            MetaValue::Bool(_) => CustomType::Bool,
                            MetaValue::Amount(_) => CustomType::Amount,
                            MetaValue::Null | MetaValue::Tolerances(_) => {
                                return Err("a custom entry can't have an empty value".to_owned());
                            }
                        };
                        Ok((v, t))
                    });
                    Some(all.collect::<Result<_, _>>()?)
                },
            },
        };
        Ok(Directive {
            date: date(&new.date)?,
            meta,
            kind,
            span: was.map_or(Span::new(FileId(u32::MAX), 0, 0), |(d, _)| d.span),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use adzuki_engine::{FileSource, SourceError, Stage, WalkDir, load};

    struct One(&'static str);

    impl FileSource for One {
        fn read(&self, _: &str) -> Result<String, SourceError> {
            Ok(self.0.into())
        }
        fn glob(&self, _: &str) -> Result<Vec<String>, SourceError> {
            Ok(Vec::new())
        }
        fn exists(&self, _: &str) -> bool {
            true
        }
        fn walk(&self, _: &str) -> Result<Vec<WalkDir>, SourceError> {
            Ok(Vec::new())
        }
    }

    const ALL: &str = r#"
2020-01-01 open Assets:A USD,ABC "FIFO"
  a-key: "te\"xt"
  number: -1.50
  empty:
  yes: TRUE
  day: 2020-02-29
  account: Assets:A
  much: 1.00 USD
2020-01-01 open Assets:B资产
2020-01-01 open Equity:E
2020-01-01 commodity ABC
2020-01-02 pad Assets:B资产 Equity:E
2020-01-03 balance Assets:B资产 5.00 ~ 0.01 USD
2020-01-04 * "Payee" "Narration
in two lines" #a-tag ^a.link
  nth: 1
  Assets:A   10 ABC {2.50 USD, 2020-01-04, "lot"} @ 3 USD
    seen: "here"
  ! Assets:A
2020-01-05 ! ""
  Assets:A  -10 ABC {}
  Assets:A  25.00 USD
2020-01-06 note Assets:A "a note" #t
2020-01-06 event "place" "here"
2020-01-06 query "all" "SELECT *"
2020-01-06 price ABC 3.00 USD
2020-01-06 document Assets:A "x.pdf" ^l
2020-01-06 custom "kind" "text" Assets:A 1.0 TRUE 2020-01-01 2 USD
2020-01-06 custom "nothing"
2020-01-07 close Assets:B资产
"#;

    #[test]
    fn every_kind_goes_there_and_back() {
        let l = load("/l/main.beancount", &One(ALL), Stage::Full);
        assert!(l.errors.is_empty(), "{:?}", l.errors);
        assert_eq!(l.directives.len(), 17, "the ledger's 16 and the pad's");
        let mut reader = Reader::default();
        for d in &l.directives {
            let mut want = (**d).clone();
            // an amount that a balance was off by is found after the plugins
            if let Kind::Balance { diff_amount, .. } = &mut want.kind {
                *diff_amount = None;
            }
            let given = entry(d);
            let got = reader.entry(entry(d), Some((d, &given))).expect("valid");
            assert_eq!(got, want);
        }
    }

    #[test]
    fn what_no_ledger_could_say_is_refused() {
        let mut r = Reader::default();
        for n in ["", "1,000", "NaN", "Infinity", " 1", "1_0", "0x1", "1.2.3"] {
            assert!(number(n).is_err(), "{n:?}");
        }
        for n in ["1", "-0", "1E+1", "0E-8", "+.5", "1234567890.123456789"] {
            assert!(number(n).is_ok(), "{n:?}");
        }
        for d in [
            "2020-1-1",
            "2020-02-30",
            "20200101",
            "+020-01-01",
            "2020-01-01 ",
        ] {
            assert!(date(d).is_err(), "{d:?}");
        }
        for a in [
            "",
            "Assets",
            "Assets:a",
            "Assets:A ",
            "Assets:A\n",
            "Assets:A;",
            "assets:A",
        ] {
            assert!(r.account(a.into()).is_err(), "{a:?}");
        }
        assert!(r.currency("V".into()).is_ok());
        for c in ["", "usd", "USD EUR", "USD\n"] {
            assert!(r.currency(c.into()).is_err(), "{c:?}");
        }
        assert!(r.tags(vec!["a b".into()]).is_err());
        assert!(r.links(vec!["a#b".into()]).is_err());
        assert!(r.tags(vec!["a-b".into()]).is_ok());
        for f in ["", "**", "a", "\n"] {
            assert!(flag(f).is_err(), "{f:?}");
        }
    }
}
