//! The account tree Fava's tree reports show (`fava.core.tree.Tree`): every opened account and every account a
//! posting names, with their parents; each node's own balance and its subtree's.

use std::collections::{BTreeMap, HashMap};

use adzuki_core::data::{Directive, Kind, Maybe, PostingCost};
use adzuki_core::{Date, Decimal};
use adzuki_query::render::json_string;

use crate::inventory::{Balance, Conversion, Totals};
use crate::prices::Prices;

#[derive(Default)]
struct Node {
    balance: Balance,
    balance_children: Balance,
    /// In the order they were made; shown sorted.
    children: Vec<String>,
    has_txns: bool,
}

pub struct Tree {
    nodes: HashMap<String, Node>,
}

fn parent(name: &str) -> &str {
    name.rsplit_once(':').map_or("", |(p, _)| p)
}

impl Tree {
    /// From entries, as Fava builds it: opened accounts first made, then each account's postings summed and added
    /// in name order.
    pub fn new<'a>(entries: impl IntoIterator<Item = &'a Directive>) -> Self {
        let mut t = Self {
            nodes: HashMap::new(),
        };
        t.make("");
        let mut balances: BTreeMap<String, Balance> = BTreeMap::new();
        for d in entries {
            match &d.kind {
                Kind::Open { account, .. } => t.make(account),
                Kind::Transaction { postings, .. } => {
                    for p in postings {
                        let b = balances.entry(p.account.clone()).or_default();
                        if let Some(u) = &p.units
                            && let (Maybe::Some(n), Maybe::Some(c)) = (&u.number, &u.currency)
                        {
                            let cost = match &p.cost {
                                Some(PostingCost::Cost(c)) => Some(c),
                                _ => None,
                            };
                            b.add(&(c.clone(), cost.cloned()), *n);
                        }
                    }
                }
                _ => {}
            }
        }
        for (name, b) in balances {
            t.insert(&name, &b);
        }
        t
    }

    /// `get(name, insert=True)`: the account and its parents, made if missing.
    fn make(&mut self, name: &str) {
        if self.nodes.contains_key(name) {
            return;
        }
        if !name.is_empty() {
            let p = parent(name).to_owned();
            self.make(&p);
            if let Some(n) = self.nodes.get_mut(&p) {
                n.children.push(name.to_owned());
            }
        }
        self.nodes.insert(name.to_owned(), Node::default());
    }

    /// Adds `b` to the account's balance and to its and its ancestors' subtree balances.
    pub fn insert(&mut self, name: &str, b: &Balance) {
        self.make(name);
        if let Some(n) = self.nodes.get_mut(name) {
            n.balance.add_counter(b);
            n.balance_children.add_counter(b);
            n.has_txns = true;
        }
        let mut a = name;
        while !a.is_empty() {
            a = parent(a);
            if let Some(n) = self.nodes.get_mut(a) {
                n.balance_children.add_counter(b);
            }
        }
    }

    /// The account's node as JSON: its balances converted, its children sorted by name. An account not in the tree
    /// is an empty node, as Fava's `get` gives.
    pub fn json(
        &self,
        name: &str,
        conversion: &Conversion,
        prices: &Prices,
        date: Option<Date>,
    ) -> String {
        let empty = Node::default();
        let n = self.nodes.get(name).unwrap_or(&empty);
        let mut children: Vec<&String> = n.children.iter().collect();
        children.sort();
        let children: Vec<String> = children
            .iter()
            .map(|c| self.json(c, conversion, prices, date))
            .collect();
        format!(
            "{{\"account\":{},\"balance\":{},\"balance_children\":{},\"children\":[{}],\"has_txns\":{}}}",
            json_string(name),
            totals_json(&conversion.apply(&n.balance, prices, date)),
            totals_json(&conversion.apply(&n.balance_children, prices, date)),
            children.join(","),
            n.has_txns
        )
    }
}

/// Totals as a JSON object by currency, sorted, each number exact.
fn totals_json(t: &Totals) -> String {
    let sorted: BTreeMap<&String, &Decimal> = t.iter().collect();
    let items: Vec<String> = sorted
        .iter()
        .map(|(c, n)| format!("{}:{n}", json_string(c)))
        .collect();
    format!("{{{}}}", items.join(","))
}
