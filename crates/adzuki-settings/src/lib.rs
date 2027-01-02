//! `ledger-x.json`: the settings a ledger's folder keeps for every device that opens it, shared with Ledger X. Only what
//! is changed is written; everything else in the file stays, what isn't known here too (docs/shared.md).

use std::io::ErrorKind;

use adzuki_core::path;
use serde_json::{Map, Value};

pub mod layout;

pub const FILE: &str = "ledger-x.json";

/// The file as it was read.
#[derive(Clone, Debug, Default)]
pub struct Settings {
    /// Where the file is, or would be.
    pub path: String,
    /// Its text; `None` when there is none.
    pub text: Option<String>,
    /// Why it can't be read. Nothing is written over it then.
    pub broken: Option<String>,
    all: Map<String, Value>,
}

fn read(path: &str) -> (Option<String>, Option<String>, Map<String, Value>) {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            return (None, None, Map::new());
        }
        Err(e) => return (None, Some(e.to_string()), Map::new()),
    };
    let (broken, all) = parse(&text);
    (Some(text), broken, all)
}

fn parse(text: &str) -> (Option<String>, Map<String, Value>) {
    match serde_json::from_str(text) {
        Ok(Value::Object(all)) => (None, all),
        Ok(_) => (Some("not an object".to_owned()), Map::new()),
        Err(e) => (Some(e.to_string()), Map::new()),
    }
}

/// The settings file of the ledger whose main file is `main`: beside it, or in a folder above when that one says it is
/// for this ledger.
pub fn find(main: &str) -> Option<String> {
    let s = Settings::of(main);
    (s.text.is_some() || s.broken.is_some()).then_some(s.path)
}

impl Settings {
    /// The settings an app has read by itself: the file's text, or `None` when there is none.
    pub fn from_text(text: Option<String>) -> Self {
        let (broken, all) = text.as_deref().map_or_else(Default::default, parse);
        Self {
            path: String::new(),
            text,
            broken,
            all,
        }
    }

    pub fn of(main: &str) -> Self {
        let beside = path::join(path::dirname(main), FILE);
        let mut at = path::dirname(main).to_owned();
        loop {
            let file = path::join(&at, FILE);
            let (text, broken, all) = read(&file);
            let named = all.get("main").and_then(Value::as_str);
            let named = named.map(str::trim).filter(|m| !m.is_empty());
            let ours = file == beside
                || named.is_some_and(|m| path::normalize(&path::join(&at, m)) == main);
            if ours && (text.is_some() || broken.is_some()) {
                return Self {
                    path: file,
                    text,
                    broken,
                    all,
                };
            }
            let up = path::dirname(&at);
            if up == at || up.is_empty() {
                break;
            }
            at = up.to_owned();
        }
        Self {
            path: beside,
            ..Self::default()
        }
    }

    /// Whether the ledger has the file, and it can be read.
    pub fn there(&self) -> bool {
        self.text.is_some() && self.broken.is_none()
    }

    /// The folder its paths start from.
    pub fn folder(&self) -> &str {
        path::dirname(&self.path)
    }

    pub fn get(&self, key: &str) -> &Value {
        self.all.get(key).unwrap_or(&Value::Null)
    }

    /// A text that says something.
    pub fn text_of(&self, key: &str) -> Option<&str> {
        let s = self.get(key).as_str().map(str::trim);
        s.filter(|s| !s.is_empty())
    }

    pub fn list(&self, key: &str) -> Vec<&str> {
        texts(self.get(key))
    }

    /// One part of the categories' style: `icons`, `titles`, `colors`, `order` or `hidden`.
    pub fn style(&self, part: &str) -> &Value {
        self.get("categories").get(part).unwrap_or(&Value::Null)
    }

    pub fn style_of(&self, part: &str, group: &str) -> Option<&str> {
        let s = self.style(part).get(group)?.as_str()?.trim();
        (!s.is_empty()).then_some(s)
    }

    /// The categories under a root (`Expenses`) as they were put by hand.
    pub fn order(&self, root: &str) -> Vec<&str> {
        let all = self.style("order").get(format!("{root}:"));
        all.map_or_else(Vec::new, texts)
    }

    /// The file's text after `change`; `None` when it says the same.
    pub fn changed(&self, change: impl FnOnce(&mut Map<String, Value>)) -> Option<String> {
        let mut all = self.all.clone();
        change(&mut all);
        if all == self.all {
            return None;
        }
        // the phone's spacing, unless the file was written with another
        let wide = self.text.as_deref().is_none_or(|t| !t.contains("\": "));
        let mut out = String::new();
        write(&Value::Object(all), wide, 0, &mut out);
        out.push('\n');
        Some(out)
    }
}

