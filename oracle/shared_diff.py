"""Check what Rava writes of the settings a ledger shares with Ledger X, and where entries go by them.

  uv run shared_diff.py ADZUKI [CASES] [--seed N]

For each random fictional ledger-x.json: random changes are asked for, and after each the file is, byte for byte, what
an independent writing of the same change is, with everything else in it as it was. Then transactions of random days are
added: each is in the file an independent reading of the settings names, the ledger loads in Beancount without errors
with each file included once, and undo leaves every file as before.
"""

from __future__ import annotations

import argparse
import json
import random
import re
import subprocess
import sys
import tempfile
import urllib.error
import urllib.request
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from beancount import loader

GROUPS = {"Expenses": ["Expenses:Food", "Expenses:Fun", "Expenses:Home"], "Income": ["Income:Pay", "Income:Gifts"]}
ACCOUNTS = ["Assets:Bank", "Assets:Cash", "Assets:Cash:Tin", "Expenses:Food:Lunch", "Expenses:Fun", "Expenses:Home", "Income:Pay", "Income:Gifts"]
SYMBOLS, COLORS = ["cart", "carrot", "star", "book"], ["red", "mint", "brown"]
USUAL = ["Bo||Expenses:Fun|CNY", "五姨|tea|Expenses:Food:Lunch|CNY"]


def put(at: dict, key: str, value) -> None:
    if value in ("", [], {}, None):
        at.pop(key, None)
    else:
        at[key] = value


def laid_out(all: dict, wide: bool) -> str:
    return json.dumps(all, indent=2, sort_keys=True, ensure_ascii=False, separators=(",", " : " if wide else ": ")) + "\n"


def begin(rng: random.Random) -> dict:
    groups = sum(GROUPS.values(), [])
    all: dict = {"later": {"a": [1, 2.5, None], "b": True}, "large_expense": 500}
    style: dict = {}
    if rng.random() < 0.6:
        style["icons"] = {g: rng.choice([*SYMBOLS, "an.unknown.symbol"]) for g in rng.sample([*groups, "Assets:Bank"], 3)}
    if rng.random() < 0.5:
        style["titles"] = {g: rng.choice(["吃", 'a "b" \\ /']) for g in rng.sample(groups, 2)}
    if rng.random() < 0.3:
        style["shape"] = "round"
    put(all, "categories", style)
    if rng.random() < 0.5:
        all["templates_pinned"] = rng.sample([*USUAL, "x|y|Expenses:Fun|USD"], 2)
    if rng.random() < 0.5:
        all["searches"] = [{"name": "大额", "query": ">100"}]
    return all


