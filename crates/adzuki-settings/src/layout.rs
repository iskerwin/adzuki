//! Which file an entry goes to: the settings' `rules` and `files`.

use adzuki_core::path;
use serde_json::Value;

use crate::Settings;

/// The kinds a file can be set for, as `files` names them.
pub const KINDS: [&str; 10] = [
    "transactions",
    "accounts",
    "balance",
    "price",
    "commodity",
    "budget",
    "subscriptions",
    "document",
    "note",
    "query",
];

/// The kind of an entry, by the word after its date.
pub fn kind(text: &str) -> Option<&'static str> {
    let mut words = text.split_whitespace().skip(1);
    Some(match words.next()? {
        "open" | "close" => "accounts",
        "balance" | "pad" => "balance",
        "price" => "price",
        "commodity" => "commodity",
        "document" => "document",
        "note" | "event" => "note",
        "query" => "query",
        "custom" => match words.next()? {
            "\"budget\"" => "budget",
            "\"subscription\"" => "subscriptions",
            _ => return None,
        },
        _ => "transactions",
    })
}

/// `{year}`, `{month}`, `{root}` and `{root_lower}` filled in.
pub fn filled(pattern: &str, date: &str, account: &str) -> String {
    let root = account.split(':').next().unwrap_or("");
    pattern
        .replace("{year}", date.get(..4).unwrap_or(""))
        .replace("{month}", date.get(5..7).unwrap_or(""))
        .replace("{root_lower}", &root.to_lowercase())
        .replace("{root}", root)
}

/// Whether a pattern stays in the settings' folder.
pub fn fits(pattern: &str) -> bool {
    let up = path::normalize(pattern);
    !path::is_absolute(pattern) && !pattern.contains('\\') && up != ".." && !up.starts_with("../")
}

impl Settings {
    /// The file set for an entry: its whole path, or the pattern that leads out of the folder.
    pub fn file_for(
        &self,
        kind: &str,
        date: &str,
        accounts: &[String],
    ) -> Option<Result<String, String>> {
        let text = |v: &Value, k: &str| v[k].as_str().map_or("", str::trim).to_owned();
        let rules = self.get("rules").as_array().into_iter().flatten();
        let rule = rules
            .map(|r| (text(r, "account"), text(r, "file")))
            .filter(|(a, f)| kind == "transactions" && !a.is_empty() && !f.is_empty())
            .find(|(a, _)| {
                let on = |x: &String| {
                    x.strip_prefix(a.as_str())
                        .is_some_and(|r| r.is_empty() || r.starts_with(':'))
                };
                accounts.iter().any(on)
            });
        let set = rule.map(|(_, f)| f).or_else(|| {
            let f = text(self.get("files"), kind);
            (!f.is_empty()).then_some(f)
        })?;
        Some(self.placed(&set, date, accounts))
    }

    /// The whole path of a pattern.
    pub fn placed(&self, pattern: &str, date: &str, accounts: &[String]) -> Result<String, String> {
        let name = filled(pattern, date, accounts.first().map_or("", String::as_str));
        if !fits(&name) {
            return Err(name);
        }
        Ok(path::normalize(&path::join(self.folder(), &name)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_rule_goes_before_a_kind() {
        let v = json!({"rules": [{"account": "Assets:Invest", "file": "invest/{year}.bean"}],
            "files": {"transactions": "journals/{year}-{month}.bean", "accounts": "{root_lower}.bean", "note": "../x"}});
        let s = Settings {
            path: "/l/ledger-x.json".to_owned(),
            all: v.as_object().unwrap().clone(),
            ..Settings::default()
        };
        let of = |kind: &str, account: &str| s.file_for(kind, "2027-01-02", &[account.to_owned()]);
        let ok = |s: &str| Some(Ok(s.to_owned()));
        assert_eq!(
            of("transactions", "Assets:Invest:A"),
            ok("/l/invest/2027.bean")
        );
        assert_eq!(
            of("transactions", "Assets:Investor"),
            ok("/l/journals/2027-01.bean")
        );
        assert_eq!(of("accounts", "Income:Pay"), ok("/l/income.bean"));
        assert_eq!(of("balance", "Income:Pay"), None);
        assert_eq!(of("note", "Income:Pay"), Some(Err("../x".to_owned())));
    }

    #[test]
    fn an_entry_says_its_kind() {
        for (text, is) in [
            ("2027-01-02 * \"a\"", Some("transactions")),
            ("2027-01-02 open Assets:A", Some("accounts")),
            ("2027-01-02 custom \"budget\" Expenses:A", Some("budget")),
            ("2027-01-02 custom \"recurring\" \"x\"", None),
        ] {
            assert_eq!(kind(text), is, "{text}");
        }
    }
}
