//! The planning page's subscriptions and budgets, and what is written of them (docs/planning.md).

use adzuki_core::data::{Directive, Kind, MetaValue};
use adzuki_core::{Date, Decimal, FileId};
use adzuki_diag::Lang;
use adzuki_edit::intent::{self, quoted};
use adzuki_edit::{TextEdit, apply, marks};
use adzuki_plan::subs::{self, Status, Sub};
use adzuki_plan::{Occurrence, Plans, Rule, State, occurrences};
use adzuki_syntax::{parse, parse_date};
use serde_json::Value;

use crate::accounts::{title, typed};
use crate::book::Book;
use crate::edit::{Desk, Done, No, entry_source, no_line, source, style, text, was};
use crate::page::{Amount, Ask, Rows, entry_path};
use crate::plan::{every, plans};
use crate::words::Words;

/// How many of the last charges are shown.
const CHARGES: usize = 6;

pub struct Charge {
    pub date: Date,
    pub amount: Amount,
    pub id: String,
    pub was: String,
    /// What it can be turned into: paid on top of the one before, or a period of its own.
    pub to: Option<bool>,
    pub note: &'static str,
}

/// The fields of a subscription, for one that is there or for a new one.
#[derive(Default)]
pub struct Form {
    pub name: String,
    pub amount: String,
    pub currency: String,
    pub every: String,
    pub choices: Vec<(String, String)>,
    pub payee: String,
    pub account: String,
    pub funding: String,
    pub date: String,
    pub next: String,
    pub trial: String,
    pub manual: bool,
    pub varies: bool,
}

pub struct Row {
    pub f: Form,
    pub seen: String,
    pub href: String,
    pub every: String,
    pub amount: Amount,
    pub a_year: Amount,
    pub on: bool,
    pub state: &'static str,
    /// The next day it isn't in the ledger yet, one that is due before those to come.
    pub next: String,
    pub charges: Vec<Charge>,
    pub paid: Vec<Amount>,
    pub times: usize,
}

/// The intervals to choose from, `now` among them.
fn choices(now: &str, w: &Words) -> Vec<(String, String)> {
    let mut words = vec![
        "weekly",
        "2 weeks",
        "monthly",
        "quarterly",
        "half-yearly",
        "yearly",
    ];
    if !words.contains(&now) {
        words.push(now);
    }
    let one = |t: &str| Some((t.to_owned(), every(subs::period(t)?, lang(w))));
    words.into_iter().filter_map(one).collect()
}

fn lang(w: &Words) -> Lang {
    if w.lang.starts_with("zh") {
        Lang::Zh
    } else {
        Lang::En
    }
}

/// The lines of an entry kind as one mark: whether they are still as the page had them.
fn seen<'a>(book: &Book, all: impl Iterator<Item = &'a usize>) -> String {
    let each = all.map(|i| was(book, &book.ledger.directives[*i]));
    each.collect::<Vec<_>>().join(".")
}

fn lines_of(s: &Sub) -> impl Iterator<Item = &usize> {
    s.lines.iter().map(|(i, _)| i)
}

fn day_text(d: Option<Date>) -> String {
    d.map_or(String::new(), |d| d.to_string())
}

/// The next charge that can still be skipped.
fn next_of(found: &[Occurrence], r: &Rule, today: Date) -> Option<Date> {
    let mine =
        |o: &&Occurrence| std::ptr::eq(o.rule, r) && matches!(o.state, State::Coming | State::Due);
    let all = found.iter().filter(mine).filter(|o| o.date >= today);
    all.map(|o| o.date).min()
}

