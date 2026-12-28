"""Check the overview, what it finds worth a look and the payees on random fictional ledgers, by the rules in docs/insight.md.

  uv run insight_diff.py ADZUKI [CASES] [--seed N]

Each case is a ledger seen by the month, by the year and in other periods, as booked and in one currency. The figures are
those of an independent reading, and each category's and payee's page has the same sum as the line that leads to it.
"""

from __future__ import annotations

import argparse
import datetime
import html
import json
import random
import re
import sys
import tempfile
from collections import defaultdict
from concurrent.futures import ProcessPoolExecutor
from decimal import ROUND_HALF_EVEN, Decimal
from pathlib import Path

from beancount import loader
from beancount.core import convert, data, prices
from beancount.core.amount import Amount
from dues_diff import N, Rava

D = Decimal
DAY = datetime.timedelta(days=1)
SPENT = ["Expenses:Food:Lunch", "Expenses:Food", "Expenses:Fun", "Expenses:Home:Rent", "Expenses:Home:Power", "Expenses:Books"]
OWN = ["Assets:Bank", "Liabilities:Card", "Assets:Away"]
EARNED = ["Income:Salary", "Income:Interest", "Income:Funds:Dividends", "Income:Gifts"]
PAYEES = ["Corner Shop", "corner shop", " Corner Shop ", "Corner  Shop", "Ada & Co", "咖啡 (馆)", 'The "Inn"', "a.b", "aXb", "", "It's", "Both\\\" '"]


def ledger(r, today):
    begin = today - DAY * r.choice([25, 200, 500, 900])
    out = ['option "operating_currency" "CNY"', *(['option "operating_currency" "USD"'] if r.random() < 0.4 else []),
           f"{begin} price USD {r.choice(['7', '7.13'])} CNY", f"{today - 40 * DAY} price USD 6.5 CNY", f"{begin} price ACME 9 CNY",
           '2020-01-01 custom "adzuki-report" "claims" Assets:Claims']
    for a in [*SPENT, *OWN, *EARNED, "Assets:Claims", "Assets:Broker", "Equity:Opening"]:
        out.append(f"2020-01-01 open {a}")

    def t(day, payee, note, legs, marks=""):
        lines = "".join(f"\n  {a}  {n} {c}" for a, n, c in legs)
        head = f'"{payee}" "{note}"' if payee else f'"{note}"'
        out.append(f"\n{day} * {head}{marks}{lines}")

    quote = lambda s: s.replace("\\", "\\\\").replace('"', '\\"')
    span = (today - begin).days
    for _ in range(r.randint(20, 120)):
        day = begin + DAY * r.randint(0, span + 3) if r.random() < 0.6 else today - DAY * r.randint(0, 45)
        n, c = D(r.choice([3, 18, 60, 240, 1100, 1999, 2000, 2600])) + r.choice([D(0), D("0.5"), D("0.125"), D("0.33")]), r.choice(["CNY"] * 6 + ["USD"])
        payee, own = quote(r.choice(PAYEES)), r.choice(OWN)
        kind = r.random()
        if kind < 0.6:
            a = r.choice(SPENT)
            again = 2 if r.random() < 0.12 else 1
            marks = r.choice([""] * 6 + [" #transfer", " #fx", " ^sub-old"])
            back = -1 if r.random() < 0.1 else 1
            legs = [(a, back * n, c)] + ([(r.choice(SPENT), 5, c), (own, -back * n - 5, c)] if r.random() < 0.2 else [(own, -back * n, c)])
            for _ in range(again):
                r.shuffle(legs)
                t(day, payee, r.choice(["", "one", "two"]), legs, marks)
        elif kind < 0.75:
            t(day, payee, "in", [(own, n, c), (r.choice(EARNED), -n, c)])
        elif kind < 0.85:
            t(day, payee, "for work", [("Assets:Claims", n, c), (own, -n, c)] if r.random() < 0.6 else [("Assets:Claims", -n, c), (own, n, c)])
        elif kind < 0.92:
            out.append(f'\n{day} * "" "shares"\n  Assets:Broker  3 ACME {{10 CNY}}\n  Assets:Bank  -30 CNY')
        else:
            t(day, payee, "over", [(own, n, c), ("Assets:Bank", -n, c)])
    # a habit, for what is more than usual
    for k in range(r.randint(0, 8)):
        day = month(today, -k).replace(day=min(today.day, r.randint(1, 28)))
        n = r.choice([40, 200, 400]) if k else r.choice([200, 499, 501, 700, 1300])
        t(day, "Corner Shop", f"habit {k}", [("Expenses:Books", n, "CNY"), ("Assets:Bank", -n, "CNY")])
    subs = []
    for k in range(r.randint(0, 4)):
        start, c = today - DAY * r.randint(20, 160), r.choice(["CNY", "CNY", "USD"])
        s = {"name": f"Club {k}", "number": D(r.choice([10, 15])), "currency": c, "since": start, "state": "active", "state_since": start, "varies": r.random() < 0.15}
        meta = f'  account: "Expenses:Fun"\n  funding: "Assets:Bank"\n  link: "sub-{k}"\n' + ("  variable: TRUE\n" if s["varies"] else "")
        out.append(f'\n{start} custom "subscription" "{s["name"]}" "monthly" {s["number"]} {c}\n{meta}')
        day = start
        for _ in range(r.randint(0, 3)):
            day += DAY * r.randint(1, 50)
            if day > today:
                break
            word = r.choice(["paused", "cancelled", "active", "plan"])
            if word == "plan":
                s["number"] = D(r.choice([10, 15, 20]))
                out.append(f'\n{day} custom "subscription" "{s["name"]}" "monthly" {s["number"]} {c}')
                word = "active"
            else:
                out.append(f'\n{day} custom "subscription" "{s["name"]}" "{word}"')
            if word != s["state"]:
                s["state_since"] = day
                if word == "active":
                    s["since"] = day
            s["state"] = word
        subs.append(s)
        for _ in range(r.randint(0, 3)):
            n, pc = s["number"] * r.choice([D(1), D(1), D("1.005"), D("1.04"), D("1.3"), D(-1)]), c
            if c == "USD" and r.random() < 0.6:
                n, pc = n * r.choice([D(7), D("6.5"), D(9)]), "CNY"
            day = today - DAY * r.randint(0, 60)
            top = "\n  topup: TRUE" if r.random() < 0.1 else ""
            out.append(f'\n{day} * "{s["name"]}" "club" ^sub-{k}{top}\n  Expenses:Fun  {n} {pc}\n  Assets:Bank  {-n} {pc}')
    return "\n".join(out) + "\n", subs


