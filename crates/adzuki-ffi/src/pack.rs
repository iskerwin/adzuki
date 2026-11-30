//! The packed form of a [`Ledger`], for `load_packed`.
//!
//! UniFFI's generated Swift reads a large record slowly (about 150 ms for a
//! ledger of 9,000 directives), mostly because it makes a new `String` for
//! every account and currency. The packed form writes each distinct string
//! once, in a table, and refers to it by index; `apple/AdzukiPacked.swift`
//! decodes it into the same generated Swift types.
//!
//! Layout, little-endian:
//! - `ADZ1`, then the string table: a `u32` count, each string a `u32` byte
//!   length and its UTF-8;
//! - then the ledger, field by field in declaration order: a string is a `u32`
//!   table index, `u32` and `i64` as they are, `bool` and option tags one byte
//!   (0 none, 1 some), a list a `u32` count then its items, an enum a one-byte
//!   case index (declaration order) then that case's fields.
//!
//! `load_delta`'s form starts `ADZ2` and the same string table, then the `u64`s `base` (the load it is the change
//! from, 0 for none) and `generation` (this load's number), then the ledger with `directives` as runs: a `u32`
//! count of runs, each a byte 0 with a `u32` start and a `u32` length (that many of `base`'s directives from the
//! start), or a byte 1 with a `u32` count and that many directives.

use std::collections::HashMap;

use crate::LedgerError;
use crate::ledger::*;

pub(crate) const MAGIC: &[u8; 4] = b"ADZ1";
pub(crate) const DELTA: &[u8; 4] = b"ADZ2";

#[derive(Default)]
pub(crate) struct Packer {
    body: Vec<u8>,
    index: HashMap<String, u32>,
    table: Vec<String>,
}

impl Packer {
    fn byte(&mut self, b: u8) {
        self.body.push(b);
    }

    fn u32(&mut self, n: u32) {
        self.body.extend_from_slice(&n.to_le_bytes());
    }

    fn len(&mut self, n: usize) {
        self.u32(u32::try_from(n).expect("fewer than 4G items"));
    }

    fn str(&mut self, s: &str) {
        let i = match self.index.get(s) {
            Some(&i) => i,
            None => {
                let i = u32::try_from(self.table.len()).expect("fewer than 4G strings");
                self.index.insert(s.to_owned(), i);
                self.table.push(s.to_owned());
                i
            }
        };
        self.u32(i);
    }

    pub(crate) fn finish(self) -> Vec<u8> {
        self.finish_as(MAGIC)
    }

    fn finish_as(self, magic: &[u8; 4]) -> Vec<u8> {
        let size: usize = self.table.iter().map(|s| 4 + s.len()).sum();
        let mut out = Vec::with_capacity(8 + size + self.body.len());
        out.extend_from_slice(magic);
        out.extend_from_slice(&(self.table.len() as u32).to_le_bytes());
        for s in &self.table {
            out.extend_from_slice(&(s.len() as u32).to_le_bytes());
            out.extend_from_slice(s.as_bytes());
        }
        out.extend_from_slice(&self.body);
        out
    }
}

pub(crate) trait Pack {
    fn pack(&self, p: &mut Packer);
}

impl Pack for String {
    fn pack(&self, p: &mut Packer) {
        p.str(self);
    }
}

impl Pack for u32 {
    fn pack(&self, p: &mut Packer) {
        p.u32(*self);
    }
}

impl Pack for i64 {
    fn pack(&self, p: &mut Packer) {
        p.body.extend_from_slice(&self.to_le_bytes());
    }
}

impl Pack for bool {
    fn pack(&self, p: &mut Packer) {
        p.byte(u8::from(*self));
    }
}

impl<T: Pack> Pack for Option<T> {
    fn pack(&self, p: &mut Packer) {
        match self {
            None => p.byte(0),
            Some(v) => {
                p.byte(1);
                v.pack(p);
            }
        }
    }
}

impl<T: Pack> Pack for Vec<T> {
    fn pack(&self, p: &mut Packer) {
        p.len(self.len());
        for v in self {
            v.pack(p);
        }
    }
}

macro_rules! record {
    ($($t:ident { $($f:ident),* })*) => {$(
        impl Pack for $t {
            fn pack(&self, p: &mut Packer) {
                $(self.$f.pack(p);)*
            }
        }
    )*};
}

record! {
    Ledger { files, directives, errors, options }
    LedgerError { kind, file, line, message }
    OptionEntry { name, value }
    OptionPair { key, value }
    Directive { date, file, line, source, meta, kind }
    SourceRange { file, start, end, first_line, last_line }
    MetaEntry { key, value }
    CurrencyNumber { currency, number }
    Amount { number, currency }
    Posting { account, units, cost, price, flag, meta, line }
    CustomValue { value, type_name }
}