pub fn rows(rows: &Rows, plans: &Plans, found: &[Occurrence], ask: &Ask) -> Vec<Row> {
    let (book, w) = (rows.book, rows.w);
    let entries = &book.ledger.directives;
    let mut out = Vec::new();
    for r in &plans.rules {
        let Some(s) = &r.sub else { continue };
        let mut paid: Vec<(String, Decimal)> = Vec::new();
        let (mut charges, mut before) = (Vec::new(), None::<Date>);
        let period = r
            .every
            .nth(r.first, 1)
            .map_or(0, |d| d.ordinal() - r.first.ordinal());
        for &i in &s.charges {
            let Some((n, c)) = subs::paid(&entries[i], s, expenses(book)) else {
                continue;
            };
            match paid.iter_mut().find(|(x, _)| x == c) {
                Some((_, sum)) => *sum = *sum + n,
                None => paid.push((c.to_owned(), n)),
            }
            let (top, back) = (s.topups.contains(&i), s.refunds.contains(&i));
            let Some(id) = book.ids[i] else { continue };
            // paid before the last period was well over: it may be on top of it
            let soon = !back
                && before
                    .is_some_and(|b| (entries[i].date.ordinal() - b.ordinal()) * 5 < period * 4);
            charges.push(Charge {
                date: entries[i].date,
                amount: rows.named(n, c),
                id: id.0.to_string(),
                was: was(book, &entries[i]),
                to: if top {
                    Some(false)
                } else {
                    soon.then_some(true)
                },
                note: if top { w.topup } else { "" },
            });
            if !top && !back {
                before = Some(entries[i].date);
            }
        }
        let times = charges.len();
        charges.drain(..times.saturating_sub(CHARGES));
        charges.reverse();
        let on = s.status == Status::Active;
        let year = Decimal::new(false, 0, 0);
        let whole = r.a_year(&book.ledger.options.root_names()[..2]);
        let year = whole.first().map_or(year, |(_, n)| *n);
        out.push(Row {
            f: Form {
                name: r.name.clone(),
                amount: s.number.to_fixed(),
                currency: s.currency.clone(),
                choices: choices(&subs::word(r.every), w),
                every: subs::word(r.every),
                payee: r.payee.clone().unwrap_or_default(),
                account: s.account.clone(),
                funding: s.funding.clone(),
                date: ask.today.to_string(),
                next: day_text(s.next.filter(|n| *n > ask.today)),
                trial: day_text(s.trial),
                manual: s.manual,
                varies: r.varies,
            },
            seen: seen(book, lines_of(s)),
            href: crate::forms::editor_href(book, ask, &r.file, r.line),
            every: every(r.every, lang(w)),
            amount: rows.named(s.number, &s.currency),
            a_year: rows.named(year.abs(), &s.currency),
            on,
            state: match s.status {
                Status::Active => "",
                Status::Paused => w.paused,
                Status::Cancelled => w.cancelled,
            },
            next: if on {
                day_text(next_of(found, r, ask.today))
            } else {
                String::new()
            },
            charges,
            paid: paid.iter().map(|(c, n)| rows.named(*n, c)).collect(),
            times,
        });
    }
    // those that go on first, by their next day
    out.sort_by(|a, b| {
        let key = |r: &Row| (!r.on, r.next.is_empty(), r.next.clone(), r.f.name.clone());
        key(a).cmp(&key(b))
    });
    out
}

fn expenses(book: &Book) -> &str {
    let [.., expenses] = book.ledger.options.root_names();
    expenses
}

/// A budget as the ledger has it: Fava's reading, which `adzuki_report::budgets` has too.
struct Budget<'a> {
    at: usize,
    account: &'a str,
    every: &'static str,
    number: Decimal,
    currency: &'a str,
    date: Date,
}

const SPANS: [&str; 5] = ["daily", "weekly", "monthly", "quarterly", "yearly"];

fn read_budget(at: usize, d: &Directive) -> Option<Budget<'_>> {
    let Kind::Custom {
        kind,
        values: Some(v),
    } = &d.kind
    else {
        return None;
    };
    let [
        (MetaValue::Str(account) | MetaValue::Account(account), _),
        (MetaValue::Str(every), _),
        (MetaValue::Amount(a), _),
    ] = v.as_slice()
    else {
        return None;
    };
    let every = SPANS.iter().find(|s| **s == every.to_lowercase())?;
    (kind == "budget").then_some(Budget {
        at,
        account,
        every,
        number: *a.number.as_option()?,
        currency: a.currency.as_option()?,
        date: d.date,
    })
}

fn budgets(book: &Book) -> Vec<Budget<'_>> {
    let all = book.ledger.directives.iter().enumerate();
    all.filter_map(|(i, d)| read_budget(i, d)).collect()
}

pub struct Past {
    pub date: Date,
    pub amount: String,
    pub href: String,
}

