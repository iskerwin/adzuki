"""Check `adzuki plan` against an independent reading of the same plans, on random fictional ledgers.

  uv run plan_diff.py ADZUKI [CASES] [--seed N]

For each: Beancount loads the ledger without an error, and every other entry the same with its plans as without; the
occurrences and their states, the forecast (balances from Beancount, budgets from Fava) and the goals are what
adzuki says; and once written with `--write`, Beancount still finds no error and nothing is due.
"""

from __future__ import annotations

import argparse
import calendar
import datetime
import json
import random
import subprocess
import sys
import tempfile
from collections import defaultdict
from concurrent.futures import ProcessPoolExecutor
from decimal import ROUND_DOWN, ROUND_HALF_EVEN, Decimal
from pathlib import Path

from beancount import loader
from beancount.core import data
from fava.core.budgets import calculate_budget_children, parse_budgets
from fava.util.date import END_OF_YEAR

D = Decimal
DAY = datetime.timedelta(days=1)
MONTHS = {"monthly": 1, "quarterly": 3, "yearly": 12}
ACCOUNTS = ["Assets:Bank", "Assets:Bank:Pocket", "Assets:Savings", "Liabilities:Card", "Income:Job",
            "Expenses:Rent", "Expenses:Food", "Expenses:Food:Out", "Expenses:Power", "Equity:Opening"]


def nth(first: datetime.date, word: str, every: int, i: int) -> datetime.date:
    if word in ("daily", "weekly"):
        return first + DAY * (i * every * (7 if word == "weekly" else 1))
    months = first.year * 12 + first.month - 1 + i * every * MONTHS[word]
    y, m = divmod(months, 12)
    return datetime.date(y, m + 1, min(first.day, calendar.monthrange(y, m + 1)[1]))


def month_end(d: datetime.date) -> datetime.date:
    return d.replace(day=calendar.monthrange(d.year, d.month)[1])


def named(account: str) -> str:
    """A root alone isn't an account in Beancount's syntax: it goes as a string."""
    return account if ":" in account else f'"{account}"'


