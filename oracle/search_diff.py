"""Check the journal's search and its calendar on random fictional ledgers, by the rules in docs/search.md.

  uv run search_diff.py ADZUKI [CASES] [--seed N]

Each case is a ledger and forty searches, some of them nonsense. The transactions listed are those an independent reading
finds, the export has the same ones, and the calendar's days and sums are of them.
"""

from __future__ import annotations

import argparse
import calendar
import datetime
import random
import re
import sys
import tempfile
from collections import defaultdict
from concurrent.futures import ProcessPoolExecutor
from decimal import Decimal
from pathlib import Path
from urllib.parse import quote

from beancount import loader
from beancount.core import data
from dues_diff import N, Rava

D = Decimal
DAY = datetime.timedelta(days=1)
ACCOUNTS = {"Assets:Bank:Main": "旧 银行", "Assets:Wallet": None, "Assets:Lent": None, "Liabilities:Card": "Blue Card", "Expenses:Food:Lunch": None,
            "Expenses:Transport": None, "Expenses:Food": None, "Income:Salary": None, "Equity:Opening": None}
CHINESE = {"Food": "餐饮", "Lunch": "午餐", "Transport": "交通", "Bank": "银行", "Wallet": "钱包", "Salary": "工资"}
PAYEES = ["Corner Shop", "咖啡 馆", "Metro", "Ada & Co", "", "午饭 2026"]
NOTES = ["lunch", "Two words", "车票", "15 cups", "a|b", ""]
TAGS = ["trip-north", "work", "refund", "出差"]
FIELDS = {"account": ["account:", "acct:", "科目:", "账户:", "Account:", "账户："], "payee": ["payee:", "收付款方:", "商户:", "商户："],
          "note": ["note:", "narration:", "摘要:", "备注:"], "person": ["person:", "对方:"]}


def ledger(r, today):
    out = ['option "operating_currency" "CNY"', f"{today - 500 * DAY} price USD  7 CNY"]
    for a, n in ACCOUNTS.items():
        out.append(f"2020-01-01 open {a}" + (f'\n  name: "{n}"' if n else ""))
    for i in range(r.randint(5, 45)):
        day = today + DAY * (20 - int(r.random() ** 2 * 460))
        marks = "".join(f" #{t}" for t in r.sample(TAGS, r.choice([0, 0, 1, 2]))) + r.choice(["", "", " ^claim-1", " ^ride"])
        n, c = D(r.choice([5, 15, 20, 35, 100, 2026, 2500])) + r.choice([D(0), D(0), D("0.50"), D("0.004"), D("0.01")]), r.choice(["CNY", "CNY", "CNY", "USD", "PTS"])
        a, b = r.sample(sorted(ACCOUNTS), 2)
        out.append(f'\n{day} {r.choice("***!")} "{r.choice(PAYEES)}" "{r.choice(NOTES)}"{marks}\n  uid: "u{i}u"\n  {a}  {n * r.choice([1, 1, -1])} {c}')
        if r.random() < 0.3:
            out.append(f"  {r.choice(sorted(ACCOUNTS))}  {r.randint(1, 60)} {c}" + r.choice(["", '\n    person: "Ada Lee"']))
        out.append(f"  {b}")
    out.append(f'{today} note Assets:Wallet "lunch"')
    return "\n".join(out) + "\n"


def month_end(d):
    return d.replace(day=calendar.monthrange(d.year, d.month)[1])