pub struct BudgetRow {
    /// From when a change counts: this month, unless the line in force is later.
    pub from: Date,
    pub account: String,
    pub title: String,
    pub href: String,
    pub seen: String,
    pub every: &'static str,
    pub span: &'static str,
    pub number: String,
    pub currency: String,
    pub amount: Amount,
    /// All its lines, the latest first.
    pub past: Vec<Past>,
}

pub fn spans(w: &Words) -> Vec<(&'static str, &'static str)> {
    SPANS.into_iter().zip(w.budget_spans.split('|')).collect()
}

/// The budgets in force or to come, an account's in each currency.
pub fn budget_rows(rows: &Rows, ask: &Ask) -> Vec<BudgetRow> {
    let (book, w) = (rows.book, rows.w);
    let all = budgets(book);
    let mut out: Vec<BudgetRow> = Vec::new();
    for b in &all {
        if out
            .iter()
            .any(|r| r.account == b.account && r.currency == b.currency)
        {
            continue;
        }
        let mine: Vec<&Budget> = (all.iter())
            .filter(|x| x.account == b.account && x.currency == b.currency)
            .collect();
        let now = mine.iter().rposition(|x| x.date <= ask.today);
        let later = mine
            .iter()
            .any(|x| x.date > ask.today && !x.number.is_zero());
        let shown = now.map_or(mine[0], |i| mine[i]);
        let month = Date {
            day: 1,
            ..ask.today
        };
        if shown.number.is_zero() && !later {
            continue;
        }
        let span = |every| {
            spans(w)
                .iter()
                .find(|(s, _)| *s == every)
                .map_or("", |(_, n)| *n)
        };
        let past = mine.iter().rev().filter_map(|x| {
            Some(Past {
                date: x.date,
                amount: format!(
                    "{} {} · {}",
                    rows.amount(x.number, x.currency).text,
                    x.currency,
                    span(x.every)
                ),
                href: ask.link(&entry_path(book.ids[x.at]?), &[]),
            })
        });
        out.push(BudgetRow {
            title: book.label(b.account, w).to_owned(),
            href: ask.to_account(b.account),
            seen: seen(book, mine.iter().map(|x| &x.at)),
            from: shown.date.max(month),
            every: shown.every,
            span: span(shown.every),
            number: shown.number.to_fixed(),
            currency: b.currency.to_owned(),
            amount: rows.named(shown.number, b.currency),
            past: past.collect(),
            account: b.account.to_owned(),
        });
    }
    out.sort_by(|a, b| a.account.cmp(&b.account));
    out
}

// ── writing ──

fn wrong(s: &str) -> No {
    No::Wrong(s.to_owned())
}

/// A date in a field; none when it is empty.
fn date_in(v: &Value, k: &str, w: &Words) -> Result<Option<Date>, No> {
    let t = text(v, k).trim();
    if t.is_empty() {
        return Ok(None);
    }
    let read = parse_date(t);
    let date = read.and_then(|(y, m, d)| Date::new(y.into(), m.into(), d.into()));
    date.map(Some).ok_or_else(|| wrong(w.bad_date))
}

/// Whether a text is one `custom` of this kind, and nothing else.
fn one_custom(text: &str, of: &str) -> bool {
    let read = parse(FileId(0), "", text);
    read.errors.is_empty()
        && matches!(read.directives.as_slice(),
            [d] if matches!(&d.kind, Kind::Custom { kind, .. } if kind == of))
}