def change(rng: random.Random, all: dict) -> dict:
    """One change as Rava is asked for it, made in `all` too."""
    root = rng.choice(list(GROUPS))
    group = rng.choice(GROUPS[root])
    style = all.get("categories", {})
    what = rng.choice(["icon", "title", "color", "show", "order", "plain", "pin", "hide", "unhide", "fine", "funding", "currency", "file", "rule", "search", "search-up", "search-remove"])
    v: dict = {"do": what}
    if part := {"icon": ("icons", SYMBOLS), "title": ("titles", ["新", "x/y"]), "color": ("colors", COLORS)}.get(what):
        v |= {"group": group, "value": rng.choice([*part[1], ""])}
        inner = style.get(part[0], {})
        put(inner, group, v["value"])
        put(style, part[0], inner)
    elif what == "show":
        v |= {"group": group, "on": rng.random() < 0.5}
        put(style, "hidden", [g for g in style.get("hidden", []) if g != group] + [group] * (not v["on"]))
    elif what == "order":
        order = rng.sample(GROUPS[root], rng.randrange(len(GROUPS[root]) + 1))
        v |= {"group": root, "order": order}
        inner = style.get("order", {})
        put(inner, root + ":", order)
        put(style, "order", inner)
    elif what == "plain":
        for part in ("icons", "titles"):
            put(style, part, {k: x for k, x in style.get(part, {}).items() if k.split(":")[0] not in GROUPS})
    elif what in ("pin", "hide"):
        v["value"] = one = rng.choice(USUAL)
        v["on"] = rng.random() < 0.6
        pins = [x for x in all.get("templates_pinned", []) if x != one]
        put(all, "templates_pinned", pins + [one] * (what == "pin" and v["on"]))
        if what == "hide":
            put(all, "templates_hidden", sorted({*all.get("templates_hidden", []), one}, key=lambda s: s.encode()))
    elif what.startswith("search"):
        # kept by what they are: a name and a text
        kept = [dict(x) for x in all.get("searches", [])]
        new = lambda: {"name": rng.choice(["出差", "food", "a|b"]), "query": rng.choice(["#trip", "科目:餐饮 >50", "本月"])}
        was = {k: x[k] for x in [rng.choice(kept)] for k in ("name", "query")} if kept and rng.random() < 0.8 else new()
        at = next((i for i, x in enumerate(kept) if was == {k: x[k] for k in was}), None)
        if what == "search":
            to = new()
            v |= {"group": to["name"], "value": f" {to['query']} "}
            if rng.random() < 0.5:
                at = None
            else:
                v["was"] = was
            others = [x for i, x in enumerate(kept) if i != at]
            twice = any(to == {k: x[k] for k in to} for x in others)
            if at is not None and to != was:
                kept[at] |= to
                kept = [x for i, x in enumerate(kept) if i == at or to != {k: x[k] for k in to}]
            elif at is None and not twice:
                kept.append(to)
        else:
            v["was"] = was
            if at is not None and what == "search-remove":
                kept = [x for x in kept if was != {k: x[k] for k in was}]
            elif at:
                kept[at - 1 : at + 1] = kept[at], kept[at - 1]
        put(all, "searches", kept)
    elif what == "fine":
        v["value"] = one = rng.choice(["cat|2026-12|Expenses:Food", "large|2026-12-01|店|a b|Assets:A -1.00 CNY", "dup|z"])
        v["on"] = rng.random() < 0.6
        kept = [x for x in all.get("alerts_confirmed", []) if x != one]
        put(all, "alerts_confirmed", sorted([*kept, one], key=lambda s: s.encode()) if v["on"] else kept)
    elif what == "unhide":
        put(all, "templates_hidden", [])
    elif what == "funding":
        v["value"] = rng.choice([*ACCOUNTS[:3], ""])
        put(all, "default_funding", v["value"])
    elif what == "currency":
        v["value"] = rng.choice(["CNY", "USD", ""])
        put(all, "default_currency", v["value"])
    elif what == "file":
        v |= {"group": rng.choice(["transactions", "price", "note"]), "value": rng.choice(["", "t/{year}-{month}.bean", "{root_lower}/{year}.bean", "all.bean"])}
        inner = all.get("files", {})
        put(inner, v["group"], v["value"])
        put(all, "files", inner)
    else:
        v |= {"group": rng.choice(ACCOUNTS[1:4]), "value": rng.choice(["", "r/{year}.bean", "cash.bean"])}
        rules = [dict(r) for r in all.get("rules", [])]
        had = next((r for r in rules if r["account"] == v["group"]), None)
        if had and v["value"]:
            had["file"] = v["value"]
        elif had:
            rules.remove(had)
        elif v["value"]:
            rules.append({"account": v["group"], "file": v["value"]})
        put(all, "rules", rules)
    put(all, "categories", style)
    return v


def goes(all: dict, day: str, accounts: list[str], written: list[tuple[str, str]]) -> str:
    """The file of a transaction. Without one set: the one with most of the latest year's, its year made that of the day.
    `written` has the day and file of each."""
    on = lambda r: any(a == r["account"] or a.startswith(r["account"] + ":") for a in accounts)
    file = next((r["file"] for r in all.get("rules", []) if on(r)), None) or all.get("files", {}).get("transactions")
    if not file:
        year = max(d for d, _ in written)[:4]
        count = Counter(f for d, f in written if d[:4] == year)
        file = min(count, key=lambda f: (-count[f], f)).replace(year, "{year}")
    root = accounts[0].split(":")[0]
    for k, x in {"year": day[:4], "month": day[5:7], "root": root, "root_lower": root.lower()}.items():
        file = file.replace("{" + k + "}", x)
    return file


