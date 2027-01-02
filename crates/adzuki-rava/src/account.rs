//! An account's page: its balance over time, its subaccounts, and its entries or its changes or balances by interval.

use std::collections::BTreeSet;

use adzuki_core::Decimal;
use adzuki_core::data::{Directive, Kind};
use adzuki_report::Filtered;
use adzuki_report::budgets::Sums;
use adzuki_report::charts::{balance_points, interval_points, interval_trees};
use adzuki_report::inventory::{Balance, Totals, add_posting};
use adzuki_report::journal::walk;
use adzuki_report::period::DateRange;
use adzuki_report::tree::{TreeNode, is_under};
use askama::Template;

use adzuki_view::figures::StatKind;

use crate::Response;
use crate::accounts::Own;
use crate::book::Book;
use crate::journal::{List, entry};
use crate::page::{
    Amount, Asked, Link, Rows, Section, Shell, Stat, View, find, interval_name, time_of,
};
use crate::sheet::{self, Sheet};
use crate::words::Words;

/// What a chart of the account draws, by currency.
struct Track {
    kind: &'static str,
    interval: &'static str,
    /// The currencies with a budget.
    budgeted: Vec<String>,
    rows: Vec<Step>,
}

struct Step {
    name: String,
    href: String,
    /// By currency; none where the account has none.
    cells: Vec<Option<Amount>>,
    /// What the budgets allow, by the currencies that have one.
    budgets: Vec<Amount>,
}

/// The accounts by interval, the last first.
struct Wide {
    columns: Vec<(String, String)>,
    rows: Vec<WideRow>,
}

struct WideRow {
    account: String,
    name: String,
    href: Option<String>,
    depth: usize,
    own: bool,
    parent: bool,
    cells: Vec<Vec<Cell>>,
}

/// An amount and the budget for it.
struct Cell {
    amount: Option<Amount>,
    budget: Option<Amount>,
    /// Whether more was spent than that.
    over: bool,
}

#[derive(Template)]
#[template(path = "account.html")]
struct Page<'a> {
    w: &'a Words,
    shell: Shell<'a>,
    since: Option<String>,
    stats: Vec<Stat>,
    currencies: Vec<String>,
    tracks: Vec<Track>,
    below: Option<Section>,
    views: Vec<Link>,
    list: Option<List>,
    wide: Option<Wide>,
    own: Option<Own>,
}

impl Page<'_> {
    fn sheet(&self) -> Sheet {
        let w = self.w;
        let below = self
            .below
            .iter()
            .map(|s| sheet::section(s, &self.currencies, w.gain));
        let heads = [w.date, w.description, w.change, w.balance];
        let list = self.list.iter().map(|l| sheet::list(l, w.journal, heads));
        Sheet {
            since: self.since.clone(),
            figures: sheet::figures(&self.stats),
            blocks: below.chain(list).collect(),
            ..Sheet::default()
        }
    }
}

pub fn render<'b>(
    book: &Book,
    name: &str,
    w: &Words,
    shell: Shell,
    mut status: u16,
    seen: Option<(&Filtered, &Asked)>,
    before: &dyn Fn() -> Option<(String, Filtered<'b>)>,
) -> Response {
    let mut page = Page {
        w,
        shell,
        since: None,
        stats: Vec::new(),
        currencies: Vec::new(),
        tracks: Vec::new(),
        below: None,
        views: Vec::new(),
        list: None,
        wide: None,
        own: None,
    };
    if let Some((f, asked)) = seen {
        fill(&mut page, book, name, f, asked, before);
        page.own = Own::read(book, name, w, asked.ask);
        if page.views.is_empty() && !book.known.contains(name) {
            status = 404;
            page.shell.problem = Some(format!("{} {name}", w.no_account));
        }
    }
    crate::sheet::give(status, &page, &page.shell, || page.sheet())
}

