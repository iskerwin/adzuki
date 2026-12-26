//! The canonical JSON dump (docs/dump-format.md), field for field what
//! `oracle/dump.py` writes for Python Beancount.

use adzuki_core::data::{
    Amount, CostSpec, CustomType, Directive, Error, Kind, Maybe, Meta, MetaValue, Posting,
    PostingCost,
};
use adzuki_core::{Decimal, path};
use adzuki_engine::Parsed;
use adzuki_syntax::options::OptValue;
use serde_json::{Map, Value, json};

pub const FORMAT: u32 = 3;

/// Options that describe the run rather than the ledger (as in dump.py).
const SKIP_OPTIONS: [&str; 6] = [
    "filename",
    "include",
    "input_hash",
    "dcontext",
    "insert_pythonpath",
    "pythonpath",
];

pub struct Dumper {
    base: String,
}

impl Dumper {
    /// `root` is absolute and normalized.
    pub fn new(root: &str) -> Self {
        Self {
            base: path::dirname(root).to_owned(),
        }
    }

    fn path(&self, p: &str) -> String {
        if path::is_absolute(p) {
            path::relative(&path::normalize(p), &self.base)
        } else {
            p.to_owned()
        }
    }

    pub fn dump(&self, ledger: &Parsed, stage: &str) -> Value {
        let mut files: Vec<String> = ledger.files.iter().map(|f| self.path(&f.path)).collect();
        files.sort();
        let mut options = Map::new();
        for (name, value) in ledger.options.iter() {
            if !SKIP_OPTIONS.contains(&name) {
                options.insert(name.to_owned(), opt_value(value));
            }
        }
        json!({
            "format": FORMAT,
            "engine": "adzuki",
            "version": env!("CARGO_PKG_VERSION"),
            "stage": stage,
            "files": files,
            "options": options,
            "display": ledger.display.currencies().into_iter().map(|c| {
                (c.to_owned(), json!([ledger.display.most_common(c), ledger.display.max(c)]))
            }).collect::<Map<_, _>>(),
            "entries": ledger.directives.iter().map(|d| self.directive(d)).collect::<Vec<_>>(),
            "errors": ledger.errors.iter().map(|e| self.error(e)).collect::<Vec<_>>(),
        })
    }

    fn error(&self, e: &Error) -> Value {
        json!({
            "type": e.kind.name(),
            "file": self.path(&e.file),
            "line": e.line,
            "message": e.message,
        })
    }

    fn meta(&self, m: &Meta) -> Value {
        let mut out = Map::new();
        out.insert("filename".into(), Value::String(self.path(&m.file)));
        out.insert("lineno".into(), json!(m.line));
        for (k, v) in &m.entries {
            let value = match v {
                MetaValue::Str(s) if k == "filename" => Value::String(self.path(s)),
                v => meta_value(v),
            };
            out.insert(k.clone(), value);
        }
        Value::Object(out)
    }

    fn directive(&self, d: &Directive) -> Value {
        let mut o = Map::new();
        o.insert("type".into(), d.type_name().into());
        o.insert("meta".into(), self.meta(&d.meta));
        o.insert("date".into(), d.date.to_string().into());
        let mut put = |k: &str, v: Value| {
            o.insert(k.to_owned(), v);
        };
        match &d.kind {
            Kind::Open {
                account,
                currencies,
                booking,
            } => {
                put("account", account.as_str().into());
                put(
                    "currencies",
                    currencies.as_ref().map_or(Value::Null, |c| json!(c)),
                );
                put("booking", booking.map_or(Value::Null, |b| b.name().into()));
            }
            Kind::Close { account } => put("account", account.as_str().into()),
            Kind::Commodity { currency } => put("currency", currency.as_str().into()),
            Kind::Pad {
                account,
                source_account,
            } => {
                put("account", account.as_str().into());
                put("source_account", source_account.as_str().into());
            }
            Kind::Balance {
                account,
                amount: a,
                tolerance,
                diff_amount,
            } => {
                put("account", account.as_str().into());
                put("amount", amount(a));
                put("tolerance", tolerance.map_or(Value::Null, num));
                put(
                    "diff_amount",
                    diff_amount.as_ref().map_or(Value::Null, amount),
                );
            }
            Kind::Transaction {
                flag,
                payee,
                narration,
                tags,
                links,
                postings,
            } => {
                put("flag", flag.to_string().into());
                put(
                    "payee",
                    payee.as_ref().map_or(Value::Null, |p| p.as_str().into()),
                );
                put("narration", narration.as_str().into());
                put("tags", json!(tags));
                put("links", json!(links));
                put(
                    "postings",
                    postings.iter().map(|p| self.posting(p)).collect(),
                );
            }
            Kind::Note {
                account,
                comment,
                tags,
                links,
            } => {
                put("account", account.as_str().into());
                put("comment", comment.as_str().into());
                put("tags", json!(tags));
                put("links", json!(links));
            }
            Kind::Event { kind, description } => {
                put("type", kind.as_str().into());
                put("description", description.as_str().into());
            }
            Kind::Query { name, query_string } => {
                put("name", name.as_str().into());
                put("query_string", query_string.as_str().into());
            }
            Kind::Price {
                currency,
                amount: a,
            } => {
                put("currency", currency.as_str().into());
                put("amount", amount(a));
            }
            Kind::Document {
                account,
                filename,
                tags,
                links,
            } => {
                put("account", account.as_str().into());
                // dump.py leaves this field as the plain string Python holds.
                put("filename", filename.as_str().into());
                put("tags", json!(tags));
                put("links", json!(links));
            }
            Kind::Custom { kind, values } => {
                // Custom's own "type" field holds the directive type, which
                // dump.py writes over the record's class name.
                put("type", kind.as_str().into());
                put(
                    "values",
                    values.as_ref().map_or(Value::Null, |vs| {
                        vs.iter()
                            .map(|(v, t)| json!({"type": "ValueType", "value": meta_value(v), "dtype": dtype(*t)}))
                            .collect()
                    }),
                );
            }
        }
        Value::Object(o)
    }

