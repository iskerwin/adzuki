"""Check what Rava's planning page writes of subscriptions and budgets, on random fictional ledgers.

  uv run subs_diff.py ADZUKI [CASES] [--seed N]

Each case is a run of changes: subscriptions added with their charges, changed, paused, taken up again, cancelled, a day
skipped, charges joined or said to be on top, subscriptions deleted; budgets set, changed and stopped. After each one
Beancount loads the ledger without an error, an independent reading by the rules in docs/planning.md gives what was
asked and nothing else changed, the page says the same, and undone the files are as they were, byte for byte. What
doesn't fit writes nothing.
"""

from __future__ import annotations

import argparse
import copy
import datetime
import html
import json
import random
import re
import sys
import tempfile
from collections import defaultdict
from concurrent.futures import ProcessPoolExecutor
from decimal import Decimal
from pathlib import Path

from beancount import loader
from beancount.core import data
from dues_diff import Rava

D = Decimal
DAY = datetime.timedelta(days=1)
EVERY = {"weekly": "weekly", "2 weeks": "2 weeks", "monthly": "monthly", "2 months": "2 months", "quarterly": "quarterly", "3 months": "quarterly",
         "half-yearly": "half-yearly", "6 months": "half-yearly", "yearly": "yearly", "annual": "yearly", "5 weeks": "5 weeks", "2 years": "2 years"}
NAMES = ["iCloud", "视频会员", 'The "Paper"', "Gym & Pool", "Music"]
TO = ["Expenses:Sub", "Expenses:Sub:Video", "Expenses:Food"]
FROM = ["Assets:Bank", "Liabilities:Card"]


def day_of(v):
    if isinstance(v, datetime.date):
        return v
    try:
        return datetime.date.fromisoformat(v)
    except (TypeError, ValueError):
        return None


def reading(entries):
    """Subscriptions by name, and budgets by account and currency, as the lines say."""
    subs, meta, budgets = {}, defaultdict(dict), defaultdict(dict)
    lines = [e for e in entries if isinstance(e, data.Custom)]
    for e in sorted(lines, key=lambda e: (e.date, e.meta["lineno"])):
        v = [x.value for x in e.values]
        if e.type == "budget":
            budgets[v[0], v[2].currency][e.date] = (v[1], v[2].number)
        if e.type != "subscription":
            continue
        name = v[0]
        every = next((EVERY[x] for x in v[1:] if isinstance(x, str) and x in EVERY), None)
        amount = next((x for x in v[1:] if isinstance(x, data.Amount)), None)
        word = next((x for x in v[1:] if isinstance(x, str) and x not in EVERY), None)
        if every and amount:
            s = subs.setdefault(name, {"skips": set(), "lines": 0})
            s |= {"every": every, "n": amount.number, "c": amount.currency, "status": e.meta.get("status", "active"), "next": day_of(e.meta.get("next"))}
        elif name not in subs:
            continue
        else:
            s = subs[name]
            if word == "skip":
                s["skips"].add(e.date)
            else:
                s["status"], s["next"] = word, None
        s["lines"] += 1
        meta[name] |= {k: x for k, x in e.meta.items() if k not in ("filename", "lineno")}
        m = meta[name]
        s |= {"account": m.get("account", ""), "funding": m.get("funding", ""), "payee": m.get("payee", ""), "trial": day_of(m.get("trial_end")),
              "manual": m.get("renew") == "manual", "varies": m.get("variable") in (True, "TRUE"), "link": m.get("link", "")}
    for s in subs.values():
        s["charges"], s["topups"] = [], []
        for e in entries:
            if isinstance(e, data.Transaction) and s["link"] in e.links:
                s["charges"].append((e.date, e.narration))
                if e.meta.get("topup") is True and len(s["charges"]) > 1:
                    s["topups"].append((e.date, e.narration))
    return subs, {k: v for k, v in budgets.items()}


def quote(s):
    return '"' + s.replace("\\", "\\\\").replace('"', '\\"') + '"'


