"""Check Rava's claims and people pages, and what they write, on random fictional ledgers.

  uv run dues_diff.py ADZUKI [CASES] [--seed N]

For each: the sums the pages show equal an independent reading of the ledger as Beancount loads it; then advances are
put on claims and taken off, claims paid in full, short, over and in part, categories and vouchers filled in, money
lent, collected, borrowed and repaid. After each Beancount finds no error, only what was asked changed, and the pages
agree again. Petty cash is given back, and an
employer's differences settled. Something not as the page had it: nothing is written.
"""

from __future__ import annotations

import argparse
import csv
import datetime
import html
import io
import json
import random
import re
import subprocess
import sys
import tempfile
import urllib.error
import urllib.parse
import urllib.request
from collections import defaultdict
from concurrent.futures import ProcessPoolExecutor
from decimal import Decimal
from pathlib import Path

import openpyxl
from beancount import loader
from beancount.core import data

D = Decimal
DAY = datetime.timedelta(days=1)
CLAIMS, PERSONAL, LOANS = "Assets:Owed:Work", "Assets:Owed:People", "Liabilities:Borrowed"
EMPLOYER = "Assets:Owed:Pay"
MONEY = ["Assets:Bank", "Assets:Cash", "Liabilities:Card"]
SPENT = ["Expenses:Food", "Expenses:Travel"]
PEOPLE = ["五姨", "Wang Wu", "Bo", 'Q "Q"']
HEAD = f"""2020-01-01 open Assets:Bank
2020-01-01 open Assets:Cash
2020-01-01 open Liabilities:Card
2020-01-01 open Expenses:Food
2020-01-01 open Expenses:Travel
2020-01-01 open Income:Difference
2020-01-01 open Income:Salary:Base
2020-01-01 open {CLAIMS}
2020-01-01 open {PERSONAL}
2020-01-01 open {EMPLOYER}
2020-01-01 open {PERSONAL}:Old
  name: "老张"
2020-01-01 open {LOANS}:Bo
2020-01-01 open {LOANS}:LiSi
  name: "李四"
2020-01-01 custom "adzuki-report" "claims" {CLAIMS}
2020-01-01 custom "adzuki-report" "claims-difference" Income:Difference
2020-01-01 custom "adzuki-report" "people" {PERSONAL}
2020-01-01 custom "adzuki-report" "loans" {LOANS}
2020-01-01 custom "adzuki-report" "employer" {EMPLOYER}
option "operating_currency" "USD"
"""


def s(text: str) -> str:
    return '"' + text.replace('"', '\\"') + '"'