/// One enum case: its index, then its fields.
macro_rules! case {
    ($p:expr, $i:expr $(, $f:expr)*) => {{
        $p.byte($i);
        $($f.pack($p);)*
    }};
}

impl Pack for OptionValue {
    fn pack(&self, p: &mut Packer) {
        match self {
            Self::Null => case!(p, 0),
            Self::Bool { value } => case!(p, 1, value),
            Self::Int { value } => case!(p, 2, value),
            Self::Str { value } => case!(p, 3, value),
            Self::Number { value } => case!(p, 4, value),
            Self::List { items } => case!(p, 5, items),
            Self::Pairs { items } => case!(p, 6, items),
        }
    }
}

impl Pack for MetaValue {
    fn pack(&self, p: &mut Packer) {
        match self {
            Self::Str { value } => case!(p, 0, value),
            Self::Account { value } => case!(p, 1, value),
            Self::Number { value } => case!(p, 2, value),
            Self::Date { value } => case!(p, 3, value),
            Self::Bool { value } => case!(p, 4, value),
            Self::Null => case!(p, 5),
            Self::Amount { value } => case!(p, 6, value),
            Self::Tolerances {
                per_currency,
                default,
            } => case!(p, 7, per_currency, default),
        }
    }
}

impl Pack for PostingCost {
    fn pack(&self, p: &mut Packer) {
        match self {
            Self::Cost {
                number,
                currency,
                date,
                label,
            } => case!(p, 0, number, currency, date, label),
            Self::Spec {
                number_per,
                number_total,
                has_total,
                currency,
                date,
                label,
                merge,
            } => case!(
                p,
                1,
                number_per,
                number_total,
                has_total,
                currency,
                date,
                label,
                merge
            ),
        }
    }
}

impl Pack for DirectiveKind {
    fn pack(&self, p: &mut Packer) {
        match self {
            Self::Open {
                account,
                currencies,
                booking,
            } => case!(p, 0, account, currencies, booking),
            Self::Close { account } => case!(p, 1, account),
            Self::Commodity { currency } => case!(p, 2, currency),
            Self::Pad {
                account,
                source_account,
            } => case!(p, 3, account, source_account),
            Self::Balance {
                account,
                amount,
                tolerance,
                diff_amount,
            } => case!(p, 4, account, amount, tolerance, diff_amount),
            Self::Transaction {
                flag,
                payee,
                narration,
                tags,
                links,
                postings,
            } => case!(p, 5, flag, payee, narration, tags, links, postings),
            Self::Note {
                account,
                comment,
                tags,
                links,
            } => case!(p, 6, account, comment, tags, links),
            Self::Event { kind, description } => case!(p, 7, kind, description),
            Self::Query { name, query_string } => case!(p, 8, name, query_string),
            Self::Price { currency, amount } => case!(p, 9, currency, amount),
            Self::Document {
                account,
                filename,
                tags,
                links,
            } => case!(p, 10, account, filename, tags, links),
            Self::Custom { kind, values } => case!(p, 11, kind, values),
        }
    }
}

pub(crate) fn pack(ledger: &Ledger) -> Vec<u8> {
    let mut p = Packer::default();
    ledger.pack(&mut p);
    p.finish()
}

pub(crate) fn pack_delta(
    delta: &Delta,
    directives: &[Directive],
    base: u64,
    generation: u64,
) -> Vec<u8> {
    let mut p = Packer::default();
    p.body.extend_from_slice(&base.to_le_bytes());
    p.body.extend_from_slice(&generation.to_le_bytes());
    delta.files.pack(&mut p);
    // runs of directives the same as base's consecutive ones (0, start there), and runs of others (1, start here)
    let mut runs: Vec<(u8, usize, usize)> = vec![];
    for (i, same) in delta.same.iter().enumerate() {
        match (same, runs.last_mut()) {
            (Some(j), Some((0, start, len))) if *start + *len == *j as usize => *len += 1,
            (Some(j), _) => runs.push((0, *j as usize, 1)),
            (None, Some((1, _, len))) => *len += 1,
            (None, _) => runs.push((1, i, 1)),
        }
    }
    p.len(runs.len());
    for (kind, start, len) in runs {
        p.byte(kind);
        if kind == 0 {
            p.len(start);
            p.len(len);
        } else {
            p.len(len);
            for d in &directives[start..start + len] {
                d.pack(&mut p);
            }
        }
    }
    delta.errors.pack(&mut p);
    delta.options.pack(&mut p);
    p.finish_as(DELTA)
}