def make(rng, today):
    first = "\n".join(f"2020-01-01 open {a}" for a in TO + FROM)
    out, n = ['option "operating_currency" "CNY"', first], 0
    for name in rng.sample(NAMES, rng.randrange(0, 3)):
        start = today - DAY * rng.randrange(30, 400)
        to, link = rng.choice(TO), f"sub-own{n}"
        n += 1
        head = f'{start} custom "subscription" {quote(name)} "{rng.choice(["monthly", "2 months", "5 weeks", "6 months", "annual"])}"  {rng.randrange(5, 90)}.00 CNY' + rng.choice(["", " ; mine"])
        more = rng.choice(["", "\n  ; a note", "\n  renew: \"manual\"", "\n  variable: TRUE", f"\n  payee: {quote(name)}", f"\n  trial_end: {start + DAY * 7}"])
        out.append(f"{head}\n  account: \"{to}\"\n  funding: \"{rng.choice(FROM)}\"\n  link: \"{link}\"{more}")
        for k in range(rng.randrange(0, 5)):
            out.append(f'{start + DAY * 30 * k} * {quote(name)} "charge {n} {k}" ^{link}\n  {to}  {rng.randrange(5, 90)}.00 CNY\n  {rng.choice(FROM)}')
        if rng.random() < 0.3:
            out.append(f'{start + DAY * 20} custom "subscription" {quote(name)} "paused"')
    for k in range(5):
        out.append(f'{today - DAY * rng.randrange(1, 200)} * "Shop" "loose {k}"\n  {rng.choice(TO)}  {rng.randrange(5, 90)}.00 CNY ; x\n  {rng.choice(FROM)}')
    if rng.random() < 0.5:
        out.append(f'2024-01-01 custom "budget" {rng.choice(TO)} "monthly" 900.00 CNY ; old')
    parts = [out[:2], []]
    for x in out[2:]:
        parts[rng.randrange(2)].append(x)
    return "\n\n".join(['include "more.beancount"', *parts[0]]) + "\n", "\n\n".join(parts[1]) + "\n"


def page(rava):
    p = rava.get("/planning/")
    limits = p.index('<section class="card whole subs limits"')
    subs, budgets = {}, {}
    for m in re.finditer(r'<details class="sub" data-name="([^"]*)" data-seen="([^"]*)" data-next="([^"]*)">\s*<summary>(.*?)</summary>(.*?)(?=<details class="sub"|<details class="adding")', p[:limits], re.S):
        n, c = re.search(r'data-n="([^"]*)" data-currency="([^"]*)"', m[4]).groups()
        rows = re.findall(r'<tr data-id="(\d+)" data-was="(\w+)"><td class="date">(\S+?)</td>.*?(?:data-on="(\w+)")?>[^<]*(?:</button>)?</td></tr>', m[5])
        rows = [(a, b, d, "true" in t, "false" in t) for a, b, d, t in rows]
        subs[html.unescape(m[1])] = {"seen": m[2], "next": m[3], "n": D(n), "c": c, "state": re.search(r'class="who">.*?</span>', m[4], re.S)[0], "rows": rows}
    for m in re.finditer(r'<details class="sub" data-seen="([^"]*)" data-account="([^"]*)" data-currency="([^"]*)">\s*<summary>.*?data-n="([^"]*)"', p[limits:], re.S):
        budgets[m[2], m[3]] = (m[1], D(m[4]))
    return subs, budgets


