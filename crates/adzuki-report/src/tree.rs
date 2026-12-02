//! The account tree Fava's tree reports show (`fava.core.tree.Tree`): every opened account and every account a
//! posting names, with their parents; each node's own balance and its subtree's.

use std::collections::{BTreeMap, HashMap};

use adzuki_core::data::{Directive, Kind, Maybe, PostingCost};
use adzuki_core::{Date, Decimal};
use adzuki_query::render::json_string;

use adzuki_syntax::options::Options;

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

    /// The node of an account; an account not in the tree is an empty node, as Fava's `get` gives.
    fn node(&self, name: &str) -> &Node {
        static EMPTY: std::sync::LazyLock<Node> = std::sync::LazyLock::new(Node::default);
        self.nodes.get(name).unwrap_or(&EMPTY)
    }

    /// The account's subtree as JSON (`serialise`): its balances converted, its children sorted by name.
    pub fn json(&self, name: &str, view: &View) -> String {
        let n = self.node(name);
        let mut children: Vec<&String> = n.children.iter().collect();
        children.sort();
        let children: Vec<String> = children.iter().map(|c| self.json(c, view)).collect();
        view.node_json(name, n, &children)
    }

    /// `cap`: the period closed into Equity, as Fava's balance sheet shows it. Conversions are booked to the current
    /// conversions account, what is left (unrealized gains) to the unrealized gains account, and Income and Expenses
    /// to current earnings. Each is inserted even when empty.
    pub fn cap(&mut self, options: &Options) {
        let [_, _, equity, income, expenses] = options.root_names();
        let leaf = |o: &str| format!("{equity}:{}", options.str(o).unwrap_or(""));
        let mut conversions = Balance::default();
        for (currency, n) in Conversion::AtCost
            .apply(&self.node("").balance_children, &Prices::default(), None)
            .iter()
        {
            conversions.set(&(currency.clone(), None), -*n);
        }
        self.insert(&leaf("account_current_conversions"), &conversions);
        let unrealized = self.node("").balance_children.neg();
        self.insert(&leaf("account_unrealized_gains"), &unrealized);
        let earnings = leaf("account_current_earnings");
        let b = self.node(income).balance_children.clone();
        self.insert(&earnings, &b);
        let b = self.node(expenses).balance_children.clone();
        self.insert(&earnings, &b);
    }

    /// `net_profit`: Income and Expenses summed into one account of its own, as JSON.
    pub fn net_profit(&self, options: &Options, name: &str, view: &View) -> String {
        let [_, _, _, income, expenses] = options.root_names();
        let mut sum = self.node(income).balance_children.clone();
        sum.add_counter(&self.node(expenses).balance_children);
        let mut t = Self {
            nodes: HashMap::new(),
        };
        t.make("");
        t.insert(name, &sum);
        t.json(name, view)
    }

    /// The account's own balance in units, in Fava's order.
    pub fn units(&self, name: &str) -> Totals {
        Conversion::Units.apply(&self.node(name).balance, &Prices::default(), None)
    }

    /// Each account's own balance, converted, as a JSON object by account.
    pub fn balances_json(&self, view: &View) -> String {
        let sorted: BTreeMap<&String, &Node> = self.nodes.iter().collect();
        let items: Vec<String> = sorted
            .iter()
            .map(|(a, n)| format!("{}:{}", json_string(a), view.totals(&n.balance)))
            .collect();
        format!("{{{}}}", items.join(","))
    }
}

/// How a report shows balances: the conversion, the prices and the day they are taken on, and whether each node also
/// shows its cost (Fava does with the `at_value` conversion).
pub struct View<'a> {
    pub conversion: &'a Conversion,
    pub prices: &'a Prices,
    pub date: Option<Date>,
    pub with_cost: bool,
}

impl View<'_> {
    fn totals(&self, b: &Balance) -> String {
        totals_json(&self.conversion.apply(b, self.prices, self.date))
    }

    fn node_json(&self, name: &str, n: &Node, children: &[String]) -> String {
        let cost = if self.with_cost {
            let at_cost =
                |b: &Balance| totals_json(&Conversion::AtCost.apply(b, self.prices, None));
            format!(
                ",\"cost\":{},\"cost_children\":{}",
                at_cost(&n.balance),
                at_cost(&n.balance_children)
            )
        } else {
            String::new()
        };
        format!(
            "{{\"account\":{},\"balance\":{},\"balance_children\":{},\"children\":[{}],\"has_txns\":{}{cost}}}",
            json_string(name),
            self.totals(&n.balance),
            self.totals(&n.balance_children),
            children.join(","),
            n.has_txns
        )
    }
}

/// Totals as a JSON object by currency, sorted, each number exact.
pub(crate) fn totals_json(t: &Totals) -> String {
    let sorted: BTreeMap<&String, &Decimal> = t.iter().collect();
    let items: Vec<String> = sorted
        .iter()
        .map(|(c, n)| format!("{}:{n}", json_string(c)))
        .collect();
    format!("{{{}}}", items.join(","))
}
