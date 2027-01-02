//! Entries as the journal and an account's page list them, and the journal's page.

use adzuki_core::Decimal;
use adzuki_core::data::{
    Amount as Units, CustomType, Directive, Kind, Maybe, Meta, MetaValue, Posting, PostingCost,
};
use adzuki_report::Filtered;
use adzuki_report::filter::Filters;
use adzuki_report::inventory::{Balance, Totals};
use adzuki_report::journal::listed;
use adzuki_syntax::options::OptValue;
use askama::Template;

use crate::Response;
use crate::book::Book;
use crate::finding::Finding;
use crate::lists::document_href;
use crate::money::{DOTS, exact, veiled};
use crate::page::{Amount, Asked, Rows, Shell, entry_path};
use crate::sheet::{self, Sheet};
use crate::words::Words;

/// How many entries a page has.
pub const PAGE: usize = 500;
/// Where the entries that sum up the time before and after a period say they are from.
pub(crate) const SUMS: [&str; 3] = ["<summarize>", "<transfer_balances>", "<conversions>"];
pub const EXPORT: &str = "/journal/journal.beancount";

/// Text that may lead somewhere.
pub struct Text {
    pub text: String,
    pub href: Option<String>,
}

pub struct Entry {
    pub index: usize,
    /// Which one of the files' own it is, and its page.
    pub id: Option<(u64, String)>,
    /// What it is known by when it comes back to be changed.
    pub was: String,
    pub date: String,
    /// What the buttons over the list show and hide it by.
    pub group: &'static str,
    pub kind: String,
    pub category: &'static str,
    pub flag: String,
    pub payee: Option<Text>,
    pub text: String,
    /// Where the document is.
    pub file: Option<String>,
    pub accounts: Vec<Text>,
    /// What a balance checks, and by how much it is off.
    pub checked: Option<Amount>,
    pub off: Option<Amount>,
    /// `#tag` and `^link`.
    pub marks: Vec<Text>,
    /// What changed hands, or on an account's page the change to it.
    pub change: Vec<Amount>,
    pub balance: Vec<Amount>,
    pub postings: Vec<Line>,
    pub meta: Vec<(String, Text)>,
}

pub struct Line {
    pub expense: Option<String>,
    pub flag: String,
    pub account: Text,
    pub units: Option<(String, String)>,
    pub cost: String,
    pub price: String,
    pub meta: Vec<(String, Text)>,
}

pub struct List {
    pub entries: Vec<Entry>,
    /// Whether it is an account's: with the balance after each entry.
    pub account: bool,
    pub oldest: bool,
    /// The same list from its other end.
    pub turn: String,
    /// Its entries as a file.
    pub export: Option<String>,
    pub newer: Option<String>,
    pub older: Option<String>,
    pub first: usize,
    pub last: usize,
    pub total: usize,
}

impl List {
    /// Which of `total` entries, the oldest first, the page asked for has, and the links to the others.
    pub fn page(
        asked: &Asked,
        path: &str,
        total: usize,
        account: bool,
    ) -> (Self, std::ops::Range<usize>) {
        let ask = asked.ask;
        let pages = total.div_ceil(PAGE).max(1);
        let page = ask.page.clamp(1, pages);
        let first = (page - 1) * PAGE;
        let last = (first + PAGE).min(total);
        let order = ask.order();
        let to = |p: usize| {
            let p = if p == 1 { String::new() } else { p.to_string() };
            ask.link(path, &[("order", order), ("page", &p)])
        };
        let before = (page > 1).then(|| to(page - 1));
        let after = (page < pages).then(|| to(page + 1));
        let (newer, older) = if ask.oldest {
            (after, before)
        } else {
            (before, after)
        };
        let list = Self {
            entries: Vec::new(),
            account,
            oldest: ask.oldest,
            turn: ask.link(path, &[("order", if ask.oldest { "" } else { "asc" })]),
            export: (!account).then(|| ask.link(EXPORT, &[])),
            newer,
            older,
            first: (first + 1).min(total),
            last,
            total,
        };
        let range = if ask.oldest {
            first..last
        } else {
            total - last..total - first
        };
        (list, range)
    }
}

#[derive(Template)]
#[template(path = "journal.html")]
struct Page<'a> {
    w: &'a Words,
    shell: Shell<'a>,
    find: Option<Finding>,
    list: Option<List>,
}