def make(rng: random.Random, today: datetime.date) -> tuple[str, list[str]]:
    out = []
    money = lambda: D(rng.randrange(100, 50000)) / 100
    links = [f"reimburse-{i}" for i in range(3)] + ["float-1", "salary-1"]
    of = {x: rng.choice(["USD", "USD", "EUR"]) for x in links}
    for _ in range(rng.randrange(5, 40)):
        day, r, link = today - DAY * rng.randrange(400), rng.random(), rng.choice(links)
        on = rng.random() < 0.6
        cur, n = of[link] if on else rng.choice(["USD", "USD", "EUR"]), money()
        payee, mark = rng.choice(["Rail", "Café", "Hotel", "=1+1"]), f" ^{link}" if on else ""
        if r < 0.45:
            meta = f'\n    category: "{rng.choice(SPENT)}"' if rng.random() < 0.3 else ""
            meta += '\n    voucher: "发票"' if rng.random() < 0.3 else ""
            two = f"\n  {CLAIMS}  1.00 {cur}" if rng.random() < 0.1 else ""
            tail = " ; kept" if rng.random() < 0.2 else ""
            out.append(f'{day} * "{payee}" "trip"{mark}{tail}\n  {CLAIMS}  {n} {cur}{meta}{two}\n  {rng.choice(MONEY)}')
        elif r < 0.5:
            out.append(f'{day} * "{payee}" "back" #refund{mark}\n  {CLAIMS}  -{n / 10:.2f} {cur}\n  Assets:Bank')
        elif r < 0.6:
            out.append(f'{day} * "Company" "paid" #reimbursement{mark}\n  {CLAIMS}  -{n} {cur}\n  Assets:Bank  {n} {cur}')
        elif r < 0.75:
            who = rng.choice([*PEOPLE, None])
            person = f"\n    person: {s(who)}" if who else ""
            account = rng.choice([PERSONAL] * 3 + [f"{PERSONAL}:Old"])
            out.append(f'{day} * "x" "y"\n  {account}  {rng.choice(["", "-"])}{n} {cur}{person}\n  {rng.choice(MONEY)}')
        elif r < 0.85:
            out.append(f'{day} * "x" "y"\n  {LOANS}:{rng.choice(["Bo", "LiSi"])}  {rng.choice(["", "-"])}{n} {cur}\n  Assets:Bank')
        elif r < 0.93:
            months = rng.sample(["salary-1", "salary-2", "salary-3"], rng.choice([0, 1, 1, 2]))
            n, marks = rng.choice([10, 20, -10, -20, n]), "".join(f" ^{m}" for m in months)
            two = f"\n  {EMPLOYER}  {rng.choice([10, -10])} {cur}" if rng.random() < 0.3 else ""
            earned = f"\n  Income:Salary:Base  -900 {cur}" if rng.random() < 0.5 else ""
            who = rng.choice(["Company", "Other Co"])
            out.append(f'{day} * "{who}" "pay"{marks}\n  {EMPLOYER}  {n} {cur}{two}{earned}\n  {rng.choice(MONEY)}')
        else:
            out.append(f'{day} * "{payee}" "own"\n  {rng.choice(SPENT)}  {n} {cur}\n  Assets:Bank')
    # in the main file and up to two that it includes
    parts = [out[k::3] for k in range(3)] if rng.random() < 0.6 else [out, [], []]
    parts = ["\n\n".join(x) + "\n" for x in parts]
    return HEAD + 'include "a.beancount"\ninclude "b/b.beancount"\n\n' + parts[0], parts[1:]


def under(a: str, root: str) -> bool:
    return a == root or a.startswith(root + ":")


def wages_paid(entries, month):
    """The payee and account of a month's pay, else of the latest."""
    found = [t for t in entries if isinstance(t, data.Transaction) and any(under(p.account, "Income:Salary") for p in t.postings)]
    mine = [t for t in found if month in t.links] or [t for t in found if any(x.startswith("salary-") for x in t.links)]
    if not mine:
        return "", ""
    into = [p.account for p in mine[-1].postings if p.account in MONEY and p.units.number > 0]
    return mine[-1].payee or "", into[0] if into else ""


def of_claims(link: str) -> bool:
    return link.startswith(("reimburse", "float-"))


def pay(entries):
    """What is open with the employer, by month and currency."""
    open_ = {}
    for t in entries:
        if not isinstance(t, data.Transaction):
            continue
        months, closed = sorted(x for x in t.links if x.startswith("salary-")), set()
        for p in t.postings:
            if not under(p.account, EMPLOYER):
                continue
            n, c = p.units
            month = months[0] if months else ""
            if len(months) > 1:
                exact = [m for m in months if m not in closed and (m, c) in open_ and open_[m, c] == -n]
                if exact:
                    month = exact[0]
                    closed.add(month)
            open_[month, c] = open_.get((month, c), D()) + n
    return {k: n for k, n in open_.items() if n}


