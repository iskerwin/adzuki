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

/// What an entry is: the word after its date, a `custom` one's own, `transaction` for a flag.
pub fn word(text: &str) -> Option<&str> {
    const WORDS: [&str; 10] = [
        "open",
        "close",
        "balance",
        "pad",
        "price",
        "commodity",
        "document",
        "note",
        "event",
        "query",
    ];
    let mut words = text.split_whitespace().skip(1);
    let word = words.next()?;
    if word == "custom" {
        return Some(words.next()?.trim_matches('"'));
    }
    Some(if WORDS.contains(&word) {
        word
    } else {
        "transaction"
    })
}

/// Its kind, as `files` names it.
pub fn kind(text: &str) -> Option<&'static str> {
    Some(match word(text)? {
        "transaction" => "transactions",
        "open" | "close" => "accounts",
        "balance" | "pad" => "balance",
        "price" => "price",
        "commodity" => "commodity",
        "document" => "document",
        "note" | "event" => "note",
        "query" => "query",
        "budget" => "budget",
        "subscription" => "subscriptions",
        _ => return None,
    })
}

/// Whether a file is set for a kind.
pub fn has(s: &Settings, kind: &str) -> bool {
    !said(s.get("files"), kind).is_empty()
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

fn said<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().map_or("", str::trim)
}

impl Settings {
    /// The file the first rule for one of the accounts, or for one above it, sends a transaction to.
    pub fn rule<A: AsRef<str>>(&self, accounts: &[A]) -> Option<&str> {
        let rules = self.get("rules").as_array().into_iter().flatten();
        let mut rules = rules
            .map(|r| (said(r, "account"), said(r, "file")))
            .filter(|(a, f)| !a.is_empty() && !f.is_empty());
        let under = |x: &A, a: &str| {
            let rest = x.as_ref().strip_prefix(a);
            rest.is_some_and(|r| r.is_empty() || r.starts_with(':'))
        };
        let rule = rules.find(|(a, _)| accounts.iter().any(|x| under(x, a)));
        rule.map(|(_, f)| f)
    }

    /// The file set for an entry: its whole path, or the pattern that leads out of the folder.
    pub fn file_for(
        &self,
        kind: &str,
        date: &str,
        accounts: &[String],
    ) -> Option<Result<String, String>> {
        let rule = (kind == "transactions")
            .then(|| self.rule(accounts))
            .flatten();
        let set = rule.map(str::to_owned).or_else(|| {
            let f = said(self.get("files"), kind);
            (!f.is_empty()).then(|| f.to_owned())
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
