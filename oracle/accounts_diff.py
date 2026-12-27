"""Check Rava's accounts: card bills, the balances waiting to be checked, and what is written of them, on random
fictional ledgers.

  uv run accounts_diff.py ADZUKI [CASES] [--seed N]

What the pages show equals an independent reading, by the rules in docs/accounts.md, of the ledger as Beancount loads
it. Then balances are checked, bills written, written over and taken back, cards paid, accounts opened, changed, closed
and opened again, and prices given: Beancount finds no error, only what was asked changed, and undone every file is as
it was, byte for byte. What doesn't agree writes nothing.
"""

from __future__ import annotations

import argparse
import calendar
import datetime
import html
import random
import re
import sys
import tempfile
import urllib.parse
from concurrent.futures import ProcessPoolExecutor
from decimal import ROUND_HALF_EVEN, Decimal
from pathlib import Path

from beancount import loader
from beancount.core import data
from dues_diff import Rava

D = Decimal
DAY = datetime.timedelta(days=1)
CARD, CARD2, BANK, CASH, SAVE = "Liabilities:Card:Blue", "Liabilities:Card:Red", "Assets:Bank:One", "Assets:Cash", "Assets:Bank:Two"
CHILD = f"{BANK}:Jar"


def in_month(d: datetime.date, months: int, day: int) -> datetime.date:
    m = d.year * 12 + d.month - 1 + months
    y, m = divmod(m, 12)
    return datetime.date(y, m + 1, min(day, calendar.monthrange(y, m + 1)[1]))


def on_or_before(d: datetime.date, day: int) -> datetime.date:
    this = in_month(d, 0, day)
    return this if d >= this else in_month(d, -1, day)


def under(a: str, root: str) -> bool:
    return a == root or a.startswith(root + ":")


def make(rng: random.Random, today: datetime.date) -> str:
    out = ['option "operating_currency" "CNY"', "2020-01-01 open Expenses:Food", "2020-01-01 open Income:Pay", "2020-01-01 open Equity:Start"]
    for card in (CARD, CARD2):
        lines = [f"2020-01-01 open {card}" + rng.choice([" CNY", " USD,CNY", ""]) + rng.choice(["", " ; mine"])]
        if rng.random() < 0.9:
            lines.append(f"  statement_day: {rng.choice([1, 5, 15, 28, 29, 30, 31])}")
        if rng.random() < 0.7:
            lines.append(f"  due_day: {rng.choice([1, 5, 15, 23, 30, 31])}")
        if rng.random() < 0.6:
            lines.append("  min_payment_rate: " + rng.choice(["0.05", "5", '"5%"', '"20 %"', "100"]))
        if rng.random() < 0.5:
            lines.append("  credit_limit: " + rng.choice(["50000", '"60,000 CNY"', '"9000 USD"', "100.50 CNY"]))
        if rng.random() < 0.5:
            lines.append('  name: "卡 ' + card[-3:] + '"')
        rng.shuffle(body := lines[1:])
        out.append("\n".join(lines[:1] + body))
    for a in (BANK, CASH, SAVE):
        day = f"\n  statement_day: {rng.choice([1, 10, 29, 31])}" if rng.random() < 0.7 else ""
        opened = rng.choice(["2020-01-01", "2020-01-01", str(today - DAY * rng.randrange(1, 40))]) if a == CASH else "2020-01-01"
        out.append(f"{opened} open {a}{rng.choice(['', ' CNY', ' CNY,USD']) if a != CASH else ''}{day}\n  kept: \"yes\"")
    out.append(f"2020-01-01 open {CHILD}")
    accounts = [CARD, CARD, CARD2, BANK, BANK, SAVE, CHILD]
    for _ in range(rng.randrange(5, 60)):
        day = today + DAY * rng.randrange(-100, 6)
        a, n = rng.choice(accounts), D(rng.randrange(-90000, 90000)) / rng.choice([100, 100, 1000])
        cur = "CNY" if rng.random() < 0.75 else "USD"
        head = next(x.split("\n")[0] for x in out if x.split()[1:3] == ["open", a])
        if " CNY" in head and "USD" not in head:
            cur = "CNY"
        out.append(f'{day} * "x" "y"\n  {a}  {n} {cur}\n  Expenses:Food')
    for card in (CARD, CARD2):
        for _ in range(rng.choice([0, 0, 1, 2])):
            day, n = today - DAY * rng.randrange(0, 70), D(rng.randrange(0, 900000)) / 100
            cur = rng.choice(["CNY", "CNY", "USD"])
            least = f" {n / 10:.2f} {rng.choice([cur, cur, 'EUR'])}" if rng.random() < 0.5 else ""
            out.append(f'{day} custom "card-bill" {rng.choice([card, card, chr(34) + card + chr(34)])} {n} {cur}{least}')
    return "\n\n".join(out) + "\n"