/// The metadata of a plan's line by its key; none where there is nothing to say.
type Meta = Vec<(&'static str, Option<String>)>;

/// What the form of a subscription gives, checked.
struct Given {
    name: String,
    every: String,
    amount: String,
    meta: Meta,
}

/// The plan in force, as [`Given::meta`] has it.
fn had(r: &Rule, s: &Sub) -> Meta {
    let some = |t: &str| (!t.is_empty()).then(|| quoted(t));
    vec![
        ("account", some(&s.account)),
        ("funding", some(&s.funding)),
        ("payee", some(r.payee.as_deref().unwrap_or(""))),
        ("trial_end", s.trial.map(|d| d.to_string())),
        ("renew", s.manual.then(|| "\"manual\"".to_owned())),
        ("variable", r.varies.then(|| "TRUE".to_owned())),
        ("next", s.next.map(|d| d.to_string())),
    ]
}

impl Given {
    /// What the request says; what it doesn't is as it was.
    fn read(
        book: &Book,
        v: &Value,
        w: &Words,
        from: Date,
        was: Option<(&Rule, &Sub)>,
    ) -> Result<Self, No> {
        let field = |k| text(v, k).trim();
        let given = |k: &str| was.is_none() || v.get(k).is_some();
        let name = was.map_or_else(|| field("name"), |(r, _)| &r.name);
        if name.is_empty() {
            return Err(wrong(w.needs_name));
        }
        let every = match was {
            Some((r, _)) if !given("every") => r.every,
            _ => subs::period(field("every")).ok_or_else(|| wrong(w.bad_every))?,
        };
        let currency = match was {
            Some((_, s)) if !given("currency") => s.currency.clone(),
            _ => field("currency").to_uppercase(),
        };
        let n = match was {
            Some((_, s)) if !given("amount") => Some(s.number),
            _ => typed(book, field("amount"), &currency),
        };
        let n = n.filter(|n| !n.is_zero() && !n.is_sign_negative());
        let n = n.ok_or_else(|| wrong(w.bad_amount))?;
        let account = |k| {
            let a = field(k);
            if book.accounts.contains(a) && !book.closed.contains_key(a) {
                Ok(Some(quoted(a)))
            } else {
                Err(No::Wrong(format!("{} {a}", w.no_account)))
            }
        };
        let mut meta = was.map_or(Vec::new(), |(r, s)| had(r, s));
        let mut put =
            |k: &'static str, x: Option<String>| match meta.iter_mut().find(|(y, _)| *y == k) {
                Some(m) => m.1 = x,
                None => meta.push((k, x)),
            };
        for k in ["account", "funding"] {
            if given(k) {
                put(k, account(k)?);
            }
        }
        if given("payee") {
            put(
                "payee",
                Some(field("payee")).filter(|p| !p.is_empty()).map(quoted),
            );
        }
        if given("trial") {
            put("trial_end", date_in(v, "trial", w)?.map(|d| d.to_string()));
        }
        if given("manual") {
            put(
                "renew",
                (v["manual"] == true).then(|| "\"manual\"".to_owned()),
            );
        }
        if given("varies") {
            put("variable", (v["varies"] == true).then(|| "TRUE".to_owned()));
        }
        if given("next") {
            let next = date_in(v, "next", w)?;
            if next.is_some_and(|n| n <= from) {
                return Err(wrong(w.next_too_early));
            }
            put("next", next.map(|d| d.to_string()));
        } else if was.is_some_and(|(_, s)| s.next.is_none_or(|n| n <= from)) {
            put("next", None);
        }
        Ok(Self {
            name: name.to_owned(),
            every: subs::word(every),
            amount: format!("{} {currency}", n.to_fixed()),
            meta,
        })
    }

    fn head(&self, day: Date) -> String {
        let (name, every) = (quoted(&self.name), quoted(&self.every));
        format!(
            "{day} custom \"subscription\" {name} {every} {}\n",
            self.amount
        )
    }
}

/// What takes back something the lines before say.
fn none(key: &str) -> &'static str {
    match key {
        "renew" => "\"auto\"",
        "variable" => "FALSE",
        _ => "\"\"",
    }
}

/// `head` in place of an entry's own, whose comment and further lines stay.
fn with_head(src: &str, entry: std::ops::Range<usize>, head: &str) -> String {
    let old = intent::entry_text(src, entry.clone());
    let rest = old.split_once('\n').map_or("", |(_, r)| r);
    let note = marks::head_comment(src, entry).map_or(String::new(), |c| format!(" {c}"));
    format!("{}{note}\n{rest}", head.trim_end())
}

fn with_meta(text: &mut String, key: &str, value: Option<&str>) {
    let e = marks::set_meta(text, 0..text.len(), key, value);
    if let Some(e) = e {
        *text = apply(text, &[e]);
    }
}