def step(rng, rava, today, state, entries):
    """One change: what is asked, and what the ledger should then say; None when it should be refused."""
    subs, budgets = copy.deepcopy(state)
    seen, limits = page(rava)
    act = rng.choice(["new", "change", "change", "change", "pause", "cancel", "skip", "topup", "join", "delete", "budget", "budget", "stop"])
    if act in ("budget", "stop"):
        a = rng.choice(TO)
        key, day = (a, "CNY"), rng.choice([today, today.replace(day=1), today - DAY * 40, today + DAY * 20])
        new = act == "budget" and rng.random() < 0.5
        if act == "stop" and key not in limits:
            return None
        n, every = (D(0) if act == "stop" else D(rng.randrange(1, 900))), rng.choice(["monthly", "yearly", "weekly"])
        body = {"do": "new" if new else "", "stop": act == "stop", "account": a, "currency": "CNY", "amount": str(n or 5), "every": every, "date": str(day)}
        body["seen"] = limits[key][0] if key in limits else ""
        had = budgets.get(key, {})
        fits = (day not in had or had[day][1] == 0) if new else key in limits or not had
        fits = fits and not any(day < d <= today for d in had)
        budgets.setdefault(key, {})[day] = (every, n)
        return "/edit/budget", body, (subs, budgets) if fits else None
    if act == "new":
        name = rng.choice([*NAMES, *(f"Other {k}" for k in range(3))])
        start = today - DAY * rng.randrange(0, 90)
        every, to, by = rng.choice(["monthly", "2 months", "yearly"]), rng.choice(TO), rng.choice(FROM)
        varies, manual, payee, trial = rng.random() < 0.3, rng.random() < 0.3, rng.choice(["", "Shop"]), rng.choice([None, start + DAY * 9])
        n = D(rng.randrange(1, 9000)) / 100
        taken = {x["link"] for x in subs.values()}
        free = [e for e in entries if isinstance(e, data.Transaction) and not e.links & taken ]
        ids = {}
        for e in rng.sample(free, min(len(free), rng.randrange(0, 3))):
            ids[e.date, e.narration] = loose(rava, e)
        body = {"do": "new", "name": name, "every": every, "amount": str(n), "currency": "cny", "account": to, "funding": by, "payee": payee, "date": str(start),
                "trial": str(trial or ""), "varies": varies, "manual": manual, "next": "", "entries": list(ids.values())}
        want = {"skips": set(), "lines": 1, "every": every, "n": n, "c": "CNY", "status": "active", "next": None, "account": to, "funding": by, "payee": payee, "trial": trial,
                "manual": manual, "varies": varies, "link": None, "charges": sorted(ids), "topups": []}
        fits = name not in subs
        subs[name] = want
        return "/edit/subscription", body, (subs, budgets) if fits else None
    if not subs:
        return None
    name = rng.choice(list(subs))
    s, mine = subs[name], seen[name]
    body = {"do": act, "name": name, "seen": mine["seen"]}
    last = max(e.date for e in entries if isinstance(e, data.Custom) and e.type == "subscription" and e.values[0].value == name and all(x.value != "skip" for x in e.values[1:]))
    if act in ("change", "pause", "cancel"):
        day = rng.choice([last, last + DAY, max(today, last), last - DAY])
        body["date"], fits = str(day), day >= last
        same_day = any(isinstance(e, data.Custom) and e.type == "subscription" and e.values[0].value == name and e.date == day == last for e in entries)
        if act != "change":
            to = "paused" if act == "pause" else "cancelled"
            fits = fits and s["status"] != to
            s |= {"status": to, "next": None, "lines": s["lines"] + 1}
            return "/edit/subscription", body, (subs, budgets) if fits else None
        before = copy.deepcopy(s)
        for k in rng.sample(["every", "amount", "account", "funding", "payee", "trial", "manual", "varies", "next"], rng.randrange(0, 4)):
            if k in ("manual", "varies"):
                s[k] = body[k] = rng.random() < 0.5
            elif k == "every":
                s[k] = body[k] = rng.choice(["monthly", "quarterly", "2 months"])
            elif k == "amount":
                s["n"] = D(rng.randrange(1, 9000)) / 100
                body[k] = str(s["n"])
            elif k == "payee":
                s[k] = body[k] = rng.choice(["", "Shop", 'A "b"'])
            elif k in ("account", "funding"):
                s[k] = body[k] = rng.choice(TO if k == "account" else FROM)
            else:
                s[k] = rng.choice([None, day + DAY * 12])
                body[k] = str(s[k] or "")
        if s["next"] and s["next"] <= day:
            s["next"] = None
        s["status"] = "active"
        if s == before:
            fits = False
        s["lines"] += not same_day
        return "/edit/subscription", body, (subs, budgets) if fits else None
    if act == "skip":
        body["next"] = mine["next"]
        if not mine["next"]:
            return "/edit/subscription", body, None
        s["skips"].add(datetime.date.fromisoformat(mine["next"]))
        s["lines"] += 1
        return "/edit/subscription", body, (subs, budgets)
    if act == "topup":
        can = [r for r in mine["rows"] if r[3] or r[4]]
        if not can:
            return None
        i, was, day, on, _ = rng.choice(can)
        body |= {"id": i, "was": was, "on": on}
        all_of = [e for e in entries if isinstance(e, data.Transaction) and s["link"] in e.links and str(e.date) == day]
        if len(all_of) != 1:
            return None
        at = (all_of[0].date, all_of[0].narration)
        s["topups"] = sorted([*s["topups"], at]) if on else [x for x in s["topups"] if x != at]
        return "/edit/subscription", body, (subs, budgets)
    if act == "join":
        free = [e for e in entries if isinstance(e, data.Transaction) and not e.links & {x["link"] for x in subs.values()}]
        if not free:
            return None
        e = rng.choice(free)
        body |= loose(rava, e)
        s["charges"] = sorted([*s["charges"], (e.date, e.narration)])
        return "/edit/subscription", body, (subs, budgets)
    body["unlink"] = rng.random() < 0.5
    del subs[name]
    return "/edit/subscription", body, (subs, budgets)


def loose(rava, e):
    """The id and mark of a transaction, by its narration."""
    p = rava.get("/journal/")
    for i in re.findall(r'/entry/(\d+)/', p):
        q = rava.get(f"/entry/{i}/")
        if f'"{e.narration}"' in html.unescape(re.search(r"<textarea.*?</textarea>", q, re.S)[0]):
            return {"id": i, "was": re.search(r'data-was="(\w+)"', q)[1]}
    raise AssertionError(f"no {e.narration} in the journal")


def others(entries):
    """What a change must leave: all but the links and the plans' lines."""
    left = [e for e in entries if not isinstance(e, data.Custom)]
    return sorted(repr((type(e).__name__, e.date, getattr(e, "narration", ""), [(p.account, p.units) for p in getattr(e, "postings", [])])) for e in left)