def number(v) -> Decimal | None:
    if isinstance(v, Decimal):
        return v
    try:
        return D(str(v).strip())
    except ArithmeticError:
        return None


def reading(entries, today):
    """The cards and the checks, from the entries."""
    opens = {e.account: e for e in entries if isinstance(e, data.Open)}
    closed = {e.account: e.date for e in entries if isinstance(e, data.Close)}
    posts = [(t.date, p.account, p.units) for t in entries if isinstance(t, data.Transaction) for p in t.postings]
    cards, checks = {}, {}
    for a, o in sorted(opens.items()):
        day = number(o.meta.get("statement_day")) if "statement_day" in o.meta else None
        if day is None or not a.startswith(("Liabilities:", "Assets:")):
            continue
        day, mine = int(day), [(d, u) for d, x, u in posts if under(x, a)]
        held = {}
        for _, u in mine:
            held[u.currency] = held.get(u.currency, D(0)) + u.number
        if a.startswith("Liabilities:") and a not in closed:
            most = max((abs(n) for n in held.values()), default=D(0))
            guess = [c for c, n in held.items() if abs(n) == most]
            cur = o.currencies[0] if o.currencies else guess[-1] if len(guess) == 1 else None if guess else "CNY"
            end = on_or_before(today, day)
            before = in_month(end, -1, day)
            own = [(d, u.number) for d, u in mine if u.currency == cur]
            then = sum((n for d, n in own if d <= end), D(0))
            since = [n for d, n in own if end < d <= today]
            paid, unbilled = sum((n for n in since if n > 0), D(0)), -sum((n for n in since if n < 0), D(0))
            due = number(o.meta["due_day"]) if "due_day" in o.meta else None
            if due is None:
                pay = end + DAY * 20
            else:
                pay = in_month(end, 0, int(due))
                pay = pay if pay > end else in_month(end, 1, int(due))
            billed, least = max(-then, D(0)), None
            for e in entries:
                if isinstance(e, data.Custom) and e.type == "card-bill" and before < e.date <= end and e.values[0].value == a:
                    amounts = [v.value for v in e.values if isinstance(v.value, data.Amount)]
                    if amounts[0].currency == cur:
                        billed = abs(amounts[0].number)
                        least = next((abs(x.number) for x in amounts[1:] if x.currency == cur), None)
            if least is None:
                rate = o.meta.get("min_payment_rate", D("0.1"))
                rate = D(rate.replace("%", "").strip()) / 100 if isinstance(rate, str) else rate
                rate = rate / 100 if rate > 1 else rate
                least = (billed * rate).quantize(D("0.01"), ROUND_HALF_EVEN)
            least = min(least, billed)
            left, least_left = max(billed - paid, D(0)), max(least - paid, D(0))
            half = D("0.005")
            state = "Paid" if left < half else "Minimum paid" if least_left < half else "Overdue" if today > pay else "Due"
            limit = o.meta.get("credit_limit")
            if isinstance(limit, str):
                limit = data.Amount(D(limit.split()[0].replace(",", "")), limit.split()[1])
            if isinstance(limit, data.Amount):
                limit = limit.number if limit.currency == cur else None
            owed = -sum((n for d, n in own if d <= today), D(0))
            cards[a] = dict(cur=cur, end=end, due=pay, state=state, billed=billed, left=left, least=least_left, paid=paid,
                            unbilled=unbilled, free=None if limit is None else limit - owed)
        end = on_or_before(today - DAY, day)
        if o.date >= end or (a in closed and closed[a] <= today):
            continue
        now = {}
        for d, u in mine:
            if d <= today:
                now[u.currency] = now.get(u.currency, D(0)) + u.number
        currencies = o.currencies or sorted(c for c in now if now[c] != 0) or ["CNY"]
        for cur in currencies:
            days = [e.date for e in entries if isinstance(e, data.Balance) and e.account == a and e.amount.currency == cur]
            if any(d > end for d in days):
                continue
            then = sum((u.number for d, u in mine if d <= end and u.currency == cur), D(0))
            n = now.get(cur, D(0))
            if len(currencies) > 1 and not days and abs(then) < D("0.005") and abs(n) < D("0.005"):
                continue
            checks[a, cur] = (end + DAY, then, n)
    return cards, checks