impl Desk<'_> {
    /// Takes entries out and edits others, each file from its end.
    fn rewrite(&self, book: &Book, v: &Value, all: Vec<(usize, Option<&str>)>) -> Done {
        let mut files: Vec<(String, String)> = Vec::new();
        let mut each = Vec::new();
        for (i, unlink) in all {
            let id = book.ids[i].ok_or(No::NotThere)?;
            let (_, file, span, _) = entry_source(book, id).ok_or(No::NotThere)?;
            each.push((file.to_owned(), span, unlink));
        }
        each.sort_by_key(|(_, span, _)| std::cmp::Reverse(span.start));
        for (file, span, unlink) in each {
            let i = files.iter().position(|(f, _)| *f == file);
            let i = match i {
                Some(i) => i,
                None => {
                    let src = source(book, &file).ok_or(No::NotThere)?;
                    files.push((file, src.to_owned()));
                    files.len() - 1
                }
            };
            let now = &mut files[i].1;
            let edits = match unlink {
                Some(link) => marks::unmark(now, span, link),
                None => vec![intent::delete(now, span)],
            };
            *now = apply(now, &edits);
        }
        self.write(book, files, Some(v["force"] == true))
    }

    /// A subscription added, changed from a day on, paused, cancelled, a day of it skipped, or taken out; and a charge
    /// said to be on top of the one before.
    pub fn subscription(&self, v: &Value) -> Done {
        let (book, w) = (self.book(), self.w());
        if !no_line(v) || !book.ledger.unread.is_empty() {
            return Err(No::NotThere);
        }
        let plans = plans(&book);
        let entries = &book.ledger.directives;
        let find = |name: &str| (plans.rules.iter()).find(|r| r.name == name && r.sub.is_some());
        let force = Some(v["force"] == true);
        let act = text(v, "do");
        if act == "new" {
            let start = date_in(v, "date", w)?.ok_or_else(|| wrong(w.bad_date))?;
            let given = Given::read(&book, v, w, start, None)?;
            let named = |d: &&std::sync::Arc<Directive>| {
                matches!(&d.kind,
                Kind::Custom { kind, values: Some(x) } if kind == subs::META
                    && matches!(x.first(), Some((MetaValue::Str(n), _)) if *n == given.name))
            };
            if entries.iter().any(|d| named(&d)) {
                return Err(wrong(w.name_taken));
            }
            let base = subs::link(&given.name);
            let taken = |l: &str| {
                plans
                    .rules
                    .iter()
                    .any(|r| r.sub.as_ref().is_some_and(|s| s.link == l))
            };
            let links = std::iter::once(base.clone()).chain((2..).map(|n| format!("{base}-{n}")));
            let link = links.into_iter().find(|l| !taken(l)).unwrap_or(base);
            let mut now = given.head(start);
            for (k, x) in given.meta.iter().filter(|(_, x)| x.is_some()) {
                with_meta(&mut now, k, x.as_deref());
            }
            with_meta(&mut now, "link", Some(&quoted(&link)));
            let now = adzuki_edit::format(&now, style(&book));
            if !one_custom(&now, subs::META) {
                return Err(wrong(w.not_an_entry));
            }
            let mut more = Vec::new();
            for e in v["entries"].as_array().into_iter().flatten() {
                let (i, file, span) = self.entry(&book, e)?;
                if owned(&plans, i) {
                    return Err(No::NotThere);
                }
                let src = source(&book, file).ok_or(No::NotThere)?;
                let mark = format!("^{link}");
                more.extend(marks::mark(src, span, &[&mark]).map(|e| (file.to_owned(), e)));
            }
            let put = self.put_with(&book, "", &[(start, now, Vec::new())], more)?;
            let put = put.into_iter().map(|p| (p.file, p.now)).collect();
            return self.write(&book, put, force);
        }
        let rule = find(text(v, "name")).ok_or(No::NotThere)?;
        let s = rule.sub.as_ref().ok_or(No::NotThere)?;
        // joining one says nothing of the plan's own lines
        if act != "join" && seen(&book, lines_of(s)) != text(v, "seen") {
            return Err(No::Changed(rule.name.clone()));
        }
        // a day skipped may be to come: what came last is the last of the others
        let last = s
            .lines
            .iter()
            .rev()
            .find(|(_, skip)| !skip)
            .map(|(i, _)| *i);
        let last = last.ok_or(No::NotThere)?;
        let from = |day: Option<Date>| {
            let day = day.filter(|d| *d >= entries[last].date);
            day.ok_or_else(|| wrong(w.before_last))
        };
        match act {
            "change" => {
                let day = from(date_in(v, "date", w)?)?;
                let given = Given::read(&book, v, w, day, Some((rule, s)))?;
                let was = had(rule, s);
                let same = given.every == subs::word(rule.every)
                    && given.amount == format!("{} {}", s.number.to_fixed(), s.currency);
                let differs: Vec<_> = (given.meta.iter().zip(&was))
                    .filter(|((k, x), (_, y))| if *k == "next" { x.is_some() } else { x != y })
                    .map(|(m, _)| m)
                    .collect();
                let moved = (given.meta.iter().zip(&was)).any(|(x, y)| x != y);
                if s.status == Status::Active && same && !moved {
                    return Err(wrong(w.nothing_to_change));
                }
                // the second change of one day takes the first one's place, with what that said besides
                let again = entries[last].date == day;
                let mut now = given.head(day);
                let id = book.ids[last].ok_or(No::NotThere)?;
                let (_, file, span, _) = entry_source(&book, id).ok_or(No::NotThere)?;
                let src = source(&book, file).ok_or(No::NotThere)?;
                if again {
                    now = with_head(src, span.clone(), &now);
                    let alone = lines_of(s).count() == 1;
                    for (k, x) in &given.meta {
                        let had = was.iter().any(|(y, z)| y == k && z.is_some());
                        let back = (x.is_none() && had && !alone && *k != "next").then(|| none(k));
                        with_meta(&mut now, k, x.as_deref().or(back));
                    }
                    with_meta(&mut now, "status", None);
                    with_meta(&mut now, "until", None);
                } else {
                    for (k, x) in differs {
                        with_meta(&mut now, k, Some(x.as_deref().unwrap_or(none(k))));
                    }
                }
                let now = adzuki_edit::format(&now, style(&book));
                if !one_custom(&now, subs::META) {
                    return Err(wrong(w.not_an_entry));
                }
                if !again {
                    return self.put_after(&book, v, s, day, now);
                }
                let now = apply(src, &[intent::change(src, span, &now)]);
                self.write(&book, vec![(file.to_owned(), now)], force)
            }
            "pause" | "cancel" => {
                let day = from(date_in(v, "date", w)?)?;
                let to = if act == "pause" {
                    (Status::Paused, "paused")
                } else {
                    (Status::Cancelled, "cancelled")
                };
                if s.status == to.0 {
                    return Err(wrong(w.nothing_to_change));
                }
                let name = quoted(&rule.name);
                self.put_after(
                    &book,
                    v,
                    s,
                    day,
                    format!("{day} custom \"subscription\" {name} \"{}\"\n", to.1),
                )
            }
            "skip" => {
                let far = self.today.add_days(800).unwrap_or(self.today);
                let found = occurrences(&plans, entries, self.today, far);
                let day = next_of(&found, rule, self.today).ok_or(No::NotThere)?;
                if day.to_string() != text(v, "next") {
                    return Err(No::Changed(rule.name.clone()));
                }
                let name = quoted(&rule.name);
                self.put_after(
                    &book,
                    v,
                    s,
                    day,
                    format!("{day} custom \"subscription\" {name} \"skip\"\n"),
                )
            }
            "join" => {
                let (i, file, span) = self.entry(&book, v)?;
                let paid = subs::paid(&entries[i], s, expenses(&book));
                if owned(&plans, i) || paid.is_none() {
                    return Err(No::NotThere);
                }
                let src = source(&book, file).ok_or(No::NotThere)?;
                let mark = format!("^{}", s.link);
                let e = marks::mark(src, span, &[&mark]).ok_or(No::NotThere)?;
                self.write(&book, vec![(file.to_owned(), apply(src, &[e]))], force)
            }
            "topup" => {
                let (i, file, span) = self.entry(&book, v)?;
                let on = v["on"] == true;
                let first = s.charges.iter().find(|c| !s.refunds.contains(c));
                let fits = s.charges.contains(&i)
                    && !s.refunds.contains(&i)
                    && s.topups.contains(&i) != on
                    && first != Some(&i);
                if !fits {
                    return Err(No::NotThere);
                }
                let src = source(&book, file).ok_or(No::NotThere)?;
                let e = marks::set_meta(src, span, subs::TOPUP, on.then_some("TRUE"))
                    .ok_or(No::NotThere)?;
                self.write(&book, vec![(file.to_owned(), apply(src, &[e]))], force)
            }
            "delete" => {
                let mut all: Vec<_> = lines_of(s).map(|i| (*i, None)).collect();
                let link = format!("^{}", s.link);
                if v["unlink"] == true {
                    let linked = s.charges.iter().filter(|i| {
                        matches!(&entries[**i].kind,
                        Kind::Transaction { links, .. } if links.iter().any(|l| **l == *s.link))
                    });
                    all.extend(linked.map(|i| (*i, Some(&*link))));
                }
                self.rewrite(&book, v, all)
            }
            _ => Err(No::NotThere),
        }
    }

    /// A subscription's line, after the one it has on that day: those of one day go by their lines.
    fn put_after(&self, book: &Book, v: &Value, s: &Sub, day: Date, text: String) -> Done {
        let of_day = |i: &&usize| book.ledger.directives[**i].date == day;
        let Some(&before) = lines_of(s).filter(of_day).last() else {
            return self.put_line(book, v, day, text);
        };
        let id = book.ids[before].ok_or(No::NotThere)?;
        let (_, file, span, had) = entry_source(book, id).ok_or(No::NotThere)?;
        let src = source(book, file).ok_or(No::NotThere)?;
        let both = format!("{}\n{text}", had.trim_end());
        let now = apply(src, &[intent::change(src, span, &both)]);
        self.write(book, vec![(file.to_owned(), now)], Some(v["force"] == true))
    }

    fn put_line(&self, book: &Book, v: &Value, day: Date, text: String) -> Done {
        let put = self.put(book, "", &[(day, text, Vec::new())])?;
        let put = put.into_iter().map(|p| (p.file, p.now)).collect();
        self.write(book, put, Some(v["force"] == true))
    }

    /// A budget from a day on, in place of one of that day; nothing a month is none.
    pub fn budget(&self, v: &Value) -> Done {
        let (book, w) = (self.book(), self.w());
        if !no_line(v) || !book.ledger.unread.is_empty() {
            return Err(No::NotThere);
        }
        let field = |k| text(v, k).trim();
        let (account, currency) = (field("account"), field("currency").to_uppercase());
        let all = budgets(&book);
        let mine: Vec<&Budget> = (all.iter())
            .filter(|b| b.account == account && b.currency == currency)
            .collect();
        // a new one, which may be of an account that had one before, or one that is there as the page had it
        let new = text(v, "do") == "new";
        if !new && seen(&book, mine.iter().map(|b| &b.at)) != text(v, "seen") {
            return Err(No::Changed(title(&book, account)));
        }
        let [.., income, expenses] = book.ledger.options.root_names();
        let under = |r: &str| {
            account
                .strip_prefix(r)
                .is_some_and(|x| x.starts_with(':') || x.is_empty())
        };
        if !book.has(account) || ![income, expenses].iter().any(|r| under(r)) {
            return Err(No::Wrong(format!("{} {account}", w.no_account)));
        }
        let day = date_in(v, "date", w)?.ok_or_else(|| wrong(w.bad_date))?;
        let every = SPANS
            .iter()
            .find(|s| **s == field("every"))
            .ok_or_else(|| wrong(w.bad_every))?;
        let n = if v["stop"] == true {
            Some(Decimal::new(false, 0, 0))
        } else {
            typed(&book, field("amount"), &currency)
        };
        let n = n
            .filter(|n| !n.is_sign_negative())
            .ok_or_else(|| wrong(w.bad_amount))?;
        // a root alone isn't an account in the syntax
        let name = if account.contains(':') {
            account.to_owned()
        } else {
            quoted(account)
        };
        let line = format!(
            "{day} custom \"budget\" {name} \"{every}\" {} {currency}\n",
            n.to_fixed()
        );
        if !one_custom(&line, "budget") {
            return Err(wrong(w.bad_amount));
        }
        let line = adzuki_edit::format(&line, style(&book));
        // it would never count
        let later = |b: &&&Budget| b.date > day && b.date <= self.today;
        if let Some(b) = mine.iter().rev().find(later) {
            return Err(No::Wrong(format!("{} {}", w.budget_since, b.date)));
        }
        let Some(old) = mine.iter().rev().find(|b| b.date == day) else {
            return self.put_line(&book, v, day, line);
        };
        // one stopped that day starts again
        if new && !old.number.is_zero() {
            return Err(wrong(w.budget_that_day));
        }
        let id = book.ids[old.at].ok_or(No::NotThere)?;
        let (_, file, span, _) = entry_source(&book, id).ok_or(No::NotThere)?;
        let src = source(&book, file).ok_or(No::NotThere)?;
        let line = with_head(src, span.clone(), &line);
        let edit: TextEdit = intent::change(src, span, &line);
        self.write(
            &book,
            vec![(file.to_owned(), apply(src, &[edit]))],
            Some(v["force"] == true),
        )
    }
}

