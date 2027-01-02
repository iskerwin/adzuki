//! The pages of what others owe (docs/daily.md): claims, with the sheet of one, and people. What they write is what
//! the phone reads.

use adzuki_core::data::Kind;
use adzuki_core::{Date, Decimal};
use adzuki_dues::Sums;
use adzuki_dues::claims::{self as claim, Claims, Payment};
use adzuki_dues::people::{Deal, Difference, Lacks, Loan, employer, people as everyone};
use adzuki_dues::settle::{self, Settle};
use adzuki_edit::intent;
use adzuki_edit::marks;
use adzuki_query::render::csv_row;
use adzuki_syntax::parse_date;
use adzuki_view::owed as view;
use askama::Template;
use serde_json::{Value, json};

use crate::Response;
use crate::book::Book;
use crate::edit::{Desk, Done, No, no_line, short, style, text, was};
use crate::lists::document_href;
use crate::page::{Amount, Ask, Rows, Shell, Tool, entry_path, html};
use crate::pay::{self, Pay};
use crate::url;
use crate::words::Words;

/// The pages the ledger has something for.
pub fn kept(book: &Book) -> Vec<Tool> {
    let mut out = Vec::new();
    if !book.claims().is_empty() {
        out.push(Tool::Claims);
    }
    let people = book.owing();
    if people.any() || people.employer.is_some() || crate::pay::any(book) {
        out.push(Tool::People);
    }
    out
}

/// An entry of the ledger as a row names it.
struct Row {
    id: String,
    was: String,
    href: String,
    date: Date,
    payee: String,
    narration: String,
}

fn row(book: &Book, ask: &Ask, i: usize) -> Row {
    let d = &book.ledger.directives[i];
    let (payee, narration) = match &d.kind {
        Kind::Transaction {
            payee, narration, ..
        } => (payee.clone().unwrap_or_default(), narration.clone()),
        _ => Default::default(),
    };
    let id = book.ids[i];
    Row {
        was: id.map_or(String::new(), |_| was(book, d)),
        href: id.map_or(String::new(), |id| ask.link(&entry_path(id), &[])),
        id: id.map_or(String::new(), |id| id.0.to_string()),
        date: d.date,
        payee,
        narration,
    }
}

fn amounts(rows: &Rows, sums: &Sums) -> Vec<Amount> {
    sums.iter().map(|(c, n)| rows.named(*n, c)).collect()
}

struct Waiting {
    row: Row,
    category: String,
    voucher: String,
    a: Amount,
}

struct Batch {
    link: String,
    href: String,
    float: bool,
    first: Date,
    last: Date,
    payer: String,
    count: usize,
    advanced: Amount,
    received: Amount,
    open: Amount,
    /// Something is still to come back.
    owed: bool,
    /// Petty cash not spent yet.
    left: bool,
    /// Where that came in.
    into: String,
}

struct SheetRow {
    row: Row,
    other: String,
    category: String,
    usual: String,
    voucher: String,
    /// The names of its documents.
    documents: Vec<String>,
    /// What it was for can be filled in: a refund or what a plugin made can't be.
    fill: bool,
    /// Petty cash handed back: neither spent nor paid to you.
    returned: bool,
    n: Decimal,
    a: Amount,
}

struct Sheet {
    link: String,
    payer: String,
    lines: Vec<SheetRow>,
    totals: Vec<Amount>,
    sums: Sums,
    back: Vec<SheetRow>,
    all: String,
    csv: String,
    xlsx: String,
    /// Those of its lines, then the claim's own.
    documents: Vec<Attached>,
}

/// A document of a claim, once, with the first line it belongs to.
struct Attached {
    of: String,
    name: String,
    href: String,
}

