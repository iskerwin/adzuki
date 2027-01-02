//! One account over a period: its balance, what came and went, its subaccounts, and its entries or its changes or
//! balances by interval.

use std::collections::BTreeSet;
use std::ops::Range;

use adzuki_core::Decimal;
use adzuki_core::data::{Directive, Kind};
use adzuki_report::Filtered;
use adzuki_report::budgets::Sums;
use adzuki_report::charts::{balance_points, interval_points, interval_trees};
use adzuki_report::inventory::{Balance, Totals, add_posting};
use adzuki_report::journal::walk;
use adzuki_report::period::DateRange;
use adzuki_report::tree::{TreeNode, is_under};

use crate::figures::{Amount, Figures, StatKind, every_currency, find};
use crate::period::time_of;
use crate::statement::{Section, Shown, Tree};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Journal,
    Changes,
    Balances,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FigureKind {
    /// What an income or expenses account comes to.
    Total,
    Balance,
    Up,
    Down,
    Change,
    Budget,
    Left,
}

pub struct Figure {
    pub kind: FigureKind,
    pub amounts: Vec<Amount>,
    pub besides: Vec<Amount>,
    pub change: Vec<Amount>,
}

/// A point of a chart.
pub struct Step {
    /// The day, or the interval as a time filter takes it.
    pub name: String,
    /// By main currency; none where the account has none.
    pub cells: Vec<Option<Amount>>,
    /// What the budgets allow, by the currencies that have one.
    pub budgets: Vec<Amount>,
}

/// An entry with what it changes in the account, and the balance after it.
pub struct Found<'f> {
    pub index: usize,
    pub entry: &'f Directive,
    pub change: Vec<Amount>,
    pub balance: Vec<Amount>,
}

/// The accounts by interval, the last first.
pub struct Wide {
    pub columns: Vec<String>,
    pub rows: Vec<WideRow>,
}

pub struct WideRow {
    pub account: String,
    /// Empty for an account's own postings.
    pub name: String,
    pub known: bool,
    pub depth: usize,
    pub own: bool,
    pub parent: bool,
    pub cells: Vec<Vec<WideCell>>,
}

/// An amount and the budget for it.
pub struct WideCell {
    pub amount: Option<Amount>,
    pub budget: Option<Amount>,
    /// Whether more was spent than that.
    pub over: bool,
}

pub struct Account<'f> {
    pub main: Vec<String>,
    /// The period the change is since.
    pub since: Option<String>,
    pub figures: Vec<Figure>,
    /// The balance over time, and the change in each interval.
    pub balances: Vec<Step>,
    pub changes: Vec<Step>,
    /// The currencies with a budget.
    pub budgeted: Vec<String>,
    pub below: Option<Section>,
    /// The accounts under it in each currency alone; every currency of the page has its place.
    pub trees: Vec<Tree>,
    /// How many entries there are, and those asked for.
    pub total: usize,
    pub found: Vec<Found<'f>>,
    pub wide: Option<Wide>,
}

/// What is asked of an account besides its period.
pub struct Asked<'a> {
    pub name: &'a str,
    pub shown: &'a Shown,
    pub look: Look,
}

