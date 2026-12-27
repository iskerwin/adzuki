"""Check payslips: what Rava keeps of them in ledger-x.json, what a month's form begins with, the transaction it
writes, and the sums of each year.

  uv run pay_diff.py ADZUKI [CASES] [--seed N]

For each random fictional ledger: payslips are set, changed and taken away, and each has every key Ledger X needs with
unknown ones kept; months are entered, right and wrong. Beancount then finds no error, and the one new transaction is
what an independent adding up of the payslip gives.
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
from collections import Counter, defaultdict
from concurrent.futures import ThreadPoolExecutor
from decimal import Decimal
from pathlib import Path

from beancount import loader
from beancount.core import data

from shared_diff import Rava

D = Decimal
BASE, BONUS, OFF = "Income:Salary:Base", "Income:Salary:Bonus", "Income:Salary:Deduction"
TAX, FUND, OWED = "Expenses:Government:IncomeTax", "Expenses:Fund", "Assets:Receivable:Employer"
OPEN = ["Assets:Bank", "Assets:Cash", BASE, OFF, TAX, FUND]
NEW = ["Income:Salary:Meal", BONUS]
FIRMS = ["Co", '星 "河"']


def typed(rng: random.Random, n: Decimal) -> str:
    a = D(rng.randrange(1, 100))
    return rng.choice([str(n), f"{n:,.2f}", f"{n + a}-{a}"])


def slip(rng: random.Random, employer: str, slug: str) -> dict:
    items = [("Base", BASE, False), ("Bonus", BONUS, False), ("Meal", rng.choice([BASE, "Income:Salary:Meal", "Income:Salary:Other"]), False),
             ("Leave", OFF, True), ("Tax", TAX, True), ("Fund", FUND, True)]
    items = [items[0], *rng.sample(items[1:], rng.randrange(0, 6))]
    rng.shuffle(items)
    usual = rng.random() < 0.5
    some = lambda: D(rng.randrange(1, 90000)) / 100
    return {"employer": employer, "slug": slug, "account": rng.choice(["", "Assets:Cash"]),
            "items": [{"name": n, "account": a, "deduct": d} | ({"amount": some()} if usual and rng.random() < 0.7 else {}) for n, a, d in items]}


def last(entries, slip):
    employer, earned = slip["employer"], {i["account"] for i in slip["items"] if not i["deduct"]}
    pays = [t for t in entries if isinstance(t, data.Transaction) and t.payee == employer
            and any(x.startswith("salary-") for x in t.links) and {p.account for p in t.postings} != {"Income:Salary:Other", "Assets:Receivable:Employer"} and any(p.account in earned and p.units.number < 0 for p in t.postings)]
    return pays[-1] if pays else None


def begins(t: dict, had) -> dict[str, str]:
    """What each item's field starts with."""
    out = {i["name"]: f"{i['amount']:.2f}" if "amount" in i else "" for i in t["items"]}
    if any(out.values()) or had is None:
        return out
    if kept := had.meta.get("payslip_items"):
        now = dict(x.rsplit(" ", 1) for x in kept.split("; "))
        return {n: now.get(n, "") for n in out}
    seen = set()
    for i in t["items"]:
        n = abs(sum((p.units.number for p in had.postings if p.account == i["account"]), D(0)))
        if i["account"] not in seen and n:
            out[i["name"]] = f"{n:.2f}"
        seen.add(i["account"])
    return out


def years(entries) -> dict[str, tuple[int, Decimal, Decimal]]:
    """Months paid, what was earned, and what was left, by year."""
    months, gross, net = defaultdict(set), defaultdict(D), defaultdict(D)
    for t in entries:
        for p in t.postings if isinstance(t, data.Transaction) else []:
            y = str(t.date.year)
            if p.account.startswith("Income:Salary:"):
                months[y].add(t.date.month)
                gross[y] -= p.units.number if p.account != OFF else 0
                net[y] -= p.units.number
            elif p.account == TAX:
                net[y] -= p.units.number
    return {y: (len(months[y]), gross[y], net[y]) for y in {*months, *net}}


def number(s: str) -> Decimal:
    s = html.unescape(re.sub(r"<[^>]*>", " ", s)).replace("−", "-")
    found = re.findall(r"-?[\d,]+\.\d+", s)
    return D(found[-1].replace(",", "")) if found else D(0)