fn fill<'b>(
    page: &mut Page,
    book: &Book,
    name: &str,
    f: &Filtered,
    asked: &Asked,
    before: &dyn Fn() -> Option<(String, Filtered<'b>)>,
) {
    let (w, ask, conversion) = (page.w, asked.ask, &asked.shown.conversion);
    let mut rows = Rows {
        book,
        end: f.range.map(|r| r.end),
        w,
        ask,
        main: Vec::new(),
        sorted: true,
    };
    let turned = rows.turned(rows.credit(name));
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
    if total == 0 && !node.has_txns && node.children.is_empty() && !book.known.contains(name) {
        return;
    }

    let balances = balance_points(f, name, conversion);
    let changes = interval_points(
        f,
        asked.shown.interval,
        1,
        |a, into| into.extend(is_under(a, name).then_some(0)),
        conversion,
    )
    .unwrap_or_default();
    let trees = match ask.view {
        View::Journal => None,
        v => interval_trees(
            f,
            asked.shown.interval,
            name,
            v == View::Balances,
            conversion,
        ),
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
    let (mut list, range) = List::page(asked, &crate::page::account_path(name), total, true);
    let mut found = Vec::new();
    if ask.view == View::Journal {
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
    let [_, _, _, income, expenses] = book.ledger.options.root_names();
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
    let operating = book.operating_currencies.iter().filter(|c| all.contains(c));
    for c in operating.chain(all.iter().copied()) {
        if !rows.main.contains(c) {
            rows.main.push(c.clone());
        }
    }

    let stat = |key, name: &str, amounts: Vec<Amount>| Stat {
        key,
        name: name.to_owned(),
        amounts: some(amounts),
        parts: Vec::new(),
        besides: Vec::new(),
        change: Vec::new(),
    };
    let plain = |t: &Totals| rows.whole(t, false);
    if flow {
        page.since = before.map(|(t, _)| t);
        page.stats = vec![rows.stat(StatKind::Total, &node, old.as_ref())];
        page.stats[0].name = w.total.to_owned();
        page.stats[0].amounts = some(std::mem::take(&mut page.stats[0].amounts));
        page.stats[0].change.retain(|a| !a.exact.is_zero());
        if page.stats[0].change.is_empty() {
            page.since = None;
        }
    } else {
        page.stats = vec![
            stat(
                "balance",
                w.balance,
                rows.whole(&node.balance_children, rows.credit(name)),
            ),
            stat("up", w.increases, plain(&up)),
            stat("down", w.decreases, plain(&down)),
        ];
        if f.range.is_some() {
            page.stats
                .push(stat("change", w.change, rows.changes(&net, false)));
        }
    }
    page.stats.retain(|s| !s.amounts.is_empty());
    if let Some(r) = f.range.filter(|_| !budgeted.is_empty()) {
        let budget = f.budgets.calculate_children(name, r.begin, r.end);
        let (mut allowed, mut left) = (Vec::new(), Vec::new());
        for c in rows.main.iter().filter(|c| budgeted.contains(c)) {
            let n = budgeted_for(&budget, c).unwrap_or(Decimal::ZERO);
            let used = find(&node.balance_children, c).unwrap_or(Decimal::ZERO);
            allowed.push(rows.amount(sign(n), c));
            left.push(rows.amount(sign(n - used), c));
        }
        page.stats.push(stat("budget", w.budget, allowed));
        page.stats.push(stat("left", w.left, left));
    }

    let cells = |t: &Totals| {
        let cell = |c: &String| find(t, c).map(|n| rows.amount(sign(n), c));
        rows.main.iter().map(cell).collect()
    };
    let interval = interval_name(asked.shown.interval);
    if !balances.is_empty() {
        let step = |(d, t): &(adzuki_core::Date, Totals)| Step {
            name: d.to_string(),
            href: String::new(),
            cells: cells(t),
            budgets: Vec::new(),
        };
        page.tracks.push(Track {
            kind: "balance",
            interval,
            budgeted: Vec::new(),
            rows: balances.iter().map(step).collect(),
        });
        let step = |((r, t), [_, all]): (&(DateRange, Vec<Totals>), &[Sums; 2])| {
            let budget = |c: &String| budgeted_for(all, c).unwrap_or(Decimal::ZERO);
            let name = time_of(*r, asked.shown.interval);
            Step {
                href: (asked.href)(&name),
                name,
                cells: cells(&t[0]),
                budgets: (budgeted.iter())
                    .map(|c| rows.amount(sign(budget(c)), c))
                    .collect(),
            }
        };
        page.tracks.push(Track {
            kind: "change",
            interval,
            rows: changes.iter().zip(&budgets).map(step).collect(),
            budgeted: budgeted.clone(),
        });
    }
    page.below = rows
        .section_of(&node)
        .filter(|s| s.rows.iter().any(|r| !r.own));
    if let Some(s) = &mut page.below {
        w.subaccounts.clone_into(&mut s.title);
        s.stacked = true;
        // the page is this account's own: its title and its row lead nowhere else
        s.href = None;
        for r in s.rows.iter_mut().filter(|r| r.account == name) {
            r.href = None;
        }
    }
    let path = crate::page::account_path(name);
    page.views = [
        (View::Journal, w.journal),
        (View::Changes, w.changes_by),
        (View::Balances, w.balances_by),
    ]
    .into_iter()
    .map(|(v, name)| Link {
        name: name.to_owned(),
        href: ask.link(&path, &[("view", v.key()), ("order", ask.order())]),
        current: v == ask.view,
        count: 0,
    })
    .collect();
    if ask.view == View::Journal {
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
        for (index, d, change, balance) in &found {
            let mut e = entry(&rows, *index, d, true);
            let show = |c: &str, n: Decimal| rows.amount(sign(n), c);
            e.change = change.iter().map(|(c, n)| show(c, *n)).collect();
            let left = touched(d, change, balance, within);
            e.balance = left.iter().map(|(c, n)| show(c, *n)).collect();
            list.entries.push(e);
        }
        if !ask.oldest {
            list.entries.reverse();
        }
        page.list = (total > 0).then_some(list);
    } else {
        page.wide = trees.and_then(|t| wide(&rows, f, name, t, asked));
    }
    page.currencies = rows.main;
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
    rows: &Rows,
    f: &Filtered,
    name: &str,
    mut trees: Vec<(DateRange, TreeNode)>,
    asked: &Asked,
) -> Option<Wide> {
    let ranges: Vec<DateRange> = trees.iter().map(|(r, _)| *r).collect();
    let budgets = |account: &str| {
        let mut b = (f.budgets).over(account, &ranges, asked.ask.view == View::Balances);
        b.reverse();
        b
    };
    trees.reverse();
    let columns = trees.iter().map(|(r, _)| {
        let name = time_of(*r, asked.shown.interval);
        (name.clone(), (asked.href)(&name))
    });
    let columns = columns.collect();
    let nodes: Vec<Option<&TreeNode>> = trees.iter().map(|(_, n)| Some(n)).collect();
    let mut out = Vec::new();
    add(rows, &budgets, name, &nodes, 0, &mut out);
    (!out.is_empty()).then_some(Wide { columns, rows: out })
}

/// The rows of an account in every column, and whether there are any.
fn add(
    rows: &Rows,
    budgets: &dyn Fn(&str) -> Vec<[Sums; 2]>,
    account: &str,
    nodes: &[Option<&TreeNode>],
    depth: usize,
    out: &mut Vec<WideRow>,
) -> bool {
    let allowed = budgets(account);
    let cells = |own: bool| -> Vec<Vec<Cell>> {
        let turned = rows.turned(rows.credit(account));
        let sign = |n: Decimal| if turned { -n } else { n };
        let cell = |(n, [ours, all]): (&Option<&TreeNode>, &[Sums; 2])| -> Vec<Cell> {
            let t = n.map(|n| if own { &n.balance } else { &n.balance_children });
            let budget = if own { ours } else { all };
            let of = |c: &String| {
                let (n, b) = (t.and_then(|t| find(t, c)), budgeted_for(budget, c));
                let b = b.filter(|b| !b.is_zero());
                (n.is_some() || b.is_some()).then(|| Cell {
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
            rows.w.own
        } else {
            account.rsplit(':').next().unwrap_or("")
        }
        .to_owned(),
        href: rows.href(account).filter(|_| depth > 0 && !own),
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