def reading(entries, today):
    """(waiting, older, batches), what each person owes, and the employer."""
    waiting, older, batches = [], defaultdict(D), defaultdict(lambda: [D(), D()])
    names = {e.account: e.meta.get("name") for e in entries if isinstance(e, data.Open)}
    net = defaultdict(lambda: defaultdict(D))
    for a in names:
        if a.startswith(LOANS + ":"):
            net[names[a] or a.split(":")[-1]]
    for t in entries:
        if not isinstance(t, data.Transaction):
            continue
        claimed = [x for x in t.links if of_claims(x)]
        for p in t.postings:
            n, c = p.units
            if under(p.account, CLAIMS):
                for x in claimed:
                    if n > 0 or "refund" in t.tags:
                        batches[x, c][0] += n
                    else:
                        batches[x, c][1] -= n
                if not claimed and (today - t.date).days > 180:
                    older[c] += n
                elif not claimed:
                    waiting.append((str(t.date), n, c))
            elif under(p.account, PERSONAL):
                who = p.meta.get("person") or ("" if p.account == PERSONAL else names[p.account])
                net[who][c] += n
            elif under(p.account, LOANS):
                net[names[p.account] or p.account.split(":")[-1]][c] += n
    return (sorted(waiting), {c: n for c, n in older.items() if n}, {k: tuple(v) for k, v in batches.items()},
            {w: {c: n for c, n in m.items() if n} for w, m in net.items()}, pay(entries))


class Rava:
    def __init__(self, adzuki: str, ledger: Path, today: datetime.date | None = None):
        day = ["--today", str(today)] if today else []
        self.p = subprocess.Popen([adzuki, "serve", "--port", "0", *day, str(ledger)], stdout=subprocess.PIPE, text=True)
        self.base = self.p.stdout.readline().split()[-1].rstrip("/")

    def get(self, path: str) -> str:
        return urllib.request.urlopen(self.base + path).read().decode()

    def post(self, path: str, body: dict) -> tuple[int, dict]:
        token = re.search(r'data-token="([^"]*)"', self.get("/claims/"))[1]
        r = urllib.request.Request(self.base + path, json.dumps(body).encode(), {"X-Rava-Token": token, "Origin": self.base})
        try:
            with urllib.request.urlopen(r) as a:
                return a.status, json.load(a)
        except urllib.error.HTTPError as e:
            return e.code, {"error": e.read().decode()}

    def close(self):
        self.p.kill()
        self.p.wait()


N = r'<span class="n" data-n="([^"]*)" data-currency="([^"]*)"'


def shown(rava: Rava):
    page = rava.get("/claims/")
    boxes = re.findall(r'data-id="(\d*)" data-was="(\w*)" data-n="([^"]*)" data-currency="(\w+)" aria-label="(\S+)', page)
    older = re.search(r'class="older">(.*?)</p>', page, re.S)
    older = {c: D(n) for n, c in re.findall(N, older[1])} if older else {}
    batches = {}
    for link, body in re.findall(r'<tbody data-batch="([^"]*)">(.*?)</tbody>', page, re.S):
        (a, c), (r, _), (o, _) = re.findall(N, body)
        assert D(o) == D(a) - D(r)
        batches[link, c] = (D(a), D(r))
    net = {}
    people = rava.get("/people/")
    owing = {}
    for month, row in re.findall(r'<tbody data-month="([^"]*)">(.*?)</tr>', people, re.S):
        (n, c), = re.findall(N, row)
        owing[month, c] = D(n) if "Owes you" in row else -D(n)
    for name, summary in re.findall(r'data-person="([^"]*)">\s*<summary>(.*?)</summary>', people, re.S):
        owes, _, owed = summary.partition('class="owed"')
        net[html.unescape(name)] = {c: D(n) for n, c in re.findall(N, owes)} | {c: -D(n) for n, c in re.findall(N, owed)}
    return (sorted((d, D(n), c) for _, _, n, c, d in boxes), older, batches, net, owing), boxes


def bare(e, *, marks=True):
    """An entry without where it is; without tags, links and postings' metadata if not `marks`."""
    if not isinstance(e, data.Transaction):
        return repr(e._replace(meta=None))
    meta = lambda m: sorted((k, str(v)) for k, v in (m or {}).items() if k not in ("filename", "lineno", "__automatic__"))
    ps = [(p.account, p.units, meta(p.meta) if marks else 0) for p in e.postings]
    return repr((e.date, e.payee, e.narration, ps, marks and sorted(e.tags), marks and sorted(e.links)))


