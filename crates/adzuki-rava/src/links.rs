//! The links a ledger puts in the sidebar (`custom "fava-sidebar-link" NAME URL`) and its `default-page`, written for
//! Fava's addresses: each as this server's.

use adzuki_core::data::{Directive, Kind, MetaValue};

use crate::page::{Ask, Link, Place};
use crate::url;

/// Fava's pages, and ours.
const PAGES: [(&str, &str); 12] = [
    ("income_statement", "/income-statement/"),
    ("balance_sheet", "/balance-sheet/"),
    ("trial_balance", "/trial-balance/"),
    ("journal", "/journal/"),
    ("query", "/query/"),
    ("holdings", "/holdings/"),
    ("commodities", "/prices/"),
    ("documents", "/documents/"),
    ("events", "/events/"),
    ("statistics", "/statistics/"),
    ("options", "/options/"),
    ("errors", "/errors/"),
];

/// The names and addresses the ledger gives, those that aren't text left out.
pub fn given<'a>(entries: impl Iterator<Item = &'a Directive>) -> Vec<(String, String)> {
    let link = |d: &Directive| match &d.kind {
        Kind::Custom {
            kind,
            values: Some(v),
        } if kind == "fava-sidebar-link" => match v.as_slice() {
            [(MetaValue::Str(name), _), (MetaValue::Str(to), _), ..] => {
                Some((name.clone(), to.clone()))
            }
            _ => None,
        },
        _ => None,
    };
    entries.filter_map(link).collect()
}

/// The sidebar's links on the page at `path`, those that lead nowhere here left out.
pub fn sidebar(links: &[(String, String)], ask: &Ask, place: &Place) -> Vec<Link> {
    let link = |(name, to): &(String, String)| {
        let href = if to.starts_with("https://") || to.starts_with("http://") {
            to.clone()
        } else {
            let (path, query) = to.split_once('?').unwrap_or((to, ""));
            match path.trim_matches('/') {
                "jump" => turned(ask, place, query, false),
                "toggle" => turned(ask, place, query, true),
                _ => format!("{}{}", ask.base, page(to)?),
            }
        };
        Some(Link {
            name: name.clone(),
            href,
            current: false,
            count: 0,
        })
    };
    links.iter().filter_map(link).collect()
}

/// Our address for one of Fava's: `../income_statement?time=2014`, `/my-ledger/account/Assets:Bank/changes/`.
pub fn page(to: &str) -> Option<String> {
    let to = to.split('#').next().unwrap_or("");
    let (path, query) = to.split_once('?').unwrap_or((to, ""));
    let mut parts = path.split('/').filter(|p| !p.is_empty() && *p != "..");
    let mut params = url::all(query);
    let ours = loop {
        let part = parts.next()?;
        if part == "account" {
            let name = url::path_part(parts.next()?);
            if let Some(view @ ("changes" | "balances")) = parts.next() {
                params.push(("view".to_owned(), view.to_owned()));
            }
            break crate::page::account_path(&name);
        }
        let known = PAGES
            .iter()
            .find(|(fava, ours)| part == *fava || part == ours.trim_matches('/'));
        if let Some((_, ours)) = known {
            break (*ours).to_owned();
        }
    };
    Some(ours + &written(&params))
}

/// Fava's `/jump` and `/toggle`: this page with some parameters set, or with `toggle` taken away where they already are.
fn turned(ask: &Ask, place: &Place, query: &str, toggle: bool) -> String {
    let mut now = ask.params();
    now.extend(ask.own(place));
    let mut now: Vec<(String, String)> = now.into_iter().map(|(k, v)| (k.to_owned(), v)).collect();
    for (key, value) in url::all(query) {
        let current = now
            .iter()
            .find(|(k, _)| *k == key)
            .map_or(String::new(), |(_, v)| v.clone());
        now.retain(|(k, _)| *k != key);
        let value = match (toggle, &*key) {
            (true, "filter") => {
                let padded = format!(" {current} ");
                let ours = format!(" {value} ");
                if padded.contains(&ours) {
                    padded.replacen(&ours, " ", 1).trim().to_owned()
                } else {
                    format!("{current} {value}").trim().to_owned()
                }
            }
            (true, _) if current == value => String::new(),
            _ => value,
        };
        now.push((key, value));
    }
    format!("{}{}{}", ask.base, place.path(), written(&now))
}

fn written(params: &[(String, String)]) -> String {
    let params: Vec<(String, &str)> = params.iter().map(|(k, v)| (url::encode(k), &**v)).collect();
    let params: Vec<(&str, &str)> = params.iter().map(|(k, v)| (&**k, *v)).collect();
    url::query(&params)
}

#[cfg(test)]
mod tests {
    use super::page;

    #[test]
    fn favas_addresses_are_ours() {
        let is = |to: &str, ours: &str| assert_eq!(page(to).as_deref(), Some(ours), "{to}");
        is(
            "../income_statement?time=2014",
            "/income-statement/?time=2014",
        );
        is(
            "/my-ledger/balance_sheet/?time=year-2+-+year",
            "/balance-sheet/?time=year-2%20-%20year",
        );
        is(
            "account/Assets:Bank/changes/?interval=day",
            "/account/Assets:Bank/?interval=day&view=changes",
        );
        is("commodities/", "/prices/");
        assert_eq!(page("/my-ledger/extension/Mine/"), None);
        assert_eq!(page("javascript:alert(1)"), None);
    }
}