def make(rng: random.Random) -> tuple[str, str, datetime.date]:
    """The plain ledger, its plans, and the day taken as today."""
    start = datetime.date(2024, 1, 1) + DAY * rng.randrange(120)
    today = start + DAY * rng.randrange(20, 500)
    plain = [f"2020-01-01 open {a}" for a in ACCOUNTS]
    plain.append('2020-01-02 * "Opening"\n  Assets:Bank  9000.00 USD\n  Assets:Savings  100.00 EUR\n  Equity:Opening')
    plans = []
    for name in rng.sample(["Rent", "Power", "Pay", "Paper", "Gym"], rng.randrange(1, 5)):
        first = start + DAY * rng.randrange(60)
        if rng.random() < 0.4:
            first = month_end(first)
        versions = rng.choice([1, 1, 1, 2])
        for version in range(versions):
            word = rng.choice(["daily", "weekly", "monthly", "monthly", "monthly", "quarterly", "yearly"])
            every = rng.choice([1, 1, 1, 2, 3]) if word != "daily" else rng.choice([5, 9])
            cur = rng.choice(["USD", "USD", "EUR"])
            n = D(rng.randrange(100, 90000)) / 100
            a, b, c = rng.sample(ACCOUNTS[:-1], 3)
            varies = rng.random() < 0.3
            payee = rng.choice([None, "Fict Co", 'The "Fict" & Co'])
            legs, postings = f"{a} -{n} {cur} {b}", [(a, -n), (b, n)]
            if rng.random() < 0.3:
                part = (n / 3).quantize(D("0.01"))
                legs, postings = f"{a} -{n} {cur} {b} {part} {cur} {c}", [(a, -n), (b, part), (c, n - part)]
            quoted = payee and payee.replace('"', '\\"')
            text = f'{first} custom "recurring" "{name}" "{word}" {legs}'
            text += f'\n  payee: "{quoted}"' if payee else ""
            text += f"\n  every: {every}" if every > 1 else ""
            until = first + DAY * rng.randrange(400) if rng.random() < 0.25 else None
            text += f"\n  until: {until}" if until else ""
            text += "\n  varies: TRUE" if varies else ""
            plans.append(text)
            for i in range(80):
                day = nth(first, word, every, i)
                if day > today + DAY * 20:
                    break
                r = rng.random()
                if r < 0.06 and i and version == versions - 1 and not until:
                    plans.append(f'{day} custom "recurring-skip" "{name}"')
                elif r < 0.65:
                    off = DAY * rng.choice([0, 0, 0, 1, -1, 3, -4, 7, 8, -9])
                    size = n + (D(rng.randrange(-900, 900)) / 100 if rng.random() < 0.3 else 0)
                    if size <= 0:
                        size = n
                    who = f'"{quoted}" ' if payee and rng.random() < 0.8 else ""
                    lines = [f"  {x}  {(m if size == n else m * 1).quantize(D('0.01'))} {cur}" for x, m in postings]
                    if size != n:
                        lines = [f"  {postings[0][0]}  -{size} {cur}"] + lines[1:-1] + [f"  {postings[-1][0]}"]
                    mark = ""
                    if rng.random() < 0.25:
                        mark = f'\n  recurring: "{name}"\n  recurring-date: {day}'
                    plain.append(f'{day + off} * {who}"{name}"{mark}\n' + "\n".join(lines))
            first = nth(first, word, every, rng.randrange(1, 6)) + DAY * rng.choice([0, 0, 2])
    for _ in range(rng.randrange(25)):
        plain.append(f'{start + DAY * rng.randrange(600)} * "Lunch"\n  Expenses:Food:Out  {rng.randrange(5, 60)}.50 USD\n'
                     f"  {rng.choice(['Assets:Bank', 'Liabilities:Card'])}")
    for a in rng.sample(["Expenses", "Expenses:Food", "Expenses:Food:Out", "Expenses:Rent", "Assets:Savings"], rng.randrange(4)):
        word = rng.choice(["daily", "weekly", "monthly", "quarterly", "yearly"])
        plans.append(f'{start + DAY * rng.randrange(-60, 300)} custom "budget" {named(a)} "{word}" {rng.randrange(10, 900)} USD')
    for i in range(rng.randrange(3)):
        a, by = rng.choice(["Assets", "Assets:Bank", "Liabilities:Card"]), today + DAY * rng.randrange(-90, 500)
        plans.append(f'{start + DAY * rng.randrange(200)} custom "goal" "G{i}" {named(a)} '
                     f"{rng.choice([0, 0, 500, 12000, 20000])}.00 {rng.choice(['USD', 'EUR'])} {by}")
    for name in rng.sample(["Cloud", "News", "视频", "Drive"], rng.randrange(3)):
        subscription(rng, name, start, today, plain, plans)
    rng.shuffle(plans)
    return "\n\n".join(plain) + "\n", "\n\n".join(plans) + "\n", today


PERIODS = {"weekly": ("weekly", 1), "biweekly": ("weekly", 2), "monthly": ("monthly", 1), "quarterly": ("quarterly", 1),
           "half-yearly": ("monthly", 6), "yearly": ("yearly", 1), "10 days": ("daily", 10), "2 months": ("monthly", 2)}