pub fn render(
    book: &Book,
    w: &Words,
    shell: Shell,
    status: u16,
    seen: Option<(&Filtered, &Asked)>,
    of: Option<&Filters>,
) -> Response {
    let find = seen.map(|(_, asked)| Finding::read(book, w, asked.ask, of));
    let list = seen.and_then(|(f, asked)| {
        // what a search or a day finds is what was entered, not what sums up the time before
        let found = !asked.ask.search.is_empty() || !asked.ask.month.is_empty();
        let all: Vec<&Directive> = listed(f)
            .filter(|d| !found || !SUMS.contains(&&*d.meta.file))
            .filter(|d| !found || f.range.is_none_or(|r| d.date >= r.begin))
            .collect();
        let (mut list, range) = List::page(asked, "/journal/", all.len(), false);
        let rows = Rows::plain(book, w, asked.ask);
        for i in range {
            let mut e = entry(&rows, i, all[i], false);
            e.change = moved(all[i], f, asked)
                .iter()
                .map(|(c, n)| rows.named(*n, c))
                .collect();
            list.entries.push(e);
        }
        if !asked.ask.oldest {
            list.entries.reverse();
        }
        (list.total > 0).then_some(list)
    });
    let page = Page {
        w,
        shell,
        find,
        list,
    };
    sheet::give(status, &page, &page.shell, || {
        let heads = [w.date, w.description, w.amount, w.balance];
        Sheet {
            blocks: (page.list.iter())
                .map(|l| sheet::list(l, "", heads))
                .collect(),
            ..Sheet::default()
        }
    })
}

/// The entries shown as a ledger that loads by itself, to the same balances: with the transactions that sum up what
/// was before the period, and with what each `pad` came to in its place (deviation 41).
pub fn export(book: &Book, f: &Filtered) -> Response {
    let options = &book.ledger.options;
    let quote = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    let mut out = format!("option \"title\" \"{}\"\n", quote(&book.title));
    for c in &book.operating_currencies {
        out += &format!("option \"operating_currency\" \"{}\"\n", quote(c));
    }
    let roots = ["assets", "liabilities", "equity", "income", "expenses"];
    for (key, name) in roots.into_iter().zip(options.root_names()) {
        out += &format!("option \"name_{key}\" \"{}\"\n", quote(name));
    }
    // what decides whether a transaction balances
    if let Some(OptValue::Dict(all)) = options.get("inferred_tolerance_default") {
        for (c, n) in all {
            out += &format!("option \"inferred_tolerance_default\" \"{c}:{n}\"\n");
        }
    }
    if let Some(OptValue::Decimal(n)) = options.get("tolerance_multiplier") {
        out += &format!("option \"tolerance_multiplier\" \"{n}\"\n");
    }
    if options.truthy("infer_tolerance_from_cost") {
        out += "option \"infer_tolerance_from_cost\" \"TRUE\"\n";
    }
    let booking = options.booking_method().name();
    out += &format!("option \"booking_method\" \"{booking}\"\n");
    // where nothing pads or checks, a `pad` came to nothing
    let raw = options.str("plugin_processing_mode") == Some("raw");
    if raw {
        out += "option \"plugin_processing_mode\" \"raw\"\n";
    }
    out += "plugin \"beancount.plugins.auto_accounts\"\n";
    let entries = f.entries.iter();
    let entries = entries.filter(|d| raw || !matches!(d.kind, Kind::Pad { .. }));
    out += &adzuki_edit::print::ledger(entries.map(|d| &**d));
    Response::new(200, "text/plain; charset=utf-8", out).named("journal.beancount")
}

/// What a transaction moved: its postings that add to an account, each converted on its day.
fn moved(d: &Directive, f: &Filtered, asked: &Asked) -> Totals {
    let mut sum = Totals::default();
    if let Kind::Transaction { postings, .. } = &d.kind {
        for p in postings {
            let mut one = Balance::default();
            adzuki_report::inventory::add_posting(&mut one, p);
            for (c, n) in asked
                .shown
                .conversion
                .apply(&one, &f.prices, Some(d.date))
                .iter()
            {
                if !n.is_sign_negative() {
                    sum.add(c, *n);
                }
            }
        }
    }
    sum
}

/// `filter` with one more condition.
fn and(filter: &str, more: &str) -> String {
    match filter.trim() {
        "" => more.to_owned(),
        f if f.contains(',') => format!("({f}) {more}"),
        f => format!("{f} {more}"),
    }
}

/// The filter for exactly this payee; none when the filter language can't write it.
fn payee_filter(payee: &str) -> Option<String> {
    let mut pattern = String::new();
    for c in payee.chars() {
        if r"\.+*?()|[]{}^$#&-~".contains(c) {
            pattern.push('\\');
        }
        pattern.push(c);
    }
    let quote = ['"', '\''].into_iter().find(|q| !payee.contains(*q))?;
    (!payee.contains('\n')).then(|| format!("payee:{quote}^{pattern}${quote}"))
}