/// `range` chooses among as many entries as there are; `before` is the period before, asked for only where it counts.
/// `None` when the ledger says nothing of the account.
pub fn account<'f, 'b>(
    base: &Figures,
    f: &'f Filtered,
    asked: &Asked,
    range: &dyn Fn(usize) -> Range<usize>,
    before: &dyn Fn() -> Option<(String, Filtered<'b>)>,
) -> Option<Account<'f>> {
    let (name, conversion) = (asked.name, &asked.shown.conversion);
    let interval = asked.shown.interval;
    let turned = base.turned(base.credit(name));
    let sign = |n: Decimal| if turned { -n } else { n };
    // what came and went in the period; what it opens with is in the balance only
    let (mut up, mut down, mut net) = (Totals::default(), Totals::default(), Totals::default());
    walk(f, name, true, |_, d, change, _| {
        if f.range.is_some_and(|r| d.date < r.begin) {
            return;
        }
        for (c, n) in conversion.apply(change, &f.prices, Some(d.date)).iter() {
            let n = sign(*n);
            net.add(c, n);
            if n.is_sign_negative() {
                down.add(c, -n)
            } else {
                up.add(c, n)
            }
        }
    });
    let children = f.fava.journal_children;
    let mut total = 0;
    walk(f, name, children, |_, _, _, _| total += 1);
    let node = f.tree().subtree(name, &f.view(conversion));
    if total == 0 && !node.has_txns && node.children.is_empty() && !base.facts.known.contains(name)
    {
        return None;
    }

    let balances = balance_points(f, name, conversion);
    let changes = interval_points(
        f,
        interval,
        1,
        |a, into| into.extend(is_under(a, name).then_some(0)),
        conversion,
    )
    .unwrap_or_default();
    let trees = match asked.look {
        Look::Journal => None,
        v => interval_trees(f, interval, name, v == Look::Balances, conversion),
    };
    // a budget is for a kind of account that has one, and shown as its amounts are
    let ranges: Vec<DateRange> = changes.iter().map(|(r, _)| *r).collect();
    let budgets = f.budgets.over(name, &ranges, false);
    let mut budgeted: Vec<String> = Vec::new();
    for (c, n) in budgets.iter().flat_map(|[_, all]| all) {
        if !n.is_zero() && !budgeted.contains(c) {
            budgeted.push(c.clone());
        }
    }
    let range = range(total);
    let mut found = Vec::new();
    if asked.look == Look::Journal {
        let mut i = 0;
        walk(f, name, children, |index, d, change, balance| {
            if range.contains(&i) {
                let at = |b: &Balance| conversion.apply(b, &f.prices, Some(d.date));
                found.push((index, d, at(change), at(balance)));
            }
            i += 1;
        });
    }

    // income and expenses are compared with the period before
    let [_, _, _, income, expenses] = base.ledger.options.root_names();
    let flow = [income, expenses].iter().any(|r| is_under(name, r));
    let before = if flow { before() } else { None };
    let old = before
        .as_ref()
        .map(|(_, f)| f.tree().subtree(name, &f.view(conversion)));

    let mut all: BTreeSet<&String> = BTreeSet::new();
    let mut totals = vec![&up, &down];
    each_total(&node, &mut totals);
    totals.extend(old.iter().map(|n| &n.balance_children));
    for (_, n) in trees.iter().flatten() {
        each_total(n, &mut totals);
    }
    totals.extend(balances.iter().map(|(_, t)| t));
    totals.extend(changes.iter().map(|(_, t)| &t[0]));
    totals.extend(found.iter().flat_map(|(_, _, c, b)| [c, b]));
    all.extend(totals.iter().flat_map(|t| t.iter().map(|(c, _)| c)));
    all.extend(&budgeted);
    // the operating currencies first
    let mut main: Vec<String> = Vec::new();
    let operating = base
        .facts
        .operating_currencies
        .iter()
        .filter(|c| all.contains(c));
    for c in operating.chain(all.iter().copied()) {
        if !main.contains(c) {
            main.push(c.clone());
        }
    }

    let rows = Figures {
        main: &main,
        end: f.range.map(|r| r.end),
        sorted: true,
        ..*base
    };

    let stat = |kind, amounts: Vec<Amount>| Figure {
        kind,
        amounts: some(amounts),
        besides: Vec::new(),
        change: Vec::new(),
    };
    let plain = |t: &Totals| rows.whole(t, false);
    let mut since = None;
    let mut figures;
    if flow {
        since = before.map(|(t, _)| t);
        let all = rows.stat(StatKind::Total, &node, old.as_ref());
        let mut change = all.change;
        change.retain(|a| !a.exact.is_zero());
        if change.is_empty() {
            since = None;
        }
        figures = vec![Figure {
            kind: FigureKind::Total,
            amounts: some(all.amounts),
            besides: all.besides,
            change,
        }];
    } else {
        let balance = rows.whole(&node.balance_children, rows.credit(name));
        figures = vec![
            stat(FigureKind::Balance, balance),
            stat(FigureKind::Up, plain(&up)),
            stat(FigureKind::Down, plain(&down)),
        ];
        if f.range.is_some() {
            figures.push(stat(FigureKind::Change, plain(&net)));
        }
    }
    figures.retain(|s| !s.amounts.is_empty());
    if let Some(r) = f.range.filter(|_| !budgeted.is_empty()) {
        let budget = f.budgets.calculate_children(name, r.begin, r.end);
        let (mut allowed, mut left) = (Vec::new(), Vec::new());
        for c in main.iter().filter(|c| budgeted.contains(c)) {
            let n = budgeted_for(&budget, c).unwrap_or(Decimal::ZERO);
            let used = find(&node.balance_children, c).unwrap_or(Decimal::ZERO);
            allowed.push(rows.amount(sign(n), c));
            left.push(rows.amount(sign(n - used), c));
        }
        figures.push(stat(FigureKind::Budget, allowed));
        figures.push(stat(FigureKind::Left, left));
    }

    let cells = |t: &Totals| {
        let cell = |c: &String| find(t, c).map(|n| rows.amount(sign(n), c));
        main.iter().map(cell).collect()
    };
    let mut tracks = (Vec::new(), Vec::new());
    if !balances.is_empty() {
        let step = |(d, t): &(adzuki_core::Date, Totals)| Step {
            name: d.to_string(),
            cells: cells(t),
            budgets: Vec::new(),
        };
        tracks.0 = balances.iter().map(step).collect();
        let step = |((r, t), [_, all]): (&(DateRange, Vec<Totals>), &[Sums; 2])| {
            let budget = |c: &String| budgeted_for(all, c).unwrap_or(Decimal::ZERO);
            Step {
                name: time_of(*r, interval),
                cells: cells(&t[0]),
                budgets: (budgeted.iter())
                    .map(|c| rows.amount(sign(budget(c)), c))
                    .collect(),
            }
        };
        tracks.1 = changes.iter().zip(&budgets).map(step).collect();
    }
    let below = rows
        .section(&node)
        .filter(|s| s.rows.iter().any(|r| !r.own));

    let mut order = every_currency(rows.facts, std::slice::from_ref(&node));
    order.extend(
        main.iter()
            .filter(|c| !order.contains(c))
            .cloned()
            .collect::<Vec<_>>(),
    );
    let mut each = Figures {
        main: &order,
        ..rows
    }
    .trees(std::slice::from_ref(&node));
    for t in &mut each {
        t.sections.retain(|s| s.rows.iter().any(|r| !r.own));
    }

    // the currencies of an entry's postings to the account, each converted on its day
    let within = |d: &Directive| {
        let mut names = BTreeSet::new();
        if let Kind::Transaction { postings, .. } = &d.kind {
            let own = |a: &str| a == name || children && is_under(a, name);
            for p in postings.iter().filter(|p| own(&p.account)) {
                let mut one = Balance::default();
                add_posting(&mut one, p);
                let one = conversion.apply(&one, &f.prices, Some(d.date));
                names.extend(one.iter().map(|(c, _)| c.clone()));
            }
        }
        names
    };
    let show = |c: &str, n: Decimal| rows.amount(sign(n), c);
    let found = (found.into_iter())
        .map(|(index, entry, change, balance)| Found {
            index,
            entry,
            balance: (touched(entry, &change, &balance, within).iter())
                .map(|(c, n)| show(c, *n))
                .collect(),
            change: change.iter().map(|(c, n)| show(c, *n)).collect(),
        })
        .collect();
    let wide = trees.and_then(|t| wide(&rows, f, t, asked));
    Some(Account {
        since,
        figures,
        balances: tracks.0,
        changes: tracks.1,
        budgeted,
        below,
        trees: each,
        total,
        found,
        wide,
        main,
    })
}