def book_of(rava, link, batches):
    """A claim's workbook has the rows of its CSV as typed cells, and a sum for each currency."""
    path = "/claims/?" + urllib.parse.urlencode({"link": link})
    rows = list(csv.reader(io.StringIO(rava.get(path + "&csv=1").removeprefix("\ufeff"), newline="")))
    body = urllib.request.urlopen(rava.base + path + "&xlsx=1").read()
    values, formulas = (openpyxl.load_workbook(io.BytesIO(body), data_only=v).active for v in (True, False))
    cells = [list(r) for r in values.iter_rows(values_only=True)]
    top = next(i for i, r in enumerate(cells) if r[:8] == rows[0])
    lines, sums = cells[top + 1 : top + len(rows)], cells[top + len(rows) :]
    totals = defaultdict(D)
    for want, got in zip(rows[1:], lines, strict=True):
        text = [x[1:] if x[:2] in ("'=", "'+", "'-", "'@") else x for x in want[1:6]]
        assert [str(got[0].date()), *(x or "" for x in got[1:6]), got[7]] == [want[0], *text, want[7]], (got, want)
        assert D(str(got[6])) == D(want[6]), (got, want)
        totals[want[7]] += D(want[6])
    assert {r[7]: round(D(str(r[6])), 6) for r in sums} == totals, (sums, totals)
    for i, r in enumerate(sums):
        cell = formulas.cell(top + len(rows) + i + 1, 7).value
        if lines:
            assert cell == f"=SUMIFS(G{top + 2}:G{top + len(rows)},H{top + 2}:H{top + len(rows)},H{top + len(rows) + i + 1})", cell