def subscription(rng, name, start, today, plain, plans):
    """Its lines, as Ledger X writes them, and its charges: linked, named, unmarked, paid on top, refunded."""
    link, day = f"sub-{name.lower() if name.isascii() else 'video'}", start + DAY * rng.randrange(60)
    word, n, cur = rng.choice(list(PERIODS)), D(rng.randrange(300, 9000)) / 100, rng.choice(["USD", "EUR"])
    account, funding = "Expenses:Food", rng.choice(["Liabilities:Card", "Assets:Bank"])
    text = f'{day} custom "subscription" "{name}" "{word}" {n} {cur}\n  account: "{account}"\n  funding: "{funding}"\n  link: "{link}"'
    text += f'\n  trial_end: {day + DAY * rng.randrange(40)}' if rng.random() < 0.2 else ""
    text += "\n  variable: TRUE" if rng.random() < 0.2 else ""
    plans.append(text)
    d = day
    for _ in range(40):
        if d > today + DAY * 10:
            break
        r = rng.random()
        if r < 0.75:
            size = n if rng.random() < 0.7 else (n * D(rng.choice(["1.1", "0.85", "1.3"]))).quantize(D("0.01"))
            mark = rng.choice([f" ^{link}"] * 4 + [""])
            meta = f'\n  subscription: "{name}"' if not mark and rng.random() < 0.4 else ""
            when = d + DAY * rng.choice([0, 0, 0, 1, 2, -2, -6])
            plain.append(f'{when} * "{name}"{mark}{meta}\n  {rng.choice([funding, "Liabilities:Card"])}  -{size} {cur}\n  {account}  {size} {cur}')
            if rng.random() < 0.08:
                plain.append(f'{when + DAY} * "More" ^{link}\n  topup: TRUE\n  {funding}  -1.00 {cur}\n  {account}  1.00 {cur}')
            if rng.random() < 0.05:
                plain.append(f'{when + DAY} * "Back" ^{link}\n  {funding}  {size} {cur}\n  {account}  -{size} {cur}')
        elif r < 0.8:
            plans.append(f'{d} custom "subscription" "{name}" "skip"')
        elif r < 0.86:
            plans.append(f'{d + DAY} custom "subscription" "{name}" "{rng.choice(["paused", "cancelled"])}"')
            if rng.random() < 0.6:
                d += DAY * rng.randrange(5, 60)
                n += 1
                plans.append(f'{d} custom "subscription" "{name}" "{word}" {n} {cur}')
                continue
        elif r < 0.9:
            plans.append(f'{d + DAY} custom "subscription" "{name}" "{word}" {n} {cur}\n  next: {d + DAY * rng.randrange(20, 90)}')
        d = nth(d, *PERIODS[word], 1)


def subscriptions(entries) -> list[dict]:
    lines, txns = defaultdict(list), [e for e in entries if isinstance(e, data.Transaction)]
    for e in entries:
        if isinstance(e, data.Custom) and e.type == "subscription":
            lines[e.values[0].value].append(e)
    out = []
    for name, own in lines.items():
        s = {"name": name, "on": False, "next_set": None, "skips": set(), "said": {}, "varies": False}
        for e in own:
            words = [v.value for v in e.values[1:]]
            if len(words) < 2 and "word" not in s:
                continue
            if words == ["skip"]:
                s["skips"].add(e.date)
                continue
            s["said"].update(e.meta)
            if len(words) == 2:
                s |= {"word": PERIODS[words[0]], "amount": words[1], "next_set": e.meta.get("next")}
                if not s["on"]:
                    s |= {"on": True, "since": e.date}
            else:
                s |= {"on": False, "next_set": None}
        link, account = s["said"]["link"], s["said"]["account"]
        s["charges"] = [t for t in txns if link in t.links or t.meta.get("subscription") == name]
        real, funding = [], s["said"]["funding"]
        for t in s["charges"]:
            paid = next(p.units.number for p in t.postings if p.account == account)
            if paid >= 0 and not (t.meta.get("topup") and real):
                real.append(t)
                funding = next(p.account for p in t.postings if p.units.number < 0)
        s["legs"] = [[account, s["amount"]], [funding, data.Amount(-s["amount"].number, s["amount"].currency)]]
        s["first"] = max([s["since"]] + [t.date for t in real])
        s["paid"] = s["first"] if real and real[-1].date >= s["since"] else None
        if s["next_set"] and s["next_set"] > s["first"]:
            s |= {"first": s["next_set"], "paid": None}
        out.append(s)
    return sorted(out, key=lambda s: s["name"])