/// The balance after an entry, in the currencies the entry changes, or moves within the account, or checks: the others
/// are as the entry before left them. A currency it brings to nothing is zero; the balance of an account with a single
/// one always shows.
fn touched(
    d: &Directive,
    change: &Totals,
    balance: &Totals,
    within: impl Fn(&Directive) -> BTreeSet<String>,
) -> Vec<(String, Decimal)> {
    let mut names: BTreeSet<String> = change.iter().map(|(c, _)| c.clone()).collect();
    if names.is_empty() {
        names = within(d);
    }
    if names.is_empty() {
        let mut all: Vec<_> = balance.iter().map(|(c, n)| (c.clone(), *n)).collect();
        if all.len() > 1 {
            let checked = match &d.kind {
                Kind::Balance { amount, .. } => amount.currency.as_option(),
                _ => None,
            };
            all.retain(|(c, _)| Some(c) == checked);
        }
        return all;
    }
    let left = |c: String| {
        let n = find(balance, &c).unwrap_or(Decimal::ZERO);
        (c, n)
    };
    names.into_iter().map(left).collect()
}

/// The balances of an account and of those under it: they may add up to nothing.
fn each_total<'n>(n: &'n TreeNode, out: &mut Vec<&'n Totals>) {
    out.extend([&n.balance, &n.balance_children]);
    n.children.iter().for_each(|c| each_total(c, out));
}

/// The amounts there are; a zero when there is none.
fn some(mut v: Vec<Amount>) -> Vec<Amount> {
    let first = v.iter().position(|a| !a.exact.is_zero()).unwrap_or(0);
    let mut i = 0;
    v.retain(|a| {
        i += 1;
        i - 1 == first || !a.exact.is_zero()
    });
    v
}