/// What a suggestion is known by in `subs_ignored`, as Ledger X has it.
pub fn ignored_id(payee: &str, account: &str) -> String {
    format!("{payee}|{account}")
}

/// A recurring transaction found, as a subscription to add: only what is spent, from one account.
pub fn from_found(book: &Book, s: &adzuki_plan::Suggestion, w: &Words) -> Option<(Form, Value)> {
    let spent = |a: &str| a.starts_with(&format!("{}:", expenses(book)));
    let [a, b] = s.legs.as_slice() else {
        return None;
    };
    let (to, from) = if spent(&a.0) { (a, b) } else { (b, a) };
    if !spent(&to.0) || spent(&from.0) || to.1.is_sign_negative() || to.2 != from.2 {
        return None;
    }
    let entries = s.at.iter().filter_map(|&i| {
        let was = was(book, &book.ledger.directives[i]);
        Some(serde_json::json!({"id": book.ids[i]?.0.to_string(), "was": was}))
    });
    // as the last one is told: the plan's name may have been made to differ from another's
    let Kind::Transaction { narration, .. } = &book.ledger.directives[*s.at.last()?].kind else {
        return None;
    };
    let name = s.payee.clone().unwrap_or_else(|| narration.to_string());
    let f = Form {
        name: name.clone(),
        amount: to.1.to_fixed(),
        currency: to.2.clone(),
        choices: choices(&subs::word(s.every), w),
        every: subs::word(s.every),
        payee: name,
        account: to.0.clone(),
        funding: from.0.clone(),
        date: book.ledger.directives[*s.at.first()?].date.to_string(),
        varies: s.varies,
        ..Form::default()
    };
    Some((f, entries.collect()))
}