def case(job: tuple[str, int]) -> tuple[list[str], Counter]:
    adzuki, seed = job
    rng, wrong, did = random.Random(seed), [], Counter()
    with tempfile.TemporaryDirectory() as t:
        main, file = Path(t).resolve() / "main.beancount", Path(t).resolve() / "ledger-x.json"
        opens = [*OPEN, *([OWED] if rng.random() < 0.5 else []), *([BONUS] if rng.random() < 0.5 else [])]
        main.write_text('option "operating_currency" "CNY"\n' + "".join(f"2020-01-01 open {a}\n" for a in opens)
                        + '\n2025-05-05 * "Tax office" "own"\n  ' + TAX + "  12.50 CNY\n  Assets:Bank\n")
        file.write_text('{\n  "later" : 1.50\n}\n')
        kept: list[dict] = []
        rava = Rava(adzuki, main)
        bad = lambda s: wrong.append(f"seed {seed}: {s}")
        try:
            for _ in range(14):
                r = rng.random()
                if r < 0.35 or not kept:
                    was = rng.choice([*kept, None, None]) if kept else None
                    free = [f for f in FIRMS if not any(k["employer"] == f and k is not was for k in kept)]
                    if not free:
                        continue
                    new = slip(rng, rng.choice(free), rng.choice(["co", "x-2"]))
                    ask = {**new, "items": [{**i, "amount": typed(rng, i["amount"]) if "amount" in i else ""} for i in new["items"]]}
                    status, said = rava.post("/edit/settings", {"changes": [{"do": "payslip", "group": was["employer"] if was else "", "slip": ask}]})
                    if status != 200:
                        bad(f"payslip {ask} -> {status} {said}")
                        break
                    if was:
                        # what isn't known here stays, on the payslip and on its items
                        extra = {i["name"]: i["mark"] for i in was["items"] if "mark" in i}
                        new = {k: v for k, v in was.items() if k not in new} | new
                        new["items"] = [i | ({"mark": extra[i["name"]]} if i["name"] in extra else {}) for i in new["items"]]
                        kept[kept.index(was)] = new
                    else:
                        kept.append(new)
                    did["set"] += 1
                elif r < 0.5 and (open_ := re.search(r'data-wages data-link="([^"]*)" data-owed="([^"]*)" data-currency="([^"]*)"', rava.get("/people/"))):
                    # settled later: neither is pay
                    link, owed, cur = open_.groups()
                    off = rng.random() < 0.6
                    status, said = rava.post("/edit/wages", {"link": link, "currency": cur, "owed": owed, "date": "2026-12-28", "off": off,
                                                             "account": "Income:Salary:Other" if off else "Assets:Bank"})
                    if status != 200:
                        bad(f"settling {link} {owed}: {status} {said}")
                        break
                    did["written off" if off else "settled"] += 1
                elif r < 0.57:
                    gone = rng.choice(kept)
                    rava.post("/edit/settings", {"changes": [{"do": "payslip-remove", "group": gone["employer"]}]})
                    kept.remove(gone)
                    did["removed"] += 1
                else:
                    entries, _, _ = loader.load_file(str(main))
                    of = rng.choice(kept)
                    had = last(entries, of)
                    page = rava.get("/people/")
                    name = html.escape(of["employer"], quote=True)
                    forms = {html.unescape(m[1]): m[2] for m in re.finditer(r'<form class="record"[^>]*data-employer="([^"]*)">(.*?)</form>', page, re.S)}
                    form = forms.get(of["employer"], "")
                    shown = {html.unescape(m[1]): m[2] for m in re.finditer(r'data-item="([^"]*)"[^>]*? value="([^"]*)"', form)}
                    if shown != begins(of, had):
                        bad(f"{name} begins with {shown}, not {begins(of, had)}")
                        break
                    month = f"{rng.choice([2025, 2026])}-{rng.randrange(1, 13):02}"
                    values = {i["name"]: D(rng.randrange(1, 100000 if not i["deduct"] else 9000)) / 100 for i in of["items"] if rng.random() < 0.8}
                    gross = sum((values.get(i["name"], D(0)) for i in of["items"] if not i["deduct"]), D(0))
                    net = gross - sum((values.get(i["name"], D(0)) for i in of["items"] if i["deduct"]), D(0))
                    got = rng.choice([None, None, D(0), net - 1, net + 5]) if net > 1 else None
                    days = rng.choice(["", "21"])
                    body = {"employer": of["employer"], "month": month, "date": f"{month}-10", "days": days, "account": "Assets:Bank",
                            "received": "" if got is None else str(got), "values": {k: typed(rng, v) for k, v in values.items()}}
                    link = f"salary-{of['slug']}-{month.replace('-', '')}"
                    there = any(isinstance(x, data.Transaction) and link in x.links for x in entries)
                    before = main.read_bytes()
                    status, said = rava.post("/edit/payslip", body)
                    if gross <= 0 or net < 0:
                        did["no pay"] += 1
                        if status != 400 or main.read_bytes() != before:
                            bad(f"{body} -> {status} {said}")
                        continue
                    if there:
                        did["twice"] += 1
                        if status != 422 or not said.get("twice") or main.read_bytes() != before:
                            bad(f"{body} a second time -> {status} {said}")
                            break
                        status, said = rava.post("/edit/payslip", {**body, "twice": True})
                    date = datetime.date.fromisoformat(f"{month}-10")
                    late = {x.account for x in entries if isinstance(x, data.Open) and x.date > date}
                    if late & ({i["account"] for i in of["items"] if values.get(i["name"])} | ({OWED} if got not in (None, net) else set())):
                        # an account a later month opened
                        did["not open yet"] += 1
                        if status != 422 or main.read_bytes() != before:
                            bad(f"{body} -> {status} {said}")
                        continue
                    if status != 200:
                        bad(f"{body} -> {status} {said}")
                        break
                    now, errors, _ = loader.load_file(str(main))
                    key = lambda x: (x.date, x.payee, x.narration, sorted((p.account, p.units.number) for p in x.postings), x.meta.get("payslip_items"), x.meta.get("payslip_days"))
                    txns = lambda all: [key(x) for x in all if isinstance(x, data.Transaction)]
                    new = list(txns(now))
                    for x in txns(entries):
                        if x in new:
                            new.remove(x)
                    sums: dict = {}
                    for i in of["items"]:
                        if n := values.get(i["name"]):
                            sums[i["account"]] = sums.get(i["account"], D(0)) + (n if i["deduct"] else -n)
                    used = [i for i in of["items"] if i["name"] in values]
                    received = net if got is None else got
                    sums |= {OWED: net - received, "Assets:Bank": received}
                    items = "; ".join(f"{i['name']} {values[i['name']]:.2f}" for i in used) if len({i["account"] for i in used}) < len(used) else None
                    want = (date, of["employer"], new[0][2] if new else "", sorted((a, n) for a, n in sums.items() if n), items, D(21) if days else None)
                    if errors or new != [want] or month not in want[2]:
                        bad(f"{body}\n  wrote {new}\n  not {want}\n  {errors[:2]}")
                        break
                    did["paid"] += 1
                    did["short or over"] += received != net
                # the file has each payslip whole, and nothing else changed
                now = json.loads(file.read_text(), parse_float=D, parse_int=D)
                want = {"later": D("1.5")} | ({"payslips": kept} if kept else {})
                if now != want:
                    bad(f"{now}\n  not {want}")
                    break
                if kept and rng.random() < 0.3:
                    # a later Ledger X's own keys
                    kept[0]["later"] = "x"
                    kept[0]["items"][0]["mark"] = "y"
                    file.write_text(json.dumps(want, default=float, ensure_ascii=False))
                    kept = json.loads(file.read_text(), parse_float=D, parse_int=D)["payslips"]
            page = rava.get("/people/")
            shown = {}
            for m in re.finditer(r'<details class="person year" data-year="(\d+)">(.*?)</details>', page, re.S):
                rows = re.findall(r"<tr>.*?</tr>", m[2], re.S)
                shown[m[1]] = (int(re.search(r"×(\d+)", m[2])[1]), number(m[2].split("</summary>")[0]), number(rows[-1]) if rows and ">Net<" in rows[-1] else D(0))
            entries, _, _ = loader.load_file(str(main))
            if shown != years(entries):
                bad(f"years {shown}, not {years(entries)}")
        finally:
            rava.p.kill()
            rava.p.wait()
    return wrong, did


def main() -> int:
    a = argparse.ArgumentParser()
    a.add_argument("adzuki")
    a.add_argument("cases", nargs="?", type=int, default=100)
    a.add_argument("--seed", type=int, default=1)
    o = a.parse_args()
    adzuki = str(Path(o.adzuki).resolve())
    with ThreadPoolExecutor(6) as pool:
        got = list(pool.map(case, [(adzuki, o.seed + i) for i in range(o.cases)]))
    wrong, did = [w for ws, _ in got for w in ws], sum((c for _, c in got), Counter())
    print(*wrong[:3], sep="\n")
    print(f"{o.cases} ledgers, {len(wrong)} wrong; " + ", ".join(f"{n} {k}" for k, n in sorted(did.items())))
    return bool(wrong)


if __name__ == "__main__":
    sys.exit(main())