    fn posting(&self, p: &Posting) -> Value {
        json!({
            "type": "Posting",
            "account": p.account,
            "units": p.units.as_ref().map_or(missing(), amount),
            "cost": match &p.cost {
                None => Value::Null,
                Some(PostingCost::Spec(c)) => cost_spec(c),
                Some(PostingCost::Cost(c)) => json!({
                    "type": "Cost",
                    "number": num(c.number),
                    "currency": c.currency,
                    "date": c.date.map(|d| d.to_string()),
                    "label": c.label,
                }),
            },
            "price": p.price.as_ref().map_or(Value::Null, amount),
            "flag": p.flag.map(|c| c.to_string()),
            "meta": p.meta.as_ref().map_or(Value::Null, |m| self.meta(m)),
        })
    }
}

fn missing() -> Value {
    json!({"type": "MISSING"})
}

fn num(d: Decimal) -> Value {
    Value::String(d.to_string())
}

fn maybe_num(m: &Maybe<Decimal>) -> Value {
    m.as_option().map_or_else(missing, |d| num(*d))
}

fn maybe_str(m: &Maybe<String>) -> Value {
    m.as_option().map_or_else(missing, |s| s.as_str().into())
}

fn amount(a: &Amount) -> Value {
    json!({"type": "Amount", "number": maybe_num(&a.number), "currency": maybe_str(&a.currency)})
}

fn cost_spec(c: &CostSpec) -> Value {
    json!({
        "type": "CostSpec",
        "number_per": maybe_num(&c.number_per),
        "number_total": c.number_total.as_ref().map_or(Value::Null, maybe_num),
        "currency": maybe_str(&c.currency),
        "date": c.date.map(|d| d.to_string()),
        "label": c.label,
        "merge": c.merge,
    })
}

fn meta_value(v: &MetaValue) -> Value {
    match v {
        MetaValue::Str(s) | MetaValue::Account(s) => s.as_str().into(),
        MetaValue::Number(d) => num(*d),
        MetaValue::Date(d) => d.to_string().into(),
        MetaValue::Bool(b) => (*b).into(),
        MetaValue::Null => Value::Null,
        MetaValue::Amount(a) => amount(a),
        // dump.py writes the dict and drops the default.
        MetaValue::Tolerances(t) => Value::Object(
            t.per_currency
                .iter()
                .map(|(c, d)| (c.clone(), num(*d)))
                .collect(),
        ),
    }
}

fn dtype(t: CustomType) -> Value {
    match t {
        CustomType::Str => "str",
        CustomType::Decimal => "Decimal",
        CustomType::Date => "date",
        CustomType::Bool => "bool",
        CustomType::Amount => "Amount",
        // `beancount.core.account.TYPE` is this string, not a type.
        CustomType::Account => "<AccountDummy>",
    }
    .into()
}

fn opt_value(v: &OptValue) -> Value {
    match v {
        OptValue::Null => Value::Null,
        OptValue::Bool(b) => (*b).into(),
        OptValue::Int(i) => (*i).into(),
        OptValue::Str(s) => s.as_str().into(),
        OptValue::Decimal(d) => num(*d),
        OptValue::Booking(b) => b.name().into(),
        OptValue::Plugin(name, config) => json!([name, config]),
        OptValue::List(items) => items.iter().map(opt_value).collect(),
        OptValue::Dict(items) => {
            Value::Object(items.iter().map(|(k, d)| (k.clone(), num(*d))).collect())
        }
        OptValue::Set(items) => {
            let mut items = items.clone();
            items.sort();
            json!(items)
        }
    }
}