def case(job):
    adzuki, seed, i = job
    rng, today, did = random.Random(f"{seed}-{i}"), datetime.date.today(), defaultdict(int)
    with tempfile.TemporaryDirectory() as tmp:
        f = Path(tmp).resolve() / "main.beancount"
        g = f.with_name("more.beancount")
        ending = rng.choice(["\n", "\n", "\r\n"])
        for path, t in zip([f, g], make(rng, today)):
            path.write_bytes(t.replace("\n", ending).encode())
        if rng.random() < 0.5:
            f.with_name("ledger-x.json").write_text("{}")
        whole = lambda: {p.name: p.read_bytes() for p in f.parent.rglob("*") if p.is_file()}
        rava, what = Rava(adzuki, f), "start"
        try:
            for _ in range(14):
                entries, errors, _ = loader.load_file(str(f))
                assert not errors, errors
                state = reading(entries)
                seen, limits = page(rava)
                assert set(seen) == set(state[0]), (set(seen), set(state[0]))
                for name, s in state[0].items():
                    x = seen[name]
                    assert (x["n"], x["c"]) == (s["n"], s["c"]), (name, x, s)
                    assert ("<small>" in x["state"]) == (s["status"] != "active"), (name, x, s)
                    assert not x["next"] or datetime.date.fromisoformat(x["next"]) not in s["skips"], (name, x, s)
                for (a, c), all_of in state[1].items():
                    now = [v for d, v in sorted(all_of.items()) if d <= today]
                    if now and now[-1][1]:
                        assert limits[a, c][1] == now[-1][1], (a, limits, all_of)
                asked = step(rng, rava, today, state, entries)
                if not asked:
                    continue
                path, body, want = asked
                what, before = json.dumps([path, body], ensure_ascii=False), whole()
                status, r = rava.post(path, body | {"force": True})
                name = body.get("do") or ("stop" if body.get("stop") else "budget")
                if want is None:
                    assert status != 200 and whole() == before, ("should be refused", status, r)
                    did[f"{name} refused"] += 1
                    continue
                assert status == 200, (status, r)
                after, errors, _ = loader.load_file(str(f))
                assert not errors, errors
                got = reading(after)
                if name == "new" and "name" in body:
                    link = got[0][body["name"]]["link"]
                    assert link.startswith("sub-") and all(link != x["link"] for x in state[0].values()), link
                    w = want[0][body["name"]]
                    w["link"] = link
                    # a deleted one of that name may have left it on its charges
                    left = [e for e in entries if isinstance(e, data.Transaction) and link in e.links]
                    w["charges"] = sorted({*w["charges"], *((e.date, e.narration) for e in left)})
                    w["topups"] = [(e.date, e.narration) for e in after if isinstance(e, data.Transaction) and link in e.links and e.meta.get("topup") is True and (e.date, e.narration) != w["charges"][0]]
                assert got == want, ("read", got, "wanted", want)
                assert others(after) == others(entries), "something else changed"
                if path == "/edit/budget" and body["date"] <= str(today):
                    now = page(rava)[1].get((body["account"], "CNY"))
                    left = any(n for d, (_, n) in got[1][body["account"], "CNY"].items() if str(d) > str(today))
                    assert (now[1] == Decimal(body["amount"]) if not body["stop"] else left or now is None), ("in force", now)
                if name == "delete" and body["unlink"]:
                    assert not any(state[0][body["name"]]["link"] in getattr(e, "links", None) or () for e in after if isinstance(e, data.Transaction))
                did[name] += 1
                if rng.random() < 0.3:
                    status, r = rava.post("/edit/undo", {"version": r["version"]} if "version" in r else {})
                    assert status == 200 and whole() == before, ("undone", status, r)
                    did["undone"] += 1
            return None, did
        except Exception as e:
            return f"case {i} after {what}:\n  {type(e).__name__}: {str(e)[:900]}", did
        finally:
            rava.close()


def main():
    a = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    a.add_argument("adzuki")
    a.add_argument("cases", nargs="?", type=int, default=100)
    a.add_argument("--seed", default="1")
    a = a.parse_args()
    adzuki = str(Path(a.adzuki).resolve())
    bad, did = 0, defaultdict(int)
    with ProcessPoolExecutor() as pool:
        for wrong, some in pool.map(case, [(adzuki, a.seed, i) for i in range(a.cases)]):
            for k, n in some.items():
                did[k] += n
            if wrong:
                bad += 1
                if bad <= 5:
                    print(wrong)
    print(f"{a.cases} ledgers, {bad} wrong; " + ", ".join(f"{k} {n}" for k, n in sorted(did.items())))
    sys.exit(bad > 0)


if __name__ == "__main__":
    main()