impl Form {
    pub fn new(book: &Book, today: Date, w: &Words) -> Self {
        let set = book.shared();
        let main = book.operating_currencies.first().cloned();
        Self {
            currency: main.unwrap_or_default(),
            every: "monthly".to_owned(),
            choices: choices("monthly", w),
            funding: set.text_of("default_funding").unwrap_or("").to_owned(),
            date: today.to_string(),
            ..Self::default()
        }
    }
}

/// Whether it is a subscription's charge already; a link a deleted one left doesn't count.
fn owned(plans: &Plans, i: usize) -> bool {
    let mut subs = plans.rules.iter().filter_map(|r| r.sub.as_ref());
    subs.any(|s| s.charges.contains(&i))
}

/// The subscriptions a transaction can be made a charge of: those it isn't one of, for what is spent.
pub fn joinable(book: &Book, i: usize) -> Vec<String> {
    let (plans, d) = (plans(book), &book.ledger.directives[i]);
    if owned(&plans, i) || !book.ledger.unread.is_empty() {
        return Vec::new();
    }
    let rules = &plans.rules;
    let subs = rules.iter().filter_map(|r| Some((r, r.sub.as_ref()?)));
    let fits = subs.filter(|(_, s)| subs::paid(d, s, expenses(book)).is_some());
    fits.map(|(r, _)| r.name.clone()).collect()
}