def amount(piece: str) -> tuple[Decimal, str]:
    n, cur = re.search(r'data-n="([^"]*)" data-currency="([^"]*)"', piece).groups()
    return D(n), cur


def url(a: str) -> str:
    return f"/account/{urllib.parse.quote(a, safe='')}/"


def case(job):
    adzuki, seed = job
    rng = random.Random(seed)
    today = datetime.date(2026, 1, 1) + DAY * rng.randrange(400)
    bad: list[str] = []
    with tempfile.TemporaryDirectory() as tmp:
        ledger = Path(tmp).resolve() / "main.beancount"
        ledger.write_text(make(rng, today))
        rava = Rava(adzuki, ledger, today)
        errors0 = len(loader.load_file(str(ledger))[1])

        def load():
            entries, errors, _ = loader.load_file(str(ledger))
            if len(errors) > errors0:
                bad.append(f"seed {seed}: {errors[-1].message}")
            return entries

        def agree():
            cards, checks = reading(load(), today)
            page = rava.get("/accounts/")
            waits = {}
            for f in re.findall(r"<fieldset data-account.*?</fieldset>", page, re.S):
                a, cur, now = map(html.unescape, re.search(r'data-account="([^"]*)" data-currency="([^"]*)" data-now="([^"]*)"', f).groups())
                small = re.search(r"<small>(\S+) balance (.*?)</small>", f, re.S)
                waits[a, cur] = (datetime.date.fromisoformat(small[1]), amount(small[2])[0], D(now))
            if waits != checks:
                bad.append(f"seed {seed}: waiting {waits} for {checks}")
            if set(re.findall(r'data-card="([^"]*)"', page)) != set(cards):
                bad.append(f"seed {seed}: cards {set(cards)}")
            for a, c in cards.items():
                if c["cur"] is None:
                    continue
                own = rava.get(url(a))
                own = re.search(r'<div class="card whole bill".*?</dl>', own, re.S)[0]
                dd = re.findall(r"<dd[^>]*>(.*?)</dd>", own, re.S)
                got = dict(left=amount(dd[0])[0], state=re.search(r"<small>(.*?)</small>", dd[0])[1], due=dd[1].split()[0],
                           least=amount(dd[2])[0], billed=amount(dd[3])[0], paid=amount(dd[4])[0], unbilled=amount(dd[5])[0],
                           free=amount(dd[6])[0] if len(dd) > 6 else None, cur=amount(dd[0])[1], end=re.search(r'data-closed="(.*?)"', own)[1])
                want = {**c, "due": str(c["due"]), "end": str(c["end"])}
                if got != want:
                    bad.append(f"seed {seed}: {a} {got} for {want}")
            return cards, checks, waits

        def write(path, body, good=True, back=0.5):
            was = ledger.read_bytes()
            status, r = rava.post(path, body)
            if status == 422 and good:
                status, r = rava.post(path, {**body, "force": True})
            if (status == 200) != good:
                bad.append(f"seed {seed}: {path} {body}: {status} {r}")
                return False
            if not good and ledger.read_bytes() != was:
                bad.append(f"seed {seed}: refused and written {body}")
            if good and rng.random() < back:
                s, r = rava.post("/edit/undo", {"version": r["version"]})
                if s != 200 or ledger.read_bytes() != was:
                    bad.append(f"seed {seed}: undo {s} {r}")
                return False
            return good

        def terms(a):
            page = rava.get(url(a))
            f = re.search(r'<form class="entry-form terms".*?</form>', page, re.S)[0]
            v = {k: html.unescape(x) for k, x in re.findall(r'name="(\w+)" value="([^"]*)"', f)}
            v["booking"] = (re.search(r"<option selected>(\w+)", f) or ["", ""])[1]
            v["overdrawn"] = 'name="overdrawn" checked' in f
            head = dict(re.findall(r'data-(id|was)="([^"]*)"', f))
            return {**v, **head}, page

        def bare(entries, but=None):
            out = []
            for e in entries:
                m = {k: v for k, v in (e.meta or {}).items() if k not in ("filename", "lineno") and not k.startswith("__")}
                if (type(e), getattr(e, "account", None)) != but:
                    out.append(repr((type(e).__name__, e._replace(meta=m)) if not isinstance(e, data.Transaction)
                                    else (e.date, e.payee, e.narration, [(p.account, p.units) for p in e.postings], m)))
            return sorted(out)

        try:
            cards, checks, waits = agree()
            n_new = 0
            for _ in range(8):
                cards, checks = reading(load(), today)
                kind = rng.choice(["check", "wrong", "bill", "pay", "change", "close", "open", "price"])
                if kind in ("check", "wrong") and checks:
                    some = rng.sample(sorted(checks), rng.randrange(1, len(checks) + 1))
                    given = [{"account": a, "currency": c, "now": f"{checks[a, c][2]:f}", "bank": f"{checks[a, c][2]:,f}", "same": False} for a, c in some]
                    if kind == "wrong":
                        rng.choice(given).update(rng.choice([{"bank": "x"}, {"bank": "123456789"}, {"bank": ""}, {"now": "1.234567"}]))
                    if write("/edit/check", {"agreed": given}, kind == "check"):
                        new = [e for e in load() if isinstance(e, data.Balance)]
                        for a, c in some:
                            day, then, _ = checks[a, c]
                            if not any((e.account, e.date, e.amount) == (a, day, data.Amount(then, c)) and not e.diff_amount for e in new):
                                bad.append(f"seed {seed}: no balance {a} {day} {then} {c}")
                elif kind == "bill" and cards:
                    a, c = rng.choice(sorted(cards.items()))
                    if c["cur"] is None:
                        continue
                    n = D(rng.randrange(1, 99999)) / 100
                    body = {"do": "bill", "account": a, "closed": str(c["end"]), "amount": f"{n}", "least": rng.choice(["", f"{n / 2:.2f}"])}
                    write("/edit/card", {**body, "closed": "2001-01-01"}, False)
                    if write("/edit/card", body, back=0.3):
                        now, _ = reading(load(), today)
                        if now[a]["billed"] != n:
                            bad.append(f"seed {seed}: billed {now[a]['billed']} not {n}")
                        agree()
                        write("/edit/card", {**body, "amount": ""}, back=0)
                elif kind == "pay" and cards:
                    a, c = rng.choice(sorted(cards.items()))
                    if c["cur"] is None:
                        continue
                    day = min(today, today - DAY * rng.randrange(3))
                    # not before a balance written meanwhile, which it would rightly break
                    day = max([day, *(e.date for e in load() if isinstance(e, data.Balance) and e.account in (a, SAVE) and e.date <= today)])
                    codes = next(e.currencies for e in load() if isinstance(e, data.Open) and e.account == SAVE)
                    if codes and c["cur"] not in codes:
                        continue
                    body = {"do": "pay", "account": a, "from": SAVE, "amount": "100+20.5", "date": str(day)}
                    write("/edit/card", {**body, "from": "Assets:Nowhere"}, False)
                    if write("/edit/card", body):
                        want = sorted([(a, data.Amount(D("120.5"), c["cur"])), (SAVE, data.Amount(D("-120.5"), c["cur"]))])
                        paid = [e for e in load() if isinstance(e, data.Transaction) and e.payee == "Card repayment" and e.date == day]
                        if not any(sorted((p.account, p.units) for p in t.postings) == want for t in paid):
                            bad.append(f"seed {seed}: not paid {want}")
                elif kind == "change":
                    a = rng.choice([CARD, CARD2, BANK, SAVE])
                    v, _ = terms(a)
                    old = next(e for e in load() if isinstance(e, data.Open) and e.account == a)
                    if rng.random() < 0.3:
                        write("/edit/account", {"do": "change", **v}, False)
                    new = dict(rng.sample([("name", rng.choice(["", '新 "名"', "N"])), ("statement_day", rng.choice(["", "7", "31"])),
                                           ("currencies", "CNY, USD, EUR"), ("date", "2019-12-31")], rng.randrange(1, 4)))
                    if all(v.get(k) == x for k, x in new.items()):
                        continue
                    if write("/edit/account", {"do": "change", **v, **new}):
                        after = load()
                        e = next(e for e in after if isinstance(e, data.Open) and e.account == a)
                        want = {k: x for k, x in old.meta.items() if k not in ("filename", "lineno")}
                        for k in ("name", "statement_day"):
                            if k in new and new[k] != v[k]:
                                want.pop(k, None)
                                if new[k]:
                                    want[k] = D(new[k]) if k == "statement_day" else new[k]
                        got = {k: x for k, x in e.meta.items() if k not in ("filename", "lineno")}
                        codes = ["CNY", "USD", "EUR"] if "currencies" in new else old.currencies
                        if (got, e.currencies, str(e.date)) != (want, codes, new.get("date", str(old.date))):
                            bad.append(f"seed {seed}: changed {got} {e.currencies} {e.date} for {want} {new}")
                        text = ledger.read_text()
                        if "; mine" in ledger.read_text() and not re.search(r"open Liabilities\S+.*; mine", text):
                            bad.append(f"seed {seed}: the comment moved")
                        if bare(after, (data.Open, a)) != bare(loader.load_file(str(ledger))[0], (data.Open, a)):
                            bad.append(f"seed {seed}: something else changed")
                elif kind == "close":
                    name = f"Assets:Bank:New{n_new}"
                    n_new += 1
                    body = {"do": "open", "account": name, "date": "2025-01-01", "currencies": "CNY", "name": "新户", "booking": rng.choice(["", "FIFO"]),
                            "statement_day": "31", "due_day": "", "limit": "", "overdrawn": True}
                    for wrong in ({"account": "Assets"}, {"account": "Assets:lower"}, {"account": "Other:X"}, {"account": BANK}, {"statement_day": "32"}, {"date": "x"}):
                        write("/edit/account", {**body, **wrong}, False)
                    if not write("/edit/account", body, back=0.2):
                        continue
                    e = next(e for e in load() if isinstance(e, data.Open) and e.account == name)
                    if (e.currencies, e.meta["name"], e.meta["statement_day"], e.meta["allow_negative"]) != (["CNY"], "新户", D(31), True):
                        bad.append(f"seed {seed}: opened {e}")
                    opened = ledger.read_bytes()
                    write("/edit/account", {"do": "close", "account": name, "date": "2024-01-01"}, False)
                    if write("/edit/account", {"do": "close", "account": name, "date": "2025-02-01"}, back=0):
                        _, page = terms(name)
                        at = re.search(r'<div class="shut" data-id="([^"]*)" data-was="([^"]*)"', page)
                        write("/edit/account", {"do": "reopen", "id": at[1], "was": at[2]}, back=0)
                        if [e for e in load() if isinstance(e, data.Close)] or bare(load()) != sorted(set(bare(load()))) and len(ledger.read_bytes()) < len(opened):
                            bad.append(f"seed {seed}: still closed")
                elif kind == "price":
                    n = D(rng.randrange(1, 99999)) / 10000
                    # the button for a pair's days names it too
                    pairs = list(dict.fromkeys(re.findall(r'data-base="([^"]*)" data-quote="([^"]*)"', rava.get("/prices/"))))
                    if pairs:
                        twice = [{"base": b, "quote": q, "price": "2"} for b, q in pairs[:1] * 2]
                        write("/edit/prices", {"date": str(today), "prices": twice}, False)
                    if pairs and write("/edit/prices", {"date": str(today), "prices": [{"base": b, "quote": q, "price": f"{n}"} for b, q in pairs]}, back=0.3):
                        got = [(e.currency, e.amount) for e in load() if isinstance(e, data.Price) and e.date == today]
                        if sorted(got) != sorted((b, data.Amount(n, q)) for b, q in pairs):
                            bad.append(f"seed {seed}: prices {got} for {n}")
            agree()
        except Exception as e:  # noqa: BLE001
            bad.append(f"seed {seed}: {type(e).__name__} {e} at line {e.__traceback__.tb_lineno}")
        finally:
            rava.close()
    return bad


def main() -> int:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("adzuki")
    p.add_argument("cases", nargs="?", type=int, default=60)
    p.add_argument("--seed", type=int, default=0)
    a = p.parse_args()
    jobs = [(str(Path(a.adzuki).resolve()), a.seed + i) for i in range(a.cases)]
    with ProcessPoolExecutor(max_workers=4) as pool:
        bad = [b for case_ in pool.map(case, jobs) for b in case_]
    for b in bad[:12]:
        print(b)
    print(f"{a.cases} ledgers, {len(bad)} wrong")
    return bool(bad)


if __name__ == "__main__":
    sys.exit(main())