def back(d, n):
    m = d.year * 12 + d.month - 1 - n
    return datetime.date(m // 12, m % 12 + 1, 1)


def dates(w, today):
    first = today.replace(day=1)
    monday = today - today.weekday() * DAY
    fixed = {("今天", "today"): (today, today), ("昨天", "yesterday"): (today - DAY, today - DAY), ("本周", "this-week"): (monday, monday + 6 * DAY),
             ("上周", "last-week"): (monday - 7 * DAY, monday - DAY), ("本月", "this-month"): (first, month_end(first)),
             ("上月", "last-month"): (back(first, 1), first - DAY), ("今年", "this-year"): (datetime.date(today.year, 1, 1), datetime.date(today.year, 12, 31)),
             ("去年", "last-year"): (datetime.date(today.year - 1, 1, 1), datetime.date(today.year - 1, 12, 31))}
    for names, span in fixed.items():
        if w in names:
            return span
    try:
        if m := re.fullmatch(r"近([0-9]{1,4})(天|日|个月|月)", w):
            n = int(m[1])
            return None if n == 0 else (today - (n - 1) * DAY if m[2] in "天日" else back(first, n - 1), today)
        if m := re.fullmatch(r"([0-9]{4})", w):
            y = int(w)
            return (datetime.date(y, 1, 1), datetime.date(y, 12, 31)) if 1900 <= y <= 2100 else None
        if m := re.fullmatch(r"([0-9]{4})-[qQ]([1-4])", w):
            a = datetime.date(int(m[1]), int(m[2]) * 3 - 2, 1)
            return a, month_end(a.replace(month=a.month + 2))
        if m := re.fullmatch(r"([0-9]{4})-([0-9]{2})", w):
            a = datetime.date(int(m[1]), int(m[2]), 1)
            return a, month_end(a)
        if re.fullmatch(r"[0-9]{4}-[0-9]{2}-[0-9]{2}", w):
            a = datetime.date.fromisoformat(w)
            return a, a
    except (ValueError, OverflowError):
        pass
    return None


def split(text):
    out, w, end = [], "", None
    for c in text:
        if end:
            if c == end:
                end = None
            else:
                w += c
        elif c in "\"“「" and (w in ("", "-") or w[-1] in ":："):
            end = {'"': '"', "“": "”", "「": "」"}[c]
        elif c.isspace():
            out, w = out + [w], ""
        else:
            w += c
    return [w for w in out + [w] if w]


def sizes(t):
    return [abs(p.units.number) for p in t.postings]


def says(field, text, t):
    text = text.lower()

    def account():
        for p in t.postings:
            names = [p.account, ACCOUNTS[p.account] or "", *(CHINESE.get(x, "") for x in p.account.split(":")[1:])]
            if any(text in n.lower() for n in names):
                return True
        return False

    people = [(p.meta or {}).get("person", "") for p in t.postings]
    person = any(text in x.lower() for x in people if x)
    match field:
        case "account":
            return account()
        case "payee":
            return text in (t.payee or "").lower()
        case "note":
            return text in t.narration.lower()
        case "person":
            return person
    return text in f"{t.payee or ''} {t.narration}".lower() or account() or person


def head(w):
    if w[:1] in ("#", "^"):
        return w[0]
    if w.startswith("tag:"):
        return "tag:"
    return next((n for names in FIELDS.values() for n in names if "：" not in n and w.lower().startswith(n.lower())), "")


def one(w, today):
    """A test of a transaction, or None for a word that says nothing."""
    w = w.replace("：", ":").replace("｜", "|")
    if "|" in w:
        parts = [p for p in w.split("|") if p]
        if not parts:
            return None
        lead = head(parts[0])
        parts = parts[:1] + [p if p[0] in "#^" or ":" in p else lead + p for p in parts[1:]]
        tests = [f for f in (one(p, today) for p in parts) if f]
        return (lambda t: any(f(t) for f in tests)) if tests else None
    number = re.fullmatch(r"[0-9]+(\.[0-9]+)?", w)
    span = dates(w, today)
    if span and not number:
        return lambda t: span[0] <= t.date <= span[1]
    if w in ("-", "~", ".."):
        return None
    if w == "!":
        return lambda t: t.flag == "!"
    if w[0] in "#^" or w.startswith("tag:"):
        x = w[4:] if w.startswith("tag:") else w[1:]
        return (lambda t: any(x in y for y in (t.links if w[0] == "^" else t.tags))) if x else None
    if h := head(w):
        x, field = w[len(h) :], next(f for f, names in FIELDS.items() if h in names)
        return (lambda t: says(field, x, t)) if x else None
    for sep in ("~", ".."):
        a, found, b = w.partition(sep)
        if found and (x := dates(a, today)) and (y := dates(b, today)):
            return lambda t: min(x[0], y[0]) <= t.date <= max(x[1], y[1])
        if found and all(re.fullmatch(r"[0-9]+(\.[0-9]+)?", s) for s in (a, b)):
            lo, hi = sorted((D(a), D(b)))
            return lambda t: any(lo - D("0.005") <= n <= hi + D("0.005") for n in sizes(t))
    if m := re.fullmatch(r"([<>])([0-9]+(?:\.[0-9]+)?)", w):
        n = D(m[2])
        return (lambda t: any(x > n for x in sizes(t))) if m[1] == ">" else (lambda t: all(x < n for x in sizes(t)))
    if number:
        return lambda t: any(abs(x - D(w)) < D("0.005") for x in sizes(t)) or w in str(t.date)
    return lambda t: says(None, w, t)


def reading(text, today):
    words, tests, i = split(text), [], 0
    day = lambda w: dates(w, today) if not re.fullmatch(r"[0-9]+(\.[0-9]+)?", w) else None
    while i < len(words):
        w, rest = words[i], words[i + 1 :]
        a = dates(w, today) if rest[:1] in (["-"], ["~"]) else day(w)
        b, used = None, 0
        if a and rest and rest[0] in ("-", "~", "..") and len(rest) > 1:
            b, used = dates(rest[1], today), 2
        if a and not b and day(w) and rest:
            b, used = day(rest[0]), 1
        if a and b:
            lo, hi = min(a[0], b[0]), max(a[1], b[1])
            tests.append(lambda t, lo=lo, hi=hi: lo <= t.date <= hi)
            i += 1 + used
            continue
        i += 1
        if len(w) > 1 and w[0] == "-" and w[1] not in "0123456789":
            if f := one(w[1:], today):
                tests.append(lambda t, f=f: not f(t))
        elif f := one(w, today):
            tests.append(f)
    return lambda t: all(f(t) for f in tests)


def word(r, today):
    d = today - DAY * r.randint(0, 400)
    date = lambda: r.choice([f"{d:%Y-%m}", str(d), f"{d.year}-Q{r.randint(1, 5)}", "本月", "last-month", "近3月", "近40天", "this-week", "上周", "去年", "2026-02-30", "近0天"])
    text = lambda: r.choice(["lunch", "Shop", "food", "餐饮", "旧", "blue", "ada", "工", "馆", "15", "车票", '"two words"', "「咖啡 馆」", "“Corner Shop”"])
    number = lambda: r.choice(["5", "15", "20", "35.5", "2026", "100", "0"])
    kinds = [text, date, number, lambda: r.choice("<>") + number(), lambda: number() + r.choice(["~", ".."]) + number(), lambda: "!",
             lambda: r.choice("#^") + r.choice(["trip", "work", "出", "claim", "ride", ""]), lambda: "tag:" + r.choice(["trip", ""]),
             lambda: r.choice(FIELDS[r.choice(sorted(FIELDS))]) + r.choice([text(), ""]), lambda: date() + r.choice(["~", "..", " - ", " ~ ", " .. ", " ", "|"]) + date(),
             lambda: "2026 - 2026", lambda: r.choice(["-", "~", "..", "|", "-5", "a|b", ">", "#", '"', "2026 - lunch"]),
             lambda: r.choice(["#", "^", "tag:", "account:", "商户:", ""]) + "trip" + r.choice("|｜") + r.choice(["work", "#work", "food", "payee:metro", "", "ride"])]
    w = r.choice(kinds)()
    return "-" + w if r.random() < 0.15 else w


def case(job):
    adzuki, seed = job
    r = random.Random(seed)
    today = datetime.date(2026, 1, 1) + DAY * r.randint(0, 400)
    wrong, found = [], 0
    with tempfile.TemporaryDirectory() as tmp:
        main = Path(tmp) / "main.beancount"
        main.write_text(ledger(r, today), encoding="utf-8")
        entries, _, _ = loader.load_file(str(main))
        own = [e for e in entries if isinstance(e, data.Transaction)]
        rava = Rava(adzuki, main, today)
        try:
            for _ in range(40):
                text = r.choice([" ", "  ", "\u3000"]).join(word(r, today) for _ in range(r.choice([1, 1, 1, 2, 2, 3])))
                keeps = reading(text, today)
                want = [t for t in own if keeps(t)]
                ids = sorted(t.meta["uid"] for t in want)
                at = f"/journal/?search={quote(text)}"
                uids = lambda s: sorted(set(re.findall(r"\bu[0-9]+u\b", s)))
                page = rava.get(at)
                if uids(page) != ids:
                    wrong.append(f"seed {seed}: {text!r}: {uids(page)} for {ids}")
                    continue
                found += bool(ids)
                if r.random() < 0.2 and uids(rava.get(at.replace("/?", "/journal.beancount?"))) != ids:
                    wrong.append(f"seed {seed}: {text!r}: the export has others")
                if r.random() < 0.4:
                    month = f"{(r.choice(want).date if want else today):%Y-%m}"
                    if e := check_month(rava.get(f"{at}&month={month}"), want, month):
                        wrong.append(f"seed {seed}: {text!r} in {month}: {e}")
        finally:
            rava.close()
    return wrong, found


def check_month(page, want, month):
    sums, days = [defaultdict(D), defaultdict(D)], defaultdict(lambda: [0, 0])
    for t in want:
        if f"{t.date:%Y-%m}" != month:
            continue
        days[str(t.date)]
        for i, root, sign in ((0, "Expenses", 1), (1, "Income", -1)):
            mine = [p.units for p in t.postings if p.account.startswith(root + ":")]
            if not mine:
                continue
            for u in mine:
                n, c = (u.number * 7, "CNY") if u.currency == "USD" else (u.number, u.currency)
                sums[i][c] += n * sign
            break
    shown = page[page.index('class="month"') :]
    got = re.findall(r"<dd>(.*?)</dd>", shown, re.S)[:2]
    for text, s in zip(got, sums):
        said = {c: D(n) for n, c in re.findall(N, text)}
        if said != {c: n for c, n in s.items() if n}:
            return f"{said} for {dict(s)}"
    linked = set(re.findall(r'aria-label="([0-9]{4}-[0-9]{2}-[0-9]{2}) ', shown))
    return "" if linked == set(days) else f"days {sorted(linked)} for {sorted(days)}"


def main():
    p = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    p.add_argument("adzuki", type=Path)
    p.add_argument("cases", type=int, nargs="?", default=100)
    p.add_argument("--seed", type=int, default=0)
    a = p.parse_args()
    with ProcessPoolExecutor(6) as pool:
        all = list(pool.map(case, [(str(a.adzuki.resolve()), a.seed + i) for i in range(a.cases)]))
    wrong = [w for ws, _ in all for w in ws]
    print(f"{a.cases} ledgers, {40 * a.cases} searches, {sum(n for _, n in all)} of them finding something, {len(wrong)} wrong")
    print("\n".join(wrong[:15]))
    sys.exit(bool(wrong))


if __name__ == "__main__":
    main()