fn budgeted_for(budget: &Sums, currency: &str) -> Option<Decimal> {
    budget.iter().find(|(c, _)| c == currency).map(|(_, n)| *n)
}

fn wide(
    rows: &Figures,
    f: &Filtered,
    mut trees: Vec<(DateRange, TreeNode)>,
    asked: &Asked,
) -> Option<Wide> {
    let ranges: Vec<DateRange> = trees.iter().map(|(r, _)| *r).collect();
    let budgets = |account: &str| {
        let mut b = (f.budgets).over(account, &ranges, asked.look == Look::Balances);
        b.reverse();
        b
    };
    trees.reverse();
    let columns = (trees.iter())
        .map(|(r, _)| time_of(*r, asked.shown.interval))
        .collect();
    let nodes: Vec<Option<&TreeNode>> = trees.iter().map(|(_, n)| Some(n)).collect();
    let mut out = Vec::new();
    add(rows, &budgets, asked.name, &nodes, 0, &mut out);
    (!out.is_empty()).then_some(Wide { columns, rows: out })
}

/// The rows of an account in every column, and whether there are any.
fn add(
    rows: &Figures,
    budgets: &dyn Fn(&str) -> Vec<[Sums; 2]>,
    account: &str,
    nodes: &[Option<&TreeNode>],
    depth: usize,
    out: &mut Vec<WideRow>,
) -> bool {
    let allowed = budgets(account);
    let cells = |own: bool| -> Vec<Vec<WideCell>> {
        let turned = rows.turned(rows.credit(account));
        let sign = |n: Decimal| if turned { -n } else { n };
        let cell = |(n, [ours, all]): (&Option<&TreeNode>, &[Sums; 2])| -> Vec<WideCell> {
            let t = n.map(|n| if own { &n.balance } else { &n.balance_children });
            let budget = if own { ours } else { all };
            let of = |c: &String| {
                let (n, b) = (t.and_then(|t| find(t, c)), budgeted_for(budget, c));
                let b = b.filter(|b| !b.is_zero());
                (n.is_some() || b.is_some()).then(|| WideCell {
                    amount: n.map(|n| rows.amount(sign(n), c)),
                    over: b.is_some_and(|b| n.unwrap_or(Decimal::ZERO) > b),
                    budget: b.map(|b| rows.amount(sign(b), c)),
                })
            };
            rows.main.iter().filter_map(of).collect()
        };
        nodes.iter().zip(&allowed).map(cell).collect()
    };
    let row = |own: bool, depth: usize| WideRow {
        account: account.to_owned(),
        name: if own {
            ""
        } else {
            account.rsplit(':').next().unwrap_or("")
        }
        .to_owned(),
        known: rows.known(account) && depth > 0 && !own,
        depth: depth.min(8),
        own,
        parent: false,
        cells: cells(own),
    };
    let at = out.len();
    out.push(row(false, depth));
    let names: BTreeSet<&String> = nodes
        .iter()
        .flatten()
        .flat_map(|n| n.children.iter().map(|c| &c.account))
        .collect();
    let mut below: Vec<(&String, Vec<Option<&TreeNode>>)> = names
        .into_iter()
        .map(|a| {
            let of = |n: &Option<&TreeNode>| -> Option<usize> {
                n.as_ref()?.children.iter().position(|c| c.account == *a)
            };
            let nodes = nodes
                .iter()
                .map(|n| of(n).and_then(|i| n.map(|n| &n.children[i])));
            (a, nodes.collect())
        })
        .collect();
    if let Some(c) = rows.main.first() {
        let size = |v: &[Option<&TreeNode>]| {
            let each = v
                .iter()
                .flatten()
                .filter_map(|n| find(&n.balance_children, c));
            each.fold(Decimal::ZERO, |a, n| a + n.abs())
        };
        below.sort_by_key(|(_, v)| std::cmp::Reverse(size(v)));
    }
    let mut any = false;
    for (a, v) in &below {
        any |= add(rows, budgets, a, v, depth + 1, out);
    }
    let has = |r: &WideRow| r.cells.iter().flatten().any(|c| c.amount.is_some());
    if any {
        out[at].parent = true;
        let own = row(true, depth + 1);
        if has(&own) {
            out.insert(at + 1, own);
        }
        return true;
    }
    if has(&out[at]) {
        return true;
    }
    out.truncate(at);
    false
}