def month(d, by):
    m = d.year * 12 + d.month - 1 + by
    return datetime.date(m // 12, m % 12 + 1, 1)


def under(a, root):
    return a == root or a.startswith(root + ":")


class Reading:
    def __init__(self, path, out, today):
        self.entries, errors, _ = loader.load_file(str(path))
        assert not errors, errors[:2]
        self.txns = [e for e in self.entries if isinstance(e, data.Transaction)]
        self.prices, self.out, self.today = prices.build_price_map(self.entries), out, today

    def sum(self, postings, day, to):
        s = defaultdict(D)
        for p in postings:
            a = convert.get_cost(p) if to is None else convert.convert_position(p, to, self.prices, day)
            s[a.currency] += a.number
        return {c: n for c, n in s.items() if n}

    def of(self, root, begin, end, to, day=None, own=lambda t: True):
        at = (p for t in self.txns if begin <= t.date < end and own(t) for p in t.postings if under(p.account, root))
        return self.sum(at, day or end - DAY, to)

    def worth(self, end, to):
        mine = lambda a: (under(a, "Assets") or under(a, "Liabilities")) and not any(under(a, x) for x in self.out)
        return self.sum((p for t in self.txns if t.date < end for p in t.postings if mine(p.account)), end - DAY, to)

    def cny(self, a, day):
        got = convert.convert_amount(a, "CNY", self.prices, day)
        return got.number if got.currency == "CNY" else D(0)

    def rate(self, c, to, day):
        return prices.get_price(self.prices, (c, to), day)[1]

    def spent(self, t):
        mine = [p.units for p in t.postings if under(p.account, "Expenses")]
        return sum((self.cny(u, t.date) for u in mine), D(0)) if mine else None


def text(n):
    n = n.quantize(D("1e-10"), ROUND_HALF_EVEN)
    whole, _, part = f"{n:f}".partition(".")
    return f"{whole}.{part.rstrip('0'):0<2}"


def like(t):
    legs = sorted(f"{p.account} {text(p.units.number)} {p.units.currency}" for p in t.postings)
    return f"{t.date}|{t.payee or ''}|{t.narration}|{';'.join(legs)}"


def notices(b, subs, large):
    today, since, out = b.today, b.today - 30 * DAY, {}
    seen = defaultdict(int)
    for t in b.txns:
        if not since <= t.date <= today:
            continue
        if not {"transfer", "fx"} & t.tags:
            seen[like(t)] += 1
        n = b.spent(t)
        if large and n is not None and n >= large:
            out["large|" + like(t)] = n
    for k, n in seen.items():
        if n > 1:
            out["dup|" + k] = None
    if large is not None:
        first = month(today, 0)
        groups = defaultdict(lambda: [D(0)] * 7)
        for t in b.txns:
            k = (first.year - t.date.year) * 12 + first.month - t.date.month
            if t.date <= today and 0 <= k <= 6:
                for p in t.postings:
                    if p.account.startswith("Expenses:"):
                        groups[":".join(p.account.split(":")[:2])][k] += b.cny(p.units, t.date)
        for g, (now, *before) in groups.items():
            mean = sum(before) / 6
            if sum(n > D("0.005") for n in before) >= 3 and now > mean * D("1.5") and now - mean >= 300:
                out[f"cat|{today:%Y-%m}|{g}"] = now
    for k, s in enumerate(subs):
        own, first = [], True
        for t in b.txns:
            if f"sub-{k}" not in t.links:
                continue
            p = next(p for p in t.postings if p.account == "Expenses:Fun")
            top = t.meta.get("topup") and p.units.number > 0 and not first
            if p.units.number > 0 and not top:
                own.append((t, p.units))
                first = False
        if s["state"] == "active":
            if not own:
                continue
            t, u = own[-1]
            same = u.currency == s["currency"]
            paid = u if same else convert.convert_amount(u, s["currency"], b.prices, t.date)
            if paid.currency != s["currency"]:
                continue
            off = abs(paid.number - s["number"])
            if s["varies"] or t.date < s["since"] or off <= max(D("0.01"), s["number"] * D("0.01" if same else "0.05")):
                continue
            kind = "priceChanged"
        else:
            late = [x for x in own if x[0].date > s["state_since"]]
            if not late:
                continue
            (t, u), kind = late[-1], "chargedWhileInactive"
        if since <= t.date <= today:
            out[f"sub|{s['name']}|{kind}|{t.date}"] = u.number
    return out


def rows(page, kind):
    out = {}
    for c, body in re.findall(rf'data-ranked="{kind}" data-currency="(\w+)"[^>]*>(.*?)</table>', page, re.S):
        for name, row in re.findall(r'<tr data-(?:category|payee)="([^"]*)">(.*?)</tr>', body, re.S):
            link = re.search(r'href="([^"]*)"', row)
            *parts, (n, _) = re.findall(N, row)  # the amounts in other currencies stand under the name
            out[c, html.unescape(name)] = (D(n), html.unescape(link[1]) if link else None, {x: D(m) for m, x in parts})
    return out


def stats(page):
    out = {}
    for key, body in re.findall(r'<div data-stat="(\w+)">(.*?)</div>', page, re.S):
        now, _, then = body.partition("<small>")
        now, _, parts = now.partition('<small class="parts">')
        out[key] = [{c: D(n) for n, c in re.findall(N, x)} for x in (now, then, parts)]
    return out


def near(a, b):
    return abs(a - b) < D("1e-15") * max(1, abs(b))


def check(b, page, begin, end, to):
    year = begin.month == begin.day == 1 and end == begin.replace(year=begin.year + 1)
    a_month = begin.day == 1 and end == month(begin, 1)
    going = begin <= b.today < end
    s = stats(page)
    # one amount in the first currency of all there is a price for, those it is made of under it, and each other by itself
    first = next(iter(s["expenses"][0]))
    # Derive currencies from the ledger so a missing currency on the page fails the check.
    used = {first} | {p.units.currency for t in b.txns for p in t.postings}
    used.update(p.cost.currency for t in b.txns for p in t.postings if p.cost)
    rate = {c: D(1) if c == first else b.rate(c, first, end - DAY) for c in used}

    def value(sums, c):
        if c != first:
            return sums.get(c, D(0))
        return sum((sums.get(x, D(0)) * r for x, r in rate.items() if r is not None), D(0))

    def figure(got, sums, sign=1):
        sums = {c: sign * n for c, n in sums.items() if c in used}
        want = {c: value(sums, c) for c in used if c == first or rate[c] is None and sums.get(c)}
        return got.keys() == want.keys() and all(near(got[c], n) for c, n in want.items())

    def made_of(got, sums, sign=1):
        return got == {c: sign * n for c, n in sums.items() if n and c in used and c != first and rate[c] is not None}

    now = {r: b.of(r, begin, end, to) for r in ("Expenses", "Income")}
    now["net"] = b.sum((p for t in b.txns if begin <= t.date < end for p in t.postings if under(p.account, "Expenses") or under(p.account, "Income")), end - DAY, to)
    for key, root in (("expenses", "Expenses"), ("income", "Income"), ("net", "net")):
        sign = 1 if key == "expenses" else -1
        if first != "CNY" or not figure(s[key][0], now[root], sign) or not made_of(s[key][2], now[root], sign):
            return f"{key} {s[key][0]} for {now[root]}"
    if not figure(s["worth"][0], b.worth(end, to)) or not made_of(s["worth"][2], b.worth(end, to)):
        return f"worth {s['worth'][0]} for {b.worth(end, to)}"
    if (year or a_month) and s["expenses"][1]:
        if year:
            old = begin.replace(year=begin.year - 1)
            stop = begin
            if going:
                feb = (b.today.month, b.today.day) == (2, 29)
                stop = (datetime.date(b.today.year - 1, 2, 28) if feb else b.today.replace(year=b.today.year - 1)) + DAY
        else:
            old, stop = month(begin, -1), begin
        till = b.today + DAY if year and going else end
        for key, root, sign in (("expenses", "Expenses", 1), ("income", "Income", -1)):
            x, y = b.of(root, begin, till, to), b.of(root, old, stop, to)
            want = {c: x.get(c, D(0)) - y.get(c, D(0)) for c in {*x, *y}}
            if not figure(s[key][1], want, sign):
                return f"change of {key} {s[key][1]} for {want}"
        if a_month:
            x, y = b.worth(end, to), b.worth(begin, to)
            if not figure(s["worth"][1], {c: x.get(c, D(0)) - y.get(c, D(0)) for c in {*x, *y}}):
                return "change of worth"
    # Each bar is valued at that month's own closing prices.
    def bar(root, m):
        end = month(m, 1)
        sums = defaultdict(D)
        for c, n in b.of(root, m, end, to).items():
            r = D(1) if c == first else b.rate(c, first, end - DAY)
            if r is None:
                sums[c] += n
            else:
                sums[first] += n * r
        return sums

    last = month(end - DAY, 0)
    want = [begin.replace(month=k + 1) for k in range(12)] if year else [month(last, k - 11) for k in range(12)]
    for c, table in re.findall(r'data-kind="flow" data-currency="(\w+)".*?<tbody>(.*?)</tbody>', page, re.S):
        got = {m: [D(n) for n in re.findall(r'data-n="([^"]*)"', row)] for m, row in re.findall(r'<tr data-point="([^"]*)">(.*?)</tr>', table, re.S)}
        for m in want:
            i, e = (bar(root, m)[c] for root in ("Income", "Expenses"))
            g = got.pop(f"{m:%Y-%m}", [D(0)] * 3)
            if not all(near(x, y) for x, y in zip(map(abs, g), map(abs, (i, e, i + e)))):
                return f"bars of {m} in {c}: {g} for {i} {e}"
        if any(any(v) for v in got.values()):
            return f"bars of other months {sorted(got)}"
    # one ranking in the first currency of all there is a price for, one for each other
    cats = rows(page, "categories")
    ranked = [first, *(c for c in used if rate[c] is None)]
    if {c for c, _ in cats} - set(ranked):
        return f"categories in {sorted({c for c, _ in cats})}, not {ranked}"
    for c in ranked:
        for a in {":".join(x.split(":")[:2]) for x in SPENT}:
            n = b.sum((p for t in b.txns if begin <= t.date < end for p in t.postings if under(p.account, a)), end - DAY, to)
            parts = {x: m for x, m in n.items() if c == first and x != first and rate.get(x) is not None}
            if (c, a) in cats and cats[c, a][2] != parts:
                return f"{a} has {cats[c, a][2]} for {parts}"
            n = value(n, c)
            if not near(cats.get((c, a), (D(0),))[0], n):
                return f"{a} {cats.get((c, a))} for {n}"
    who = defaultdict(list)
    for t in b.txns:
        if begin <= t.date < end and t.payee and t.payee.strip():
            who[t.payee.strip()].append(t)
    top = rows(page, "payees")
    for c in ranked:
        sums = {p: value(b.sum((x for t in ts for x in t.postings if under(x.account, "Expenses")), end - DAY, to), c) for p, ts in who.items()}
        best = sorted((n for n in sums.values() if n > 0), reverse=True)[:8]
        mine = {p: n for (x, p), (n, *_) in top.items() if x == c}
        if sorted(mine.values(), reverse=True) != best and not all(near(x, y) for x, y in zip(sorted(mine.values(), reverse=True), best)) or len(mine) != len(best):
            return f"payees {mine} for {best}"
        if not all(near(n, sums[p]) for p, n in mine.items()):
            return f"payees {mine}"
    if year:
        facts = {html.unescape(k): re.findall(N, v) for k, v in re.findall(r'data-fact="([^"]*)">(.*?)</div>', page, re.S)}
        months = [(bar("Expenses", m)[first], m) for m in want]
        used = [x for x in months if x[0] > 0]
        for name, f in (("Dearest month", max), ("Cheapest month", min)):
            if used and D(facts[name][0][0]) != f(n for n, _ in used):
                return f"{name} {facts[name]}"
        gone = b.today.month if going else 12
        if used and sum(n for n, _ in months) and abs(D(facts["Spent a month"][0][0]) - sum(n for n, _ in months) / gone) > D("1e-9"):
            return f"a month {facts['Spent a month']}"
        subs = b.of("Expenses", begin, end, to, own=lambda t: any(x.startswith("sub-") for x in t.links))
        inv = b.sum((p for t in b.txns if begin <= t.date < end for p in t.postings if p.account in EARNED[1:3]), end - DAY, to)
        legs = [p for t in b.txns if begin <= t.date < end for p in t.postings if p.account == "Assets:Claims"]
        both = [b.sum((p for p in legs if (p.units.number < 0) == back), end - DAY, to) for back in (False, True)]
        for name, w in (("Subscriptions", subs), ("Investment income", {c: -n for c, n in inv.items()})):
            if {c: D(n) for n, c in facts.get(name, [])} != w:
                return f"{name} {facts.get(name)} for {w}"
        if sorted((c, D(n)) for n, c in facts.get("Advanced and paid back", [])) != sorted([*both[0].items(), *((c, -n) for c, n in both[1].items())]):
            return f"claims {facts.get('Advanced and paid back')} for {both}"
        each = [value(b.sum((p for p in t.postings if under(p.account, "Expenses")), end - DAY, to), first) for t in b.txns if begin <= t.date < end]
        got = [D(re.search(N, x)[1]) for x in re.findall(r'data-large="[^"]*">(.*?)</a>', page, re.S)]
        want = sorted((n for n in each if n > 0), reverse=True)[:5]
        if len(got) != len(want) or not all(near(x, y) for x, y in zip(got, want)):
            return f"largest {got}"
    return ""


def case(job):
    adzuki, seed = job
    r = random.Random(seed)
    today = r.choice([datetime.date(2024, 2, 29), datetime.date(2026, 1, 3), datetime.date(2025, 1, 1) + DAY * r.randint(0, 700)])
    wrong, found = [], 0
    with tempfile.TemporaryDirectory() as tmp:
        main = Path(tmp) / "main.beancount"
        source, subs = ledger(r, today)
        main.write_text(source, encoding="utf-8")
        out = ["Assets:Away"] if r.random() < 0.5 else []
        large = r.choice([D(2000), D(2000), D(600), D(0), None])
        if large is not None:
            (Path(tmp) / "ledger-x.json").write_text(json.dumps({"networth_exclude": out} | ({} if large == 2000 else {"large_expense": int(large)})))
        else:
            out = []
        b = Reading(main, out, today)
        rava = Rava(adzuki, main, today)
        bad = lambda what: wrong.append(f"seed {seed} on {today}: {what}")
        try:
            first = month(today, 0)
            y = today.replace(month=1, day=1)
            periods = [("", first, month(today, 1)), (str(today.year), y, y.replace(year=y.year + 1)), (str(today.year - 1), y.replace(year=y.year - 1), y),
                       (f"{month(today, -1):%Y-%m}", month(today, -1), first), (f"{today - 50 * DAY} - {today}", today - 50 * DAY, today + DAY)]
            for time, begin, end in periods:
                for to in (None, "CNY"):
                    at = f"time={time.replace(' ', '+')}" + ("&conversion=CNY" if to else "")
                    page = rava.get(f"/overview/?{at}")
                    if e := check(b, page, begin, end, to):
                        bad(f"{at}: {e}")
                        continue
                    found += 1
                    # each line's own page has the same sum
                    lines = [x for x in rows(page, "categories").items() if x[1][1]]
                    for (c, name), (n, to_page, parts) in r.sample(lines, min(2, len(lines))):
                        said = re.findall(N, rava.get(to_page))  # that page keeps the currencies apart
                        if any((str(m), x) not in said for x, m in (parts or {c: n}).items()):
                            bad(f"{at}: {name}'s page doesn't say {n} {c}")
                    for (c, name), (n, to_page, parts) in r.sample(sorted(rows(page, "payees").items()), min(2, len(rows(page, "payees")))):
                        if to_page is None:
                            if not ('"' in name and "'" in name):
                                bad(f"{at}: no page for {name}")
                            continue
                        who = rava.get(to_page.replace(" ", "%20"))
                        own = [t for t in b.txns if (t.payee or "").strip() == name and begin <= t.date < end]
                        listed = set(re.findall(r'/entry/([^/"?]+)', who))
                        if len(listed) != len({like(t) + str(t.meta["lineno"]) for t in own}):
                            bad(f"{at}: {name}: {len(listed)} listed for {len(own)}")
            page = rava.get("/payees/?time=" + str(today.year))
            got = {html.unescape(k): v for k, v in re.findall(r'<tr data-name="([^"]*)">(.*?)</tr>', page, re.S)}
            for name in {t.payee.strip() for t in b.txns if t.date.year == today.year and t.payee and t.payee.strip()} | set(got):
                own = [t for t in b.txns if t.date.year == today.year and (t.payee or "").strip() == name]
                cells = re.findall(r"<td[^>]*>(.*?)</td>", got.get(name, ""), re.S)
                want = [b.sum((p for t in own for p in t.postings if under(p.account, root)), y.replace(year=y.year + 1) - DAY, None) for root in ("Expenses", "Income")]
                have = [{c: D(n) for n, c in re.findall(N, x)} for x in cells[:2]]
                if not cells or have != [want[0], {c: -n for c, n in want[1].items()}] or cells[3] != str(own[-1].date) or f">{len(own)}<" not in cells[2]:
                    bad(f"payee {name}: {cells} for {want}")
            page = rava.get("/overview/")
            got = {html.unescape(i): re.search(N, x) for i, x in re.findall(r'data-notice="([^"]*)">(.*?)</div>', page, re.S)}
            want = notices(b, subs, large)
            if set(got) != set(want):
                bad(f"worth a look: only here {set(got) - set(want)}, missing {set(want) - set(got)}")
            for k in set(got) & set(want):
                if want[k] is not None and not near(D(got[k][1]), want[k]):
                    bad(f"{k}: {got[k][1]} for {want[k]}")
            found += len(want)
        finally:
            rava.close()
    return wrong, found


def main():
    p = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    p.add_argument("adzuki", type=Path)
    p.add_argument("cases", type=int, nargs="?", default=60)
    p.add_argument("--seed", type=int, default=0)
    a = p.parse_args()
    with ProcessPoolExecutor(6) as pool:
        all = list(pool.map(case, [(str(a.adzuki.resolve()), a.seed + i) for i in range(a.cases)]))
    wrong = [w for ws, _ in all for w in ws]
    print(f"{a.cases} ledgers, {sum(n for _, n in all)} periods and notices as wanted, {len(wrong)} wrong")
    print("\n".join(w[:700] for w in wrong[:12]))
    sys.exit(bool(wrong))


if __name__ == "__main__":
    main()