def case(job):
    adzuki, seed, i = job
    rng, today, seen = random.Random(f"{seed}-{i}"), datetime.date.today(), defaultdict(int)
    with tempfile.TemporaryDirectory() as tmp:
        f = Path(tmp).resolve() / "main.beancount"
        text, others = make(rng, today)
        files = [f, f.with_name("a.beancount"), f.parent / "b" / "b.beancount"]
        files[2].parent.mkdir()
        ending = rng.choice(["\n", "\n", "\r\n"])
        for path, t in zip(files, [text, *others]):
            path.write_bytes(t.replace("\n", ending).encode())
        whole = lambda: b"\0".join(path.read_bytes() for path in files)
        rava = Rava(adzuki, f)
        did = "loaded"
        try:
            def check():
                entries, errors, _ = loader.load_file(str(f))
                got, boxes = shown(rava)
                want = reading(entries, today)
                assert not errors, errors
                for a, b in zip(got, want):
                    assert a == b, f"shown {a}\nread  {b}"
                return entries, boxes, got

            entries, boxes, state = check()
            for step in range(8):
                before = whole()
                do = rng.choice(["claim", "claim", "pay", "pay", "fields", "remove", "loan", "loan", "stale", "batch", "batch", "back", "wages", "wages"])
                _, _, batches, net, owing = state
                chosen = rng.sample(boxes, min(len(boxes), rng.randrange(1, 4)))
                chosen = [b for b in chosen if b[3] == chosen[0][3]]
                named = [{"id": b[0], "was": b[1]} for b in chosen]
                fresh, _, _ = loader.load_file(str(f))
                old = sorted(map(bare, fresh))
                if do in ("claim", "stale"):
                    if not chosen:
                        continue
                    mine = [k for k, (a, r) in batches.items() if a != r and k[1] == chosen[0][3]]
                    mine = [k[0] for k in mine if sum(k[0] == x[0] for x in batches) == 1]
                    link = rng.choice([*mine, f"reimburse-n{step}"])
                    if do == "stale":
                        named[-1]["was"] = "0" * 16
                        did = f"stale {named}"
                        seen["stale, after some"] += len(named) > 1
                        code, r = rava.post("/edit/claim", {"do": "claim", "link": link, "entries": named})
                        assert code == 409 and whole() == before, (code, r)
                        seen["stale"] += 1
                        continue
                    did = f"claim {link} {chosen}"
                    code, r = rava.post("/edit/claim", {"do": "claim", "link": link, "entries": named})
                    assert code == 200, (code, r)
                    after, _, _ = loader.load_file(str(f))
                    assert sorted(bare(e, marks=False) for e in fresh) == sorted(bare(e, marks=False) for e in after)
                    changed = [e for e in after if bare(e) not in old]
                    assert all(link in e.links and "reimbursed" in e.tags for e in changed)
                    assert len(changed) == len({b[0] for b in chosen}), len(changed)
                    a, b = before.split(b"\n"), whole().split(b"\n")
                    assert len(a) == len(b) and sum(x != y for x, y in zip(a, b)) == len(changed)
                elif do == "pay":
                    owed = [(k, a - r) for k, (a, r) in batches.items() if a > r]
                    if not owed:
                        continue
                    (link, cur), left = rng.choice(owed)
                    got = max(D("0.01"), left + rng.choice([0, 0, D("1.5"), D("-0.75")]))
                    keep = rng.random() < 0.5
                    exact = re.search(rf'data-link="{link}" data-owed="([^"]*)" data-currency="{cur}"', rava.get("/claims/"))[1]
                    did = f"pay {link} {got} of {left} {cur}, keep {keep}"
                    body = {"do": "pay", "link": link, "currency": cur, "owed": exact, "got": str(got), "keep": keep,
                            "date": str(today), "payee": 'The "Co"', "account": "Assets:Bank"}
                    code, r = rava.post("/edit/claim", body | {"owed": exact + "1"})
                    assert code == 400 and whole() == before
                    code, r = rava.post("/edit/claim", body)
                    assert code == 200, (code, r)
                    after, _, _ = loader.load_file(str(f))
                    now = [e for e in after if bare(e) not in old]
                    assert len(now) == 1 and len(after) == len(fresh) + 1
                    bank = [p.units for p in now[0].postings if p.account == "Assets:Bank"]
                    assert bank == [data.Amount(got, cur)] and now[0].tags == {"reimbursement"} and now[0].links == {link}
                    a, r = reading(after, today)[2][link, cur]
                    assert a - r == (left - got if keep and got < left else 0), (a, r)
                    seen["short" if got < left else "over" if got > left else "full"] += 1
                elif do == "back":
                    left = [(k, a - r) for k, (a, r) in batches.items() if a < r]
                    if not left:
                        continue
                    (link, cur), n = rng.choice(left)
                    exact = re.search(rf'data-link="{link}" data-owed="([^"]*)" data-currency="{cur}"', rava.get("/claims/"))
                    body = {"do": "give-back", "link": link, "currency": cur, "owed": exact[1] if exact else str(n), "date": str(today),
                            "payee": "Co", "account": "Assets:Cash"}
                    did = f"{body}"
                    for bad in (body | {"owed": body["owed"] + "1"}, body | {"account": CLAIMS}, body | {"account": "Assets:None"}):
                        code, r = rava.post("/edit/claim", bad)
                        assert code in (400, 404) and whole() == before, (bad, code, r)
                    code, r = rava.post("/edit/claim", body)
                    if not link.startswith("float-"):
                        assert not exact and code == 404 and whole() == before, (code, r)
                        continue
                    assert code == 200, (code, r)
                    after, _, _ = loader.load_file(str(f))
                    now, = [e for e in after if bare(e) not in old]
                    assert {p.account: p.units for p in now.postings} == {CLAIMS: data.Amount(-n, cur), "Assets:Cash": data.Amount(n, cur)}
                    assert now.links == {link} and not now.tags and now.payee == "Co"
                elif do == "wages":
                    if not owing:
                        continue
                    (month, cur), n = rng.choice(list(owing.items()))
                    page = rava.get("/people/")
                    exact = re.search(rf'data-link="{month}" data-owed="([^"]*)" data-currency="{cur}"', page)[1]
                    off = rng.random() < 0.4
                    to = rng.choice(["Income:Salary:Other", "Expenses:Food"]) if off else "Assets:Bank"
                    body = {"link": month, "currency": cur, "owed": exact, "date": str(today), "account": to, "off": off}
                    did = f"wages {body}"
                    form = page[page.index(f'data-link="{month}" data-owed="{exact}" data-currency="{cur}"') :]
                    payee, into = wages_paid(fresh, month)
                    assert re.search(r'name="account" list="accounts" value="([^"]*)"', form)[1] == into, into
                    for bad in (body | {"owed": exact + "1"}, body | {"account": "Income:Food" if not off else "Assets:Bank"}, body | {"account": EMPLOYER}):
                        code, r = rava.post("/edit/wages", bad)
                        assert code == 400 and whole() == before, (bad, code, r)
                    code, r = rava.post("/edit/wages", body)
                    assert code == 200, (code, r)
                    after, _, _ = loader.load_file(str(f))
                    now, = [e for e in after if bare(e) not in old and isinstance(e, data.Transaction)]
                    assert {p.account: p.units for p in now.postings} == {EMPLOYER: data.Amount(-n, cur), to: data.Amount(n, cur)}
                    assert now.links == ({month} if month else set()) and (now.payee or "") == payee, now
                    seen["written off"] += off
                elif do in ("fields", "remove"):
                    if not batches:
                        continue
                    link = rng.choice(list(batches))[0]
                    book_of(rava, link, reading(fresh, today)[2])
                    seen["workbook"] += 1
                    page = rava.get("/claims/?" + urllib.parse.urlencode({"link": link}))
                    lines = re.findall(r'<tr data-id="(\d+)" data-was="(\w+)">', page)
                    if not lines:
                        continue
                    named = [dict(zip(("id", "was"), rng.choice(lines)))]
                    body = {"do": do, "entries": named}
                    body |= {"link": link} if do == "remove" else {"category": rng.choice([*SPENT, ""]), "voucher": rng.choice(["收据", "无", ""])}
                    did = f"{body}"
                    code, r = rava.post("/edit/claim", body)
                    after, _, _ = loader.load_file(str(f))
                    changed = [e for e in after if bare(e) not in old]
                    assert sorted(bare(e, marks=False) for e in fresh) == sorted(bare(e, marks=False) for e in after)
                    if code == 400:
                        assert whole() == before
                        continue
                    assert code == 200 and len(changed) == 1, (code, r)
                    if do == "remove":
                        assert link not in changed[0].links
                    else:
                        p = next((p for p in changed[0].postings if under(p.account, CLAIMS) and p.units.number > 0))
                        assert [p.meta.get(k, "") for k in ("category", "voucher")] == [body["category"], body["voucher"]]
                elif do == "batch":
                    rows = re.findall(r'<tbody data-entry="\d+" data-kind="transaction"[^>]*? data-id="(\d+)" data-was="(\w+)"', rava.get("/journal/"))
                    named = [{"id": a, "was": b} for a, b in rng.sample(rows, min(len(rows), rng.randrange(1, 9)))]
                    what = rng.choice(["add", "add", "remove", "account"])
                    old_account, new = rng.choice([*MONEY, CLAIMS]), rng.choice(MONEY + SPENT)
                    mark = rng.choice(["#many", "^salary-1", "^reimburse-1", "#reimbursement"])
                    body = {"do": what, "from": old_account, "to": new if what == "account" else mark, "entries": named}
                    did = f"batch {body}"
                    code, r = rava.post("/edit/batch", body | {"entries": [*named, named[0] | {"id": "999999"}]})
                    assert code in (404, 409) and whole() == before, (code, r)
                    code, r = rava.post("/edit/batch", body)
                    after, errors, _ = loader.load_file(str(f))
                    changed = [e for e in after if bare(e) not in old]
                    if code == 400:
                        assert whole() == before
                        continue
                    assert code == 200 and 0 < len(changed) <= r["changed"] <= len(named), (code, r, len(changed))
                    for e in changed:
                        have = {f"#{t}" for t in e.tags} | {f"^{x}" for x in e.links}
                        accounts = [p.account for p in e.postings]
                        assert {"add": mark in have, "remove": mark not in have,
                                "account": old_account not in accounts and new in accounts}[what], e
                    if what != "account":
                        assert sorted(bare(e, marks=False) for e in fresh) == sorted(bare(e, marks=False) for e in after)
                    else:
                        moved = lambda e: bare(e).replace(repr(old_account), repr(new)) if bare(e) not in {bare(x) for x in after} else bare(e)
                        assert sorted(map(moved, fresh)) == sorted(map(bare, after))
                    a, b = before.split(b"\n"), whole().split(b"\n")
                    assert len(a) == len(b)
                else:
                    deal, who = rng.choice(["lend", "collect", "borrow", "repay"]), rng.choice([*PEOPLE, "李四", "赵六"])
                    sign = 1 if deal in ("lend", "repay") else -1
                    n, cur = D(rng.randrange(1, 9999)) / 100, rng.choice(["USD", "EUR"])
                    owes = net.get(who, {})
                    way = {c: x for c, x in owes.items() if (x > 0) == (deal == "collect")}
                    full = deal in ("collect", "repay") and rng.random() < 0.5
                    did = f"{deal} {who} {'full' if full else n} {cur}"
                    code, r = rava.post("/edit/loan", {
                        "deal": deal, "name": who, "amount": "" if full else f"{n} {cur}", "account": "Assets:Cash",
                        "date": str(today), "note": "", "key": {"赵六": "ZhaoLiu", "五姨": "WuYi", PEOPLE[3]: "QQ"}.get(who, "")})
                    other = rava.post("/edit/loan", {"deal": "borrow", "name": "新人", "amount": "1", "account": "Assets:Cash",
                                                     "date": str(today), "key": "Bo"})
                    assert other[0] == 400, "another's account"
                    if full and len(way) != 1:
                        assert code == 400 and whole() == before, (code, r)
                        continue
                    assert code == 200, (code, r)
                    if full:
                        (cur, n), = ((c, abs(x)) for c, x in way.items())
                    after, _, _ = loader.load_file(str(f))
                    now = reading(after, today)[3].get(who, {})
                    want = dict(owes)
                    want[cur] = want.get(cur, D()) + sign * n
                    assert now == {c: x for c, x in want.items() if x}, (owes, now)
                    if full:
                        seen["in full"] += 1
                if ending == "\r\n":
                    assert whole().count(b"\n") == whole().count(b"\r\n"), "line endings"
                seen[do] += 1
                entries, boxes, state = check()
        except AssertionError as e:
            return f"case {i}, {did}: {e}\n--- ledger\n{whole().decode()}", seen
        finally:
            rava.close()
    return None, seen


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("adzuki")
    ap.add_argument("cases", nargs="?", type=int, default=150)
    ap.add_argument("--seed", type=int, default=1)
    a = ap.parse_args()
    adzuki = str(Path(a.adzuki).resolve())
    total, failed = defaultdict(int), []
    with ProcessPoolExecutor(max_workers=4) as pool:
        for problem, seen in pool.map(case, ((adzuki, a.seed, i) for i in range(a.cases)), chunksize=4):
            if problem:
                failed.append(problem)
            for k, v in seen.items():
                total[k] += v
    for p in failed[:3]:
        print(p)
    print(f"{a.cases} ledgers, {len(failed)} differ; " + ", ".join(f"{v} {k}" for k, v in sorted(total.items())))
    want = {"batch", "claim", "stale", "full", "short", "over", "fields", "remove", "loan", "in full", "back", "wages", "written off"}
    missing = want - {k for k, v in total.items() if v}
    if missing and a.cases >= 100:
        print("never met:", ", ".join(sorted(missing)))
    return bool(failed or (missing and a.cases >= 100))


if __name__ == "__main__":
    sys.exit(main())