pub fn texts(v: &Value) -> Vec<&str> {
    let all = v.as_array().into_iter().flatten();
    all.filter_map(Value::as_str).collect()
}

/// `value` under `key`; one that says nothing takes the key away.
pub fn set(at: &mut Map<String, Value>, key: &str, value: Value) {
    let nothing = match &value {
        Value::Null => true,
        Value::String(s) => s.trim().is_empty(),
        Value::Array(a) => a.is_empty(),
        Value::Object(o) => o.is_empty(),
        _ => false,
    };
    if nothing {
        at.remove(key);
    } else {
        at.insert(key.to_owned(), value);
    }
}

/// Changes the object under `key`, which is there from then on only if something is in it. One of another kind is
/// begun anew: nothing could read it.
pub fn within(
    at: &mut Map<String, Value>,
    key: &str,
    change: impl FnOnce(&mut Map<String, Value>),
) {
    let mut inner = match at.get(key) {
        Some(Value::Object(o)) => o.clone(),
        _ => Map::new(),
    };
    change(&mut inner);
    set(at, key, Value::Object(inner));
}

/// Changes the list of texts under `key`.
pub fn list(at: &mut Map<String, Value>, key: &str, change: impl FnOnce(&mut Vec<String>)) {
    let mut all: Vec<String> = at.get(key).map_or_else(Vec::new, |v| {
        texts(v).into_iter().map(str::to_owned).collect()
    });
    change(&mut all);
    set(at, key, all.into());
}

/// JSON as Apple's encoder lays it out, its keys in order: two spaces a level, and one before a colon if `wide`.
fn write(v: &Value, wide: bool, depth: usize, out: &mut String) {
    let line = |out: &mut String, depth: usize| {
        out.push('\n');
        out.push_str(&"  ".repeat(depth));
    };
    match v {
        Value::Object(o) => {
            let mut all: Vec<_> = o.iter().collect();
            all.sort_by_key(|(k, _)| *k);
            out.push('{');
            for (i, (k, v)) in all.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                line(out, depth + 1);
                out.push_str(&Value::String((*k).clone()).to_string());
                out.push_str(if wide { " : " } else { ": " });
                write(v, wide, depth + 1, out);
            }
            if all.is_empty() && wide {
                out.push('\n');
            }
            if !all.is_empty() || wide {
                line(out, depth);
            }
            out.push('}');
        }
        Value::Array(a) => {
            out.push('[');
            for (i, v) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                line(out, depth + 1);
                write(v, wide, depth + 1, out);
            }
            if a.is_empty() && wide {
                out.push('\n');
            }
            if !a.is_empty() || wide {
                line(out, depth);
            }
            out.push(']');
        }
        v => out.push_str(&v.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(text: &str) -> Settings {
        Settings {
            text: Some(text.to_owned()),
            all: serde_json::from_str(text).unwrap(),
            ..Settings::default()
        }
    }

    const PHONE: &str = "{\n  \"categories\" : {\n    \"icons\" : {\n      \"Expenses:Food\" : \"some.new.symbol\"\n    }\n  },\n  \"files\" : {\n    \"price\" : \"a/b.bean\"\n  },\n  \"large_expense\" : 500,\n  \"later\" : [\n    1.5,\n    true\n  ]\n}\n";

    #[test]
    fn only_what_is_changed_differs() {
        let s = of(PHONE);
        let now = s
            .changed(|all| {
                within(all, "categories", |c| {
                    within(c, "titles", |t| set(t, "Expenses:Food", "吃喝".into()));
                });
            })
            .unwrap();
        let added = "    },\n    \"titles\" : {\n      \"Expenses:Food\" : \"吃喝\"\n    }\n  },\n";
        assert_eq!(now, PHONE.replacen("    }\n  },\n", added, 1));
        // and taken away again, nothing is left of it
        let back = of(&now).changed(|all| {
            within(all, "categories", |c| {
                within(c, "titles", |t| set(t, "Expenses:Food", " ".into()));
            });
        });
        assert_eq!(back.as_deref(), Some(PHONE));
        assert_eq!(s.changed(|_| ()), None);
    }

    #[test]
    fn another_spacing_is_kept() {
        let tight = PHONE.replace("\" : ", "\": ");
        let now = of(&tight).changed(|all| set(all, "default_currency", "CNY".into()));
        let first = "  \"default_currency\": \"CNY\",\n  \"files\"";
        assert_eq!(now.unwrap(), tight.replacen("  \"files\"", first, 1));
    }
}