/// An entry without the numbers beside it. With `turned`, what a balance checks has the sign the account's page has.
pub fn entry(rows: &Rows, index: usize, d: &Directive, turned: bool) -> Entry {
    let w = rows.w;
    let to = |a: &str| Text {
        text: a.to_owned(),
        href: rows.href(a),
    };
    let filtered = |text: String, more: String| {
        let ask = rows.ask;
        let href = ask.link_at("/journal/", &ask.time, &and(&ask.filter, &more), &[]);
        Text {
            text,
            href: Some(href),
        }
    };
    let of: Vec<&str> = match &d.kind {
        Kind::Transaction { postings, .. } => postings.iter().map(|p| &*p.account).collect(),
        Kind::Open { account, .. }
        | Kind::Close { account }
        | Kind::Balance { account, .. }
        | Kind::Pad { account, .. }
        | Kind::Note { account, .. }
        | Kind::Document { account, .. } => vec![account],
        _ => Vec::new(),
    };
    let id = rows.book.id(d);
    let mut e = Entry {
        index,
        id: id.map(|id| (id.0, rows.ask.link(&entry_path(id), &[]))),
        was: id.map_or(String::new(), |_| crate::edit::was(rows.book, d)),
        date: d.date.to_string(),
        group: "other",
        kind: d.type_name().to_lowercase(),
        category: "",
        flag: String::new(),
        payee: None,
        text: String::new(),
        file: None,
        accounts: Vec::new(),
        checked: None,
        off: None,
        marks: Vec::new(),
        change: Vec::new(),
        balance: Vec::new(),
        postings: Vec::new(),
        meta: metadata(rows, &d.meta, &d.meta.file, &of),
    };
    let mut marks = |tags: &std::collections::BTreeSet<String>,
                     links: &std::collections::BTreeSet<String>| {
        let tags = tags.iter().map(|t| format!("#{t}"));
        let all = tags.chain(links.iter().map(|l| format!("^{l}")));
        e.marks = all.map(|m| filtered(m.clone(), m)).collect();
    };
    match &d.kind {
        Kind::Transaction {
            flag,
            payee,
            narration,
            tags,
            links,
            postings,
        } => {
            marks(tags, links);
            let [assets, liabilities, _, income, expenses] = rows.book.ledger.options.root_names();
            let has = |root| of.iter().any(|a| a.split(':').next() == Some(root));
            e.category = match (has(income), has(expenses)) {
                (true, false) => w.earned,
                // money that comes back to an expense is a refund, not an expense
                (false, true) if refunds(postings, expenses) => w.refunded,
                (false, true) => w.spent,
                (false, false)
                    if of.len() == 2
                        && of.iter().all(|a| {
                            a.split(':')
                                .next()
                                .is_some_and(|root| root == assets || root == liabilities)
                        }) =>
                {
                    w.moved
                }
                _ => "",
            };
            e.flag = flag.to_string();
            e.group = match flag {
                '*' => "transactions",
                '!' => "pending",
                _ => "flagged",
            };
            e.payee = payee
                .as_ref()
                .filter(|p| !p.is_empty())
                .map(|p| match payee_filter(p) {
                    Some(more) => filtered(p.clone(), more),
                    None => Text {
                        text: p.clone(),
                        href: None,
                    },
                });
            e.text.clone_from(narration);
            // what Beancount writes of its own entries tells the amounts
            if veiled() && matches!(flag, 'P' | 'S' | 'T' | 'C') {
                let end = narration.find(|c: char| c == '(' || c.is_ascii_digit());
                e.text.truncate(end.unwrap_or(narration.len()));
            }
            e.postings = postings
                .iter()
                .map(|p| line(rows, p, to(&p.account), &d.meta.file))
                .collect();
        }
        Kind::Balance {
            account,
            amount,
            diff_amount,
            ..
        } => {
            (e.flag, e.group) = (w.k_balance.to_owned(), "checks");
            e.accounts = vec![to(account)];
            let turned = turned && rows.turned(rows.credit(account));
            let shown = |a: Option<&Units>| {
                let (n, c) = parts(a?)?;
                Some(rows.named(if turned { -n } else { n }, c))
            };
            e.checked = shown(Some(amount));
            e.off = shown(diff_amount.as_ref());
        }
        Kind::Open { account, .. } => {
            (e.flag, e.group) = (w.k_open.to_owned(), "opened");
            e.accounts = vec![to(account)];
        }
        Kind::Close { account } => {
            (e.flag, e.group) = (w.k_close.to_owned(), "opened");
            e.accounts = vec![to(account)];
        }
        Kind::Pad {
            account,
            source_account,
        } => {
            (e.flag, e.group) = (w.k_pad.to_owned(), "opened");
            e.accounts = vec![to(account), to(source_account)];
        }
        Kind::Note {
            account,
            comment,
            tags,
            links,
        } => {
            marks(tags, links);
            (e.flag, e.group) = (w.k_note.to_owned(), "notes");
            e.accounts = vec![to(account)];
            e.text.clone_from(comment);
        }
        Kind::Document {
            account,
            filename,
            tags,
            links,
        } => {
            marks(tags, links);
            (e.flag, e.group) = (w.k_document.to_owned(), "documents");
            e.accounts = vec![to(account)];
            e.file = Some(document_href(&rows.ask.base, filename));
            filename
                .rsplit('/')
                .next()
                .unwrap_or("")
                .clone_into(&mut e.text);
        }
        Kind::Event { kind, description } => {
            w.k_event.clone_into(&mut e.flag);
            e.text = format!("{kind}: {description}");
        }
        Kind::Query { name, .. } => {
            w.k_query.clone_into(&mut e.flag);
            e.text.clone_from(name);
        }
        Kind::Commodity { currency } => {
            w.k_commodity.clone_into(&mut e.flag);
            e.text.clone_from(currency);
        }
        Kind::Custom { kind, values } => {
            w.k_custom.clone_into(&mut e.flag);
            e.text.clone_from(kind);
            for (v, t) in values.iter().flatten() {
                if *t == CustomType::Account {
                    e.accounts.push(to(&value(v)));
                } else {
                    e.text = format!("{} {}", e.text, value(v));
                }
            }
        }
        Kind::Price { .. } => {}
    }
    e
}