def subscribed(entries, subs, today, through, used: set) -> list[list]:
    out, txns = [], [e for e in entries if isinstance(e, data.Transaction)]
    for s in subs:
        out += [[t.date, s["name"], "recorded", t, s] for t in s["charges"] if t.date <= through]
        if not s["on"]:
            continue
        day = lambda i: nth(s["first"], *s["word"], i)
        trial = s["said"].get("trial_end")
        open_ = lambda d: d != s["paid"] and d not in s["skips"] and not (trial and d <= trial) and d <= through
        i = 0
        while day(i) <= today:
            i += 1
        k = i
        while day(k) <= through:
            if open_(day(k)):
                out.append([day(k), s["name"], "coming", None, s])
            k += 1
        # each open day up to today is due unless something paid it, the twelve latest at most
        amount = s["amount"]
        for j in range(max(0, i - 12), i):
            if not open_(day(j)):
                continue
            d, best = day(j), None
            for t in txns:
                if id(t) in used or "subscription" in t.meta or any(x.startswith("sub-") for x in t.links):
                    continue
                if t.date < d - DAY * 5 or t.date >= day(j + 1) or (j > 0 and t.date <= day(j - 1)):
                    continue
                if any(p.account == s["legs"][0][0] and p.units.currency == amount.currency
                       and abs(p.units.number - amount.number) <= max(D("0.01"), amount.number / 5) for p in t.postings):
                    if best is None or abs((t.date - d).days) < abs((best.date - d).days):
                        best = t
            if best:
                used.add(id(best))
            out.append([d, s["name"], "matched" if best else "due", best, s])
    return out


def rules_of(entries) -> list[dict]:
    rules, skips = [], []
    for e in entries:
        if not isinstance(e, data.Custom):
            continue
        v = [x.value for x in e.values]
        if e.type == "recurring":
            legs, i = [], 2
            while i < len(v):
                got = v[i + 1] if i + 1 < len(v) and not isinstance(v[i + 1], str) else None
                legs.append([v[i], got])
                i += 2 if got else 1
            for leg in legs:
                if leg[1] is None:
                    cur = next(x for _, x in legs if x).currency
                    leg[1] = data.Amount(-sum(x.number for _, x in legs if x), cur)
            rules.append({"name": v[0], "word": v[1], "first": e.date, "legs": legs, "every": int(e.meta.get("every", 1)),
                          "until": e.meta.get("until"), "payee": e.meta.get("payee"), "varies": e.meta.get("varies", False)})
        elif e.type == "recurring-skip":
            skips.append((v[0], e.date))
    for r in rules:
        r["skips"] = {d for n, d in skips if n == r["name"]}
        r["next"] = min((o["first"] for o in rules if o["name"] == r["name"] and o["first"] > r["first"]), default=None)
    return rules


def all_occurrences(entries, rules, subs, today, through):
    used = {id(t) for s in subs for t in s["charges"]}
    out = occurrences(entries, rules, today, through, used)
    return sorted(out + subscribed(entries, subs, today, through, used), key=lambda o: o[:2])


def occurrences(entries, rules, today, through, taken: set) -> list[list]:
    """[date, name, state, entry, rule]"""
    txns = [e for e in entries if isinstance(e, data.Transaction)]
    marked = {(t.meta["recurring"], t.meta["recurring-date"]): t for t in reversed(txns) if "recurring-date" in t.meta}
    out = []
    for r in rules:
        i = 0
        while (d := nth(r["first"], r["word"], r["every"], i)) <= through:
            i += 1
            if (r["next"] and d >= r["next"]) or (r["until"] and d > r["until"]):
                break
            if d in r["skips"]:
                continue
            t = marked.get((r["name"], d))
            out.append([d, r["name"], "recorded" if t else "due" if d <= today else "coming", t, r])
    out.sort(key=lambda o: o[:2])
    pairs = []
    for i, (d, name, state, _, r) in enumerate(out):
        if state == "recorded":
            continue
        w = 7 if r["word"] in MONTHS else 3 if r["word"] == "weekly" or r["every"] >= 7 else 0
        for j, t in enumerate(txns):
            if "recurring-date" in t.meta or id(t) in taken or abs((t.date - d).days) > w:
                continue
            if r["varies"] and (t.payee != r["payee"] if r["payee"] else t.narration != name):
                continue
            left = list(t.postings)
            for account, amount in r["legs"]:
                hit = next((p for p in left if p.account == account and p.units.currency == amount.currency
                            and (r["varies"] or p.units.number == amount.number)), None)
                if hit is None:
                    break
                left.remove(hit)
            else:
                pairs.append((abs((t.date - d).days), i, j))
    taken |= {id(t) for t in txns if "recurring-date" in t.meta}
    for _, i, j in sorted(pairs):
        if out[i][2] in ("due", "coming") and id(txns[j]) not in taken:
            taken.add(id(txns[j]))
            out[i][2:4] = "matched", txns[j]
    return out


