//! Tags every transaction that moves more than a limit with `#large`: `plugin "large.wasm" "500 EUR"`.
//! A posting counts by its number as written, in that currency.

wit_bindgen::generate!({ path: "../../crates/adzuki-plugins/wit", world: "plugin" });

use adzuki::plugin::types::{Change, Kind};

struct Large;

impl Guest for Large {
    fn run(
        entries: Vec<Entry>,
        _: Vec<Setting>,
        config: Option<String>,
    ) -> Result<Outcome, String> {
        let config = config.unwrap_or_default();
        let (limit, currency) = config
            .split_once(' ')
            .ok_or("tell it a limit, as \"500 EUR\"")?;
        let limit: f64 = limit.parse().map_err(|_| format!("{limit} is not a number"))?;
        let mut changes = Vec::new();
        for (n, mut entry) in entries.into_iter().enumerate() {
            let Kind::Transaction(t) = &mut entry.kind else {
                continue;
            };
            let large = t.postings.iter().filter_map(|p| p.units.as_ref()).any(|u| {
                // near enough to compare with; never put a number back that went through this
                u.currency == currency && u.number.parse::<f64>().is_ok_and(|n| n.abs() > limit)
            });
            if large && !t.tags.iter().any(|t| t == "large") {
                t.tags.push("large".into());
                changes.push(Change::Replace((n as u32, entry)));
            }
        }
        Ok(Outcome {
            changes,
            problems: Vec::new(),
        })
    }
}

export!(Large);