#[derive(Template)]
#[template(path = "claims.html")]
struct ClaimsPage<'a> {
    w: &'a Words,
    shell: Shell<'a>,
    unset: bool,
    today: Date,
    waiting: Vec<Waiting>,
    pending_totals: Vec<Amount>,
    older: Vec<Amount>,
    /// The links advances can be put on.
    links: Vec<String>,
    next: String,
    /// The open ones, then the settled.
    batches: [(&'static str, Vec<Batch>); 2],
    payer: String,
    into: String,
    sheet: Option<Sheet>,
}

fn sheet(book: &Book, ask: &Ask, rows: &Rows, link: &str, s: view::Sheet) -> Sheet {
    let last = |a: String| a.rsplit(':').next().unwrap_or("").to_owned();
    let line = |l: view::SheetLine| {
        let (row, files, returned) = (row(book, ask, l.line.entry), l.documents, l.returned);
        let l = l.line;
        SheetRow {
            fill: !row.id.is_empty() && !l.number.is_sign_negative(),
            returned,
            row,
            other: l.other.map(last).unwrap_or_default(),
            category: l.category.unwrap_or_default(),
            usual: l.usual.unwrap_or_default(),
            voucher: l.voucher.unwrap_or_default(),
            documents: files.into_iter().map(file_name).collect(),
            n: l.number,
            a: rows.named(l.number, &l.currency),
        }
    };
    let attached = |(i, f): (Option<usize>, &str)| Attached {
        of: i.map_or_else(String::new, |i| {
            let r = row(book, ask, i);
            format!("{} {}", r.date, r.payee)
        }),
        name: file_name(f),
        href: document_href(&ask.base, f),
    };
    Sheet {
        link: link.to_owned(),
        payer: s.payer,
        totals: amounts(rows, &s.totals),
        sums: s.totals,
        lines: s.lines.into_iter().map(line).collect(),
        back: s.back.into_iter().map(line).collect(),
        all: ask.link("/claims/", &[]),
        csv: ask.link("/claims/", &[("link", link), ("csv", "1")]),
        xlsx: ask.link("/claims/", &[("link", link), ("xlsx", "1")]),
        documents: s.documents.into_iter().map(attached).collect(),
    }
}

fn file_name(path: &str) -> String {
    path.rsplit('/').next().unwrap_or("").to_owned()
}

/// What is claimed as a workbook.
fn as_xlsx(s: &Sheet, w: &Words) -> Option<Vec<u8>> {
    let mut title = vec![format!("{} {}", w.claims, s.link)];
    if !s.payer.is_empty() {
        title.push(format!("{} {}", w.payer, s.payer));
    }
    let head = [
        w.date,
        w.payee,
        w.narration,
        w.paid_with,
        w.category,
        w.voucher,
        w.amount,
        w.currency,
        w.documents,
    ];
    let line = |l: &SheetRow| adzuki_xlsx::Line {
        date: l.row.date,
        texts: [
            l.row.payee.clone(),
            l.row.narration.clone(),
            l.other.clone(),
            if l.category.is_empty() {
                l.usual.clone()
            } else {
                l.category.clone()
            },
            l.voucher.clone(),
        ],
        amount: l.n,
        currency: l.a.currency.clone(),
        documents: l.documents.join("\n"),
    };
    let lines: Vec<_> = s.lines.iter().map(line).collect();
    adzuki_xlsx::claim(w.claims, &title, head, &lines, w.total, &s.sums).ok()
}

/// What is claimed as a table for Excel, which takes a file for UTF-8 by its mark. A text it would run as a formula
/// gets a quote before it.
fn as_csv(s: &Sheet, w: &Words) -> String {
    let text = |t: &str| {
        // spaces before a formula don't stop a spreadsheet from running it
        let runs =
            t.starts_with(['\t', '\r', '\n']) || t.trim_start().starts_with(['=', '+', '-', '@']);
        if runs { format!("'{t}") } else { t.to_owned() }
    };
    let mut out = "\u{feff}".to_owned();
    let head = [
        w.date,
        w.payee,
        w.narration,
        w.paid_with,
        w.category,
        w.voucher,
        w.amount,
        w.currency,
    ];
    csv_row(head.into_iter().map(str::to_owned), &mut out);
    for l in &s.lines {
        let category = if l.category.is_empty() {
            &l.usual
        } else {
            &l.category
        };
        let cells = [
            l.row.date.to_string(),
            text(&l.row.payee),
            text(&l.row.narration),
            text(&l.other),
            text(category),
            text(&l.voucher),
            l.a.exact.to_string(),
            l.a.currency.clone(),
        ];
        csv_row(cells.into_iter(), &mut out);
    }
    out
}

pub fn claims(book: &Book, w: &Words, shell: Shell, ask: &Ask, query: &str) -> Response {
    let accounts = book.claims();
    let rows = Rows::plain(book, w, ask);
    let mut page = ClaimsPage {
        w,
        shell,
        unset: accounts.is_empty(),
        today: ask.today,
        waiting: Vec::new(),
        pending_totals: Vec::new(),
        older: Vec::new(),
        links: Vec::new(),
        next: String::new(),
        batches: [(w.still_open, Vec::new()), (w.settled, Vec::new())],
        payer: String::new(),
        into: String::new(),
        sheet: None,
    };
    if page.unset || !book.ledger.unread.is_empty() {
        return html(200, &page);
    }
    let link = url::get(query, "link");
    if !link.is_empty() {
        let Some(s) = view::sheet(&book.ledger, &book.documents, &accounts, &link) else {
            return Response::text(404, w.no_such_claim);
        };
        let s = sheet(book, ask, &rows, &link, s);
        if url::get(query, "csv") == "1" {
            let name = link.replace('/', "-");
            let csv = as_csv(&s, w);
            return Response::new(200, "text/csv; charset=utf-8", csv)
                .named(&format!("{name}.csv"));
        }
        if url::get(query, "xlsx") == "1" {
            let name = format!("{}.xlsx", link.replace('/', "-"));
            return as_xlsx(&s, w).map_or_else(
                || Response::text(500, "Internal error"),
                |b| Response::new(200, crate::queries::WORKBOOK, b).named(&name),
            );
        }
        page.sheet = Some(s);
        return html(200, &page);
    }
    let all = view::claiming(&book.ledger, &accounts, ask.today);
    for a in all.waiting {
        page.waiting.push(Waiting {
            row: row(book, ask, a.entry),
            category: a.category.unwrap_or_default(),
            voucher: a.voucher.unwrap_or_default(),
            a: rows.named(a.number, &a.currency),
        });
    }
    page.pending_totals = amounts(&rows, &all.totals);
    page.older = amounts(&rows, &all.older);
    (page.next, page.payer, page.into) = (all.next, all.payer, all.into);
    for x in all.batches {
        let (owed, left, b) = (x.owed(), x.left(), x.of);
        let settled = b.settled();
        if !settled && !page.links.contains(&b.link) {
            page.links.push(b.link.clone());
        }
        let c = &b.currency;
        page.batches[usize::from(settled)].1.push(Batch {
            href: ask.link("/claims/", &[("link", &b.link)]),
            float: b.float(),
            first: b.first,
            last: b.last,
            count: b.count,
            advanced: rows.named(b.advanced, c),
            received: rows.named(b.received, c),
            open: rows.named(b.open(), c),
            owed,
            left,
            into: x.into,
            payer: b.payer.unwrap_or_default(),
            link: b.link,
        });
    }
    html(200, &page)
}

/// What is open with an employer for one month's pay.
struct Month {
    link: String,
    href: String,
    last: Date,
    /// They were paid too much.
    owed: bool,
    a: Amount,
    exact: Decimal,
    into: String,
}

struct Theirs {
    name: String,
    /// What they owe, and what is owed to them.
    owes: Vec<Amount>,
    owed: Vec<Amount>,
    last: String,
    entries: Vec<(Row, Vec<Amount>)>,
    more: usize,
}

#[derive(Template)]
#[template(path = "people.html")]
struct PeoplePage<'a> {
    w: &'a Words,
    shell: Shell<'a>,
    unset: bool,
    today: Date,
    deals: [(&'static str, &'static str); 4],
    currency: String,
    /// Who owes or is owed, then the settled.
    people: [(&'static str, Vec<Theirs>); 2],
    /// The months open with an employer.
    employer: Vec<Month>,
    write_off: String,
    pay: Pay,
    lending: bool,
    files: Vec<(&'a str, String)>,
}

/// Entries shown of one person.
const ENTRIES: usize = 100;

pub fn people(book: &Book, w: &Words, shell: Shell, ask: &Ask) -> Response {
    let accounts = book.owing();
    let rows = Rows::plain(book, w, ask);
    let mut page = PeoplePage {
        w,
        shell,
        pay: pay::read(
            book,
            &rows,
            ask.today,
            [w.deducted, w.income_tax, w.net_pay],
        ),
        unset: !accounts.any() && accounts.employer.is_none() && !pay::any(book),
        lending: accounts.any(),
        employer: Vec::new(),
        write_off: format!("{}:Salary:Other", book.ledger.options.root_names()[3]),
        today: ask.today,
        deals: [
            ("lend", w.lend),
            ("collect", w.collect),
            ("borrow", w.borrow),
            ("repay", w.repay),
        ],
        currency: book
            .operating_currencies
            .first()
            .cloned()
            .unwrap_or_default(),
        people: [("", Vec::new()), (w.settled, Vec::new())],
        files: (book.ledger.files.iter())
            .map(|f| (&*f.path, short(book, &f.path)))
            .collect(),
    };
    if page.unset || !book.ledger.unread.is_empty() {
        return html(200, &page);
    }
    let theirs = accounts.employer.as_deref().unwrap_or_default();
    let open = (!theirs.is_empty()).then(|| view::months(&book.ledger, theirs));
    for (d, into) in open.into_iter().flatten() {
        let owed = d.number.is_sign_negative();
        let link = d.link.unwrap_or_default();
        let filter = format!("^{link}");
        let href = if link.is_empty() {
            String::new()
        } else {
            ask.link("/journal/", &[("filter", &filter)])
        };
        let a = rows.named(d.number.abs(), &d.currency);
        page.employer.push(Month {
            link,
            href,
            last: d.last,
            owed,
            a,
            exact: d.number,
            into,
        });
    }
    for x in view::everyone(&book.ledger, &accounts) {
        let p = x.person;
        let settled = p.settled();
        let one = |(i, sums): &(usize, Sums)| (row(book, ask, *i), amounts(&rows, sums));
        page.people[usize::from(settled)].1.push(Theirs {
            name: p.name,
            owes: amounts(&rows, &x.owes),
            owed: amounts(&rows, &x.owed),
            last: p.last.map_or(String::new(), |d| d.to_string()),
            more: p.entries.len().saturating_sub(ENTRIES),
            entries: p.entries.iter().take(ENTRIES).map(one).collect(),
        });
    }
    html(200, &page)
}

fn above_zero(s: &str) -> Option<Decimal> {
    let n = Decimal::from_literal(&s.trim().replace(',', ""))?;
    (!n.is_zero() && !n.is_sign_negative()).then_some(n)
}

/// Whether `account` can be opened: a name under one of the roots, as the ledger's own reading has it.
pub fn opens(account: &str, roots: &[&str; 5]) -> bool {
    let below = |r: &&str| (account.strip_prefix(*r)).is_some_and(|x| x.starts_with(':'));
    roots.iter().any(below)
        && crate::accounts::opens(&format!("2000-01-01 open {account}\n"), account)
}

impl Desk<'_> {
    pub fn date(&self, v: &Value) -> Result<Date, No> {
        let read = parse_date(text(v, "date").trim());
        let date = read.and_then(|(y, m, d)| Date::new(y.into(), m.into(), d.into()));
        date.ok_or_else(|| No::Wrong(self.w().bad_date.to_owned()))
    }

    pub fn claim(&self, v: &Value) -> Done {
        let w = self.w();
        let wrong = |s: &str| No::Wrong(s.to_owned());
        if !no_line(v) {
            return Err(wrong(w.not_an_entry));
        }
        let book = self.book();
        let entries = &book.ledger.directives;
        let accounts = book.claims();
        if accounts.is_empty() || !book.ledger.unread.is_empty() {
            return Err(No::NotThere);
        }
        let link = text(v, "link").trim();
        let mine = |a: &str| {
            accounts
                .iter()
                .any(|x| a == x || a.starts_with(&format!("{x}:")))
        };
        let all = || Claims::read(entries, &accounts, self.today);
        match text(v, "do") {
            "claim" => {
                if !claim::can_be(link) {
                    return Err(wrong(w.bad_claim_link));
                }
                let had = all().batches.into_iter().filter(|b| b.link == link);
                let had: Vec<_> = had.collect();
                if !had.is_empty() && had.iter().all(claim::Batch::settled) {
                    return Err(wrong(w.claim_settled));
                }
                let mut currencies: Vec<String> = had.into_iter().map(|b| b.currency).collect();
                for e in v["entries"].as_array().into_iter().flatten() {
                    let (i, ..) = self.entry(&book, e)?;
                    let Kind::Transaction { postings, .. } = &entries[i].kind else {
                        return Err(No::NotThere);
                    };
                    let own = postings.iter().filter(|p| mine(&p.account));
                    let own: Vec<_> = own
                        .filter_map(|p| p.units.as_ref()?.currency.as_option())
                        .collect();
                    // only an entry with something on the claims account is claimed
                    if own.is_empty() {
                        return Err(wrong(w.nothing_to_claim));
                    }
                    currencies.extend(own.into_iter().cloned());
                }
                if currencies.windows(2).any(|c| c[0] != c[1]) {
                    return Err(wrong(w.mixed_currencies));
                }
                self.each(&book, v, |_, src, span| {
                    let link = format!("^{link}");
                    marks::mark(src, span, &["#reimbursed", &link])
                        .into_iter()
                        .collect()
                })
            }
            "remove" => {
                let link = format!("^{link}");
                self.each(&book, v, |_, src, span| marks::unmark(src, span, &link))
            }
            "fields" => {
                let category = text(v, claim::CATEGORY);
                let expenses = book.ledger.options.root_names()[4];
                let spent = |a: &str| a.strip_prefix(expenses).is_some_and(|r| r.starts_with(':'));
                if !category.is_empty() && !(spent(category) && book.accounts.contains(category)) {
                    return Err(No::Wrong(format!("{} {category}", w.no_expense)));
                }
                self.each(&book, v, |d, src, span| {
                    let Kind::Transaction { postings, .. } = &d.kind else {
                        return Vec::new();
                    };
                    let own = postings.iter().filter(|p| mine(&p.account));
                    let own = own.filter(|p| {
                        let n = p.units.as_ref().and_then(|u| u.number.as_option());
                        n.is_some_and(|n| !n.is_sign_negative())
                    });
                    let Some(p) = own.into_iter().next() else {
                        return Vec::new();
                    };
                    let mut out = Vec::new();
                    for key in [claim::CATEGORY, claim::VOUCHER] {
                        if let Some(new) = v[key].as_str() {
                            let new = Some(new);
                            let edit = marks::set_posting_meta(
                                src,
                                span.clone(),
                                p.span.range(),
                                key,
                                new,
                            );
                            out.extend(edit);
                        }
                    }
                    out
                })
            }
            "pay" => {
                let currency = text(v, "currency");
                let found = (all().batches.into_iter())
                    .find(|b| b.link == link && b.currency == currency)
                    .ok_or(No::NotThere)?;
                let owed = found.open();
                if owed.to_string() != text(v, "owed") || owed.is_zero() || owed.is_sign_negative()
                {
                    return Err(wrong(w.claim_moved));
                }
                let got = above_zero(text(v, "got")).ok_or_else(|| wrong(w.bad_amount))?;
                let into = text(v, "account").trim();
                if !book.accounts.contains(into) {
                    return Err(No::Wrong(format!("{} {into}", w.no_account)));
                }
                let less = (got - owed).is_sign_negative();
                let keep = less && v["keep"] == true;
                let date = self.date(v)?;
                let (difference, open) = if keep || got == owed {
                    (None, Vec::new())
                } else {
                    book.difference_from(date)
                };
                let payment = Payment {
                    date,
                    payee: text(v, "payee").to_owned(),
                    narration: w.payment_note.to_owned(),
                    link: link.to_owned(),
                    owed,
                    got,
                    currency: currency.to_owned(),
                    into: into.to_owned(),
                    claims: accounts[0].clone(),
                    difference,
                };
                let unnamed = !keep && got != owed && payment.difference.is_none();
                let txn = payment.txn().filter(|_| !unnamed);
                let txn = txn.ok_or_else(|| {
                    let eg = "custom \"adzuki-report\" \"claims-difference\" Income:…";
                    No::Wrong(format!("{} {eg}", w.no_difference))
                })?;
                self.put_txn(&book, v, open, &txn)
            }
            "give-back" => {
                let currency = text(v, "currency");
                let found = (all().batches.into_iter())
                    .find(|b| b.link == link && b.currency == currency && b.float())
                    .ok_or(No::NotThere)?;
                let open = found.open();
                if open.to_string() != text(v, "owed") || !open.is_sign_negative() || open.is_zero()
                {
                    return Err(wrong(w.claim_moved));
                }
                let from = text(v, "account").trim();
                if !book.accounts.contains(from) || mine(from) {
                    return Err(No::Wrong(format!("{} {from}", w.no_account)));
                }
                let txn = Settle {
                    date: self.date(v)?,
                    payee: text(v, "payee").to_owned(),
                    narration: w.float_returned.to_owned(),
                    link: Some(link.to_owned()),
                    at: accounts[0].clone(),
                    open,
                    currency: currency.to_owned(),
                    to: from.to_owned(),
                };
                self.put_txn(&book, v, Vec::new(), &txn.txn())
            }
            _ => Err(No::NotThere),
        }
    }

    /// What is open for a month's pay: paid late or returned, or written off to an account.
    pub fn wages(&self, v: &Value) -> Done {
        let w = self.w();
        let wrong = |s: &str| No::Wrong(s.to_owned());
        if !no_line(v) {
            return Err(wrong(w.not_an_entry));
        }
        let book = self.book();
        let entries = &book.ledger.directives;
        let theirs = book.owing().employer;
        let theirs = theirs.filter(|_| book.ledger.unread.is_empty());
        let theirs = theirs.ok_or(No::NotThere)?;
        let (link, currency) = (text(v, "link"), text(v, "currency"));
        let this = |d: &Difference| {
            d.link.as_deref().unwrap_or_default() == link && d.currency == currency
        };
        let found = employer(entries, &theirs).into_iter().find(this);
        let found = found.filter(|d| d.number.to_string() == text(v, "owed"));
        let d = found.ok_or_else(|| wrong(w.wages_moved))?;
        let to = text(v, "account").trim();
        let date = self.date(v)?;
        let off = v["off"] == true;
        let roots = book.ledger.options.root_names();
        let below = |r: &str| to.strip_prefix(r).is_some_and(|x| x.starts_with(':'));
        let known = book.accounts.contains(to);
        // money moves on accounts there are; a write-off may open the account it goes to
        let fits = if off {
            !below(roots[0]) && !below(roots[1]) && (known || opens(to, &roots))
        } else {
            known && (below(roots[0]) || below(roots[1])) && to != theirs
        };
        if !fits {
            return Err(No::Wrong(format!("{} {to}", w.no_account)));
        }
        let (payee, _) = settle::paid(entries, d.link.as_deref(), &theirs, roots);
        let what = match (off, d.number.is_sign_negative()) {
            (true, _) => w.written_off,
            (false, true) => w.pay_returned,
            (false, false) => w.back_pay,
        };
        let month = d.link.as_deref().and_then(settle::month_of);
        let txn = Settle {
            date,
            payee,
            narration: month.map_or(what.to_owned(), |m| format!("{m} {what}")),
            link: d.link,
            at: theirs,
            open: d.number,
            currency: d.currency,
            to: to.to_owned(),
        };
        let open = (!known).then(|| (to.to_owned(), format!("{date} open {to}\n")));
        self.put_txn(&book, v, open.into_iter().collect(), &txn.txn())
    }

    /// A transaction written where it goes, after the `open`s of the accounts it needs.
    pub fn put_txn(
        &self,
        book: &Book,
        v: &Value,
        open: Vec<(String, String)>,
        txn: &intent::NewTxn,
    ) -> Done {
        let accounts = txn.postings.iter().map(|p| p.account.clone()).collect();
        let written = intent::render(txn, style(book));
        let mut new: Vec<_> = open
            .into_iter()
            .map(|(account, text)| (txn.date, text, vec![account]))
            .collect();
        new.push((txn.date, written.clone(), accounts));
        let put = self.put(book, text(v, "file"), &new)?;
        let file = put.last().map_or(String::new(), |p| short(book, &p.file));
        let put = put.into_iter().map(|p| (p.file, p.now)).collect();
        let mut done = self.write(book, put, Some(v["force"] == true))?;
        done["file"] = json!(file);
        done["text"] = json!(written);
        Ok(done)
    }

    pub fn loan(&self, v: &Value) -> Done {
        let w = self.w();
        let wrong = |s: &str| No::Wrong(s.to_owned());
        if !no_line(v) {
            return Err(wrong(w.not_an_entry));
        }
        let book = self.book();
        let entries = &book.ledger.directives;
        let accounts = book.owing();
        if !book.ledger.unread.is_empty() {
            return Err(No::NotThere);
        }
        let (deal, word) = match text(v, "deal") {
            "lend" => (Deal::Lend, w.lend),
            "collect" => (Deal::Collect, w.collect),
            "borrow" => (Deal::Borrow, w.borrow),
            "repay" => (Deal::Repay, w.repay),
            _ => return Err(No::NotThere),
        };
        let name = text(v, "name").trim();
        if name.is_empty() {
            return Err(wrong(w.person_missing));
        }
        let account = text(v, "account").trim();
        if !book.accounts.contains(account) {
            return Err(No::Wrong(format!("{} {account}", w.no_account)));
        }
        let typed = text(v, "amount").trim();
        let (number, currency) = typed.split_once(' ').unwrap_or((typed, ""));
        let mut currency = currency.trim().to_owned();
        if currency.is_empty() {
            currency = book
                .operating_currencies
                .first()
                .cloned()
                .unwrap_or_default();
        }
        let number = if typed.is_empty() {
            let known = everyone(entries, &accounts)
                .into_iter()
                .find(|p| p.name == name);
            let nets = known.map(|p| p.net).unwrap_or_default();
            let there = |(_, n): &&(String, Decimal)| match deal {
                Deal::Collect => !n.is_sign_negative(),
                Deal::Repay => n.is_sign_negative(),
                _ => false,
            };
            let mut open = nets.iter().filter(there);
            // in full is plain only when it is in one currency
            let (Some((c, n)), None) = (open.next(), open.next()) else {
                return Err(wrong(if matches!(deal, Deal::Collect | Deal::Repay) {
                    w.nothing_owed
                } else {
                    w.bad_amount
                }));
            };
            currency.clone_from(c);
            n.abs()
        } else {
            above_zero(number).ok_or_else(|| wrong(w.bad_amount))?
        };
        let note = text(v, "note").trim();
        let loan = Loan {
            deal,
            date: self.date(v)?,
            name: name.to_owned(),
            number,
            currency,
            account: account.to_owned(),
            narration: if note.is_empty() { word } else { note }.to_owned(),
            key: text(v, "key").to_owned(),
        };
        let unset = |key: &str, account: &str| {
            No::Wrong(format!(
                "{} custom \"adzuki-report\" \"{key}\" {account}",
                w.people_unset
            ))
        };
        let (open, txn) = loan.write(entries, &accounts).map_err(|e| match e {
            Lacks::Receivable => unset("people", "Assets:…"),
            Lacks::Loans => unset("loans", "Liabilities:…"),
            Lacks::Key => wrong(w.bad_loan_key),
            Lacks::Taken => wrong(w.loan_key_taken),
        })?;
        self.put_txn(&book, v, open.into_iter().collect(), &txn)
    }
}