def under(a: str, root: str) -> bool:
    return a == root or a.startswith(root + ":")


def moves(entries, occ, today):
    for e in entries:
        if isinstance(e, data.Transaction):
            for p in e.postings:
                yield e.date, p.account, p.units
    for d, _, state, _, r in occ:
        if state in ("due", "coming"):
            for account, amount in r["legs"]:
                yield max(d, today + DAY), account, amount


def forecast(entries, occ, today, until):
    budgets, _ = parse_budgets([e for e in entries if isinstance(e, data.Custom)], END_OF_YEAR)
    top = [a for a in budgets if under(a, "Expenses") and not any(b != a and under(a, b) for b in budgets)]
    all_moves = list(moves(entries, occ, today))
    days = [today]
    d = month_end(today)
    while d < until:
        if d > today:
            days.append(d)
        d = month_end(d + DAY)
    days += [until] if until > today else []
    allowed = defaultdict(D)
    for day in days:
        accounts = defaultdict(D)
        for d, a, u in all_moves:
            if d <= day and a.split(":")[0] in ("Assets", "Liabilities"):
                accounts[a, u.currency] += u.number
        if day > today:
            for a in top:
                for cur, n in calculate_budget_children(budgets, a, day.replace(day=1), day + DAY).items():
                    left = n - sum((u.number for d, b, u in all_moves
                                    if day.replace(day=1) <= d <= day and under(b, a) and u.currency == cur), D())
                    if left > 0:
                        allowed[cur] += left.quantize(D("0.01"), ROUND_HALF_EVEN)
        total = defaultdict(D)
        for (_, cur), n in accounts.items():
            total[cur] += n
        yield day, dict(total), dict(allowed), {k: v for k, v in accounts.items() if v}


def goals(entries, occ, today):
    m = list(moves(entries, occ, today))
    for e in entries:
        if not isinstance(e, data.Custom) or e.type != "goal":
            continue
        name, account, target, by = (x.value for x in e.values)

        def at(keep):
            return sum((u.number for d, a, u in m if keep(d) and under(a, account) and u.currency == target.currency), D())
        start, now, expected = at(lambda d: d < e.date), at(lambda d: d <= today), at(lambda d: d <= max(by, today))
        up = target.number >= start
        reached = now >= target.number if up else now <= target.number
        percent = 100 if reached else 0 if target.number == start else min(99, max(0, int(((now - start) / (target.number - start) * 100).quantize(D(1), ROUND_DOWN))))
        monthly = None
        if not reached and by > today:
            months = (by.year - today.year) * 12 + by.month - today.month + 1
            monthly = ((target.number - now) / months).quantize(D("0.01"), ROUND_HALF_EVEN)
        yield name, start, now, expected, percent, monthly


def run(adzuki: str, *args) -> tuple[int, str, str]:
    r = subprocess.run([adzuki, "plan", *map(str, args)], capture_output=True, text=True)
    return r.returncode, r.stdout, r.stderr


def shape(e):
    skip = ("filename", "lineno", "__tolerances__")
    clean = {k: v for k, v in e.meta.items() if k not in skip}
    e = e._replace(meta=clean)
    if isinstance(e, data.Transaction):
        e = e._replace(postings=[p._replace(meta=None) for p in e.postings])
    return e