/// Whether every expense of a transaction with an amount goes below zero.
fn refunds(postings: &[Posting], expenses: &str) -> bool {
    let mut of = postings
        .iter()
        .filter(|p| p.account.split(':').next() == Some(expenses))
        .filter_map(|p| p.units.as_ref().and_then(parts))
        .peekable();
    of.peek().is_some() && of.all(|(n, _)| n.is_sign_negative() && !n.is_zero())
}

pub fn parts(a: &Units) -> Option<(Decimal, &str)> {
    match (&a.number, &a.currency) {
        (Maybe::Some(n), Maybe::Some(c)) => Some((*n, c)),
        _ => None,
    }
}

fn written(a: &Units) -> String {
    parts(a).map_or(String::new(), |(n, c)| format!("{} {c}", exact(n)))
}

fn line(rows: &Rows, p: &Posting, account: Text, file: &str) -> Line {
    let cost = match &p.cost {
        Some(PostingCost::Cost(c)) => {
            let mut s = format!("{} {}", exact(c.number), c.currency);
            if let Some(d) = c.date {
                s += &format!(", {d}");
            }
            if let Some(l) = c.label.as_ref().filter(|l| !l.is_empty()) {
                s += &format!(", \"{l}\"");
            }
            s
        }
        _ => String::new(),
    };
    let [.., expenses] = rows.book.ledger.options.root_names();
    Line {
        expense: p.units.as_ref().and_then(parts).and_then(|(n, _)| {
            (!veiled() && p.account.split(':').next() == Some(expenses)).then(|| n.to_fixed())
        }),
        flag: p.flag.map_or(String::new(), String::from),
        account,
        units: p
            .units
            .as_ref()
            .and_then(parts)
            .map(|(n, c)| (exact(n), c.to_owned())),
        cost,
        price: p.price.as_ref().map_or(String::new(), written),
        meta: p
            .meta
            .as_ref()
            .map_or_else(Vec::new, |m| metadata(rows, m, file, &[&p.account])),
    }
}

/// What the ledger says of an entry in `file` about `accounts`, without what Beancount's loader and plugins note for
/// themselves. A web address leads there; under a key like `document`, a document's name to the document.
fn metadata(rows: &Rows, m: &Meta, file: &str, accounts: &[&str]) -> Vec<(String, Text)> {
    let said = m
        .entries
        .iter()
        .filter(|(k, _)| !k.starts_with("__") && k != "filename" && k != "lineno");
    said.map(|(k, v)| {
        let text = value(v);
        let web = matches!(v, MetaValue::Str(_))
            && (text.starts_with("https://") || text.starts_with("http://"));
        (
            k.clone(),
            Text {
                href: if web {
                    Some(text.clone())
                } else if matches!(v, MetaValue::Str(_)) && k.starts_with("document") {
                    let found = rows.book.document(&text, file, accounts);
                    found.map(|f| document_href(&rows.ask.base, f))
                } else {
                    None
                },
                text,
            },
        )
    })
    .collect()
}

pub fn value(v: &MetaValue) -> String {
    match v {
        MetaValue::Str(s) | MetaValue::Account(s) => s.clone(),
        MetaValue::Number(_) if veiled() => DOTS.to_owned(),
        MetaValue::Number(n) => n.to_string(),
        MetaValue::Date(d) => d.to_string(),
        MetaValue::Bool(b) => if *b { "TRUE" } else { "FALSE" }.to_owned(),
        MetaValue::Null | MetaValue::Tolerances(_) => String::new(),
        MetaValue::Amount(a) => written(a),
    }
}