class Rava:
    def __init__(self, adzuki: str, ledger: Path):
        self.p = subprocess.Popen([adzuki, "serve", "--port", "0", str(ledger)], stdout=subprocess.PIPE, text=True)
        self.base = self.p.stdout.readline().strip().rstrip("/")
        self.token = re.search(r'data-token="([^"]*)"', self.get("/journal/"))[1]

    def get(self, path: str) -> str:
        return urllib.request.urlopen(self.base + path).read().decode()

    def post(self, path: str, body: dict) -> tuple[int, dict]:
        r = urllib.request.Request(self.base + path, json.dumps(body).encode(), {"X-Rava-Token": self.token, "Origin": self.base})
        try:
            with urllib.request.urlopen(r) as a:
                return a.status, json.loads(a.read())
        except urllib.error.HTTPError as e:
            return e.code, json.loads(e.read())


def case(job: tuple[str, int]) -> list[str]:
    adzuki, seed = job
    rng, wrong = random.Random(seed), []
    with tempfile.TemporaryDirectory() as t:
        # the settings may be in a folder above, which then says which ledger it is for
        top = Path(t).resolve()
        folder = top / rng.choice(["", "book"])
        (folder / "years").mkdir(parents=True)
        main, file = folder / "main.beancount", top / "ledger-x.json"
        opens = "".join(f"2020-01-01 open {a}\n" for a in ACCOUNTS)
        main.write_text(f'include "years/2026.bean"\n{opens}')
        (folder / "years/2026.bean").write_text('2026-03-01 * "Bo" ""\n  Expenses:Fun  5 CNY\n  Assets:Bank\n')
        all, wide = begin(rng), rng.random() < 0.7
        if folder != top:
            all["main"] = "book/main.beancount"
        file.write_text(laid_out(all, wide))
        rava = Rava(adzuki, main)
        try:
            for _ in range(12):
                changes = [change(rng, all) for _ in range(rng.choice([1, 1, 3]))]
                status, said = rava.post("/edit/settings", {"changes": changes})
                if status != 200 or file.read_text() != laid_out(all, wide):
                    wrong.append(f"seed {seed}: {changes} -> {status} {said.get('error')}\n{file.read_text()}\n-- not --\n{laid_out(all, wide)}")
                    return wrong
            written = [("2026-03-01", str((folder / "years/2026.bean").relative_to(top)))]
            for _ in range(7):
                day = f"{rng.choice([2025, 2026, 2027])}-{rng.randrange(1, 13):02}-{rng.randrange(1, 29):02}"
                of, own = rng.choice(ACCOUNTS[3:6]), rng.choice(ACCOUNTS[:3])
                name = goes(all, day, [of, own], written)
                before = {p: p.read_bytes() for p in top.rglob("*") if p.is_file()}
                e = {"kind": "expense", "date": day, "sum": "7", "currency": "CNY", "category": of, "from": own, "payee": f"P{seed}"}
                status, said = rava.post("/edit/add", {**e, "force": True})
                after = {p: p.read_bytes() for p in top.rglob("*") if p.is_file()}
                changed = {str(p.relative_to(top)) for p in after if after[p] != before.get(p)}
                includes = {str(main.relative_to(top))} if top / name not in before else set()
                if status != 200 or changed != {name} | includes:
                    wrong.append(f"seed {seed}: {day} {of} {own} -> {status} {said}: {changed}, not {name}; {all.get('files')} {all.get('rules')}")
                    return wrong
                entries, errors, options = loader.load_file(str(main))
                if errors or len(options["include"]) != len(set(options["include"])) or str(top / name) not in options["include"]:
                    wrong.append(f"seed {seed}: {errors} {options['include']}")
                if rng.random() < 0.5:
                    status, said = rava.post("/edit/undo", {"version": rava.get("/version").strip()})
                    now = {p: p.read_bytes() for p in top.rglob("*") if p.is_file()}
                    if status != 200 or now != before:
                        wrong.append(f"seed {seed}: undo {status} {said}")
                else:
                    written.append((day, name))
        finally:
            rava.p.kill()
            rava.p.wait()
    return wrong


def main() -> int:
    a = argparse.ArgumentParser()
    a.add_argument("adzuki")
    a.add_argument("cases", nargs="?", type=int, default=200)
    a.add_argument("--seed", type=int, default=1)
    o = a.parse_args()
    adzuki = str(Path(o.adzuki).resolve())
    with ThreadPoolExecutor(6) as pool:
        wrong = [w for all in pool.map(case, [(adzuki, o.seed + i) for i in range(o.cases)]) for w in all]
    print(*wrong[:5], sep="\n")
    print(f"{o.cases} ledgers, {len(wrong)} wrong")
    return bool(wrong)


if __name__ == "__main__":
    sys.exit(main())