def case(job: tuple[str, int, int]) -> tuple[int, str | None, dict]:
    adzuki, seed, i = job
    rng = random.Random(f"{seed}-{i}")
    plain, plans, today = make(rng)
    seen = defaultdict(int)
    with tempfile.TemporaryDirectory() as tmp:
        f, g = Path(tmp).resolve() / "main.beancount", Path(tmp).resolve() / "plain.beancount"
        f.write_text(plans + "\n" + plain)
        g.write_text(plain)

        def bad(what, *details):
            text = "\n".join(str(x) for x in details)
            return i, f"case {i}, today {today}: {what}\n{text}\n--- ledger\n{f.read_text()}", seen
        entries, errors, _ = loader.load_file(str(f))
        without, _, _ = loader.load_file(str(g))
        if errors:
            return bad("Beancount's errors", errors)
        key = lambda e: (e.date, repr(e))
        rest = sorted((shape(e) for e in entries if not isinstance(e, data.Custom)), key=key)
        if rest != sorted((shape(e) for e in without), key=key):
            return bad("the plans change other entries")

        rules, subs = rules_of(entries), subscriptions(entries)
        through = today + DAY * rng.choice([0, 45, 400])
        occ = all_occurrences(entries, rules, subs, today, through)
        code, out, err = run(adzuki, "due", f, "--today", today, "--through", through, "--all", "--json")
        if code or err:
            return bad("due fails", err)
        got = [(o["date"], o["name"], o["state"], o["entry"]) for o in json.loads(out)]
        want = [(str(d), n, s, t and f"{f}:{t.meta['lineno']}") for d, n, s, t, _ in occ]
        for o in occ:
            seen[("subscribed " if "charges" in o[4] else "") + o[2]] += 1
        if got != want:
            return bad("occurrences", *(f"- {a}\n+ {b}" for a, b in zip(want, got) if a != b), len(want), len(got))

        until = today + DAY * rng.randrange(1, 420)
        occ = all_occurrences(entries, rules, subs, today, until)
        _, out, _ = run(adzuki, "forecast", f, "--today", today, "--until", until, "--json")
        got = [(p["date"], {c: D(n) for c, n in p["total"].items() if D(n)}, {c: D(n) for c, n in p["budgeted"].items()},
                {(a, c): D(n) for a, n, c in p["accounts"]}) for p in json.loads(out)]
        want = [(str(d), {c: n for c, n in t.items() if n}, b, a) for d, t, b, a in forecast(entries, occ, today, until)]
        seen["points"] += len(want)
        seen["budgeted"] += sum(bool(w[2]) for w in want)
        if got != want:
            return bad("forecast", *(f"- {a}\n+ {b}" for a, b in zip(want, got) if a != b), len(want), len(got))

        last = max([e.values[3].value for e in entries if isinstance(e, data.Custom) and e.type == "goal"] + [today])
        want = list(goals(entries, all_occurrences(entries, rules, subs, today, last), today))
        _, out, _ = run(adzuki, "goals", f, "--today", today, "--json")
        got = [(x["name"], D(x["start"]), D(x["now"]), D(x["expected"]), x["percent"], x["monthly"] and D(x["monthly"]))
               for x in json.loads(out)]
        seen["goals"] += len(want)
        if got != want:
            return bad("goals", want, got)

        code, _, err = run(adzuki, "due", f, "--today", today, "--write")
        if code:
            return bad("--write fails", err)
        after, errors, _ = loader.load_file(str(f))
        new = sum(isinstance(e, data.Transaction) for e in after) - sum(isinstance(e, data.Transaction) for e in entries)
        due = sum(o[2] == "due" for o in all_occurrences(entries, rules, subs, today, today))
        _, out, _ = run(adzuki, "due", f, "--today", today, "--json")
        if errors or new != due or json.loads(out):
            return bad("after --write", errors, f"{new} written, {due} due", out)
        seen["written"] += new
    return i, None, seen


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("adzuki")
    ap.add_argument("cases", nargs="?", type=int, default=300)
    ap.add_argument("--seed", type=int, default=1)
    a = ap.parse_args()
    adzuki = str(Path(a.adzuki).resolve())
    total, failed = defaultdict(int), []
    with ProcessPoolExecutor(max_workers=4) as pool:
        for _, problem, seen in pool.map(case, ((adzuki, a.seed, i) for i in range(a.cases)), chunksize=8):
            if problem:
                failed.append(problem)
            for k, v in seen.items():
                total[k] += v
    for p in failed[:3]:
        print(p)
    print(f"{a.cases} ledgers, {len(failed)} differ; " + ", ".join(f"{v} {k}" for k, v in sorted(total.items())))
    # a check that met none of something checks nothing about it
    missing = {"recorded", "matched", "due", "coming", "budgeted", "goals", "written",
               "subscribed recorded", "subscribed matched", "subscribed due", "subscribed coming"} - {k for k, v in total.items() if v}
    if missing and a.cases >= 100:
        print("never met:", ", ".join(sorted(missing)))
    return bool(failed or (missing and a.cases >= 100))


if __name__ == "__main__":
    sys.exit(main())
