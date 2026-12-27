"""Check that an account renamed in Rava is the same ledger under another name, read by Beancount before and after.

  uv run rename_diff.py ADZUKI [CASES] [--seed N]

Each case is a fictional ledger of several files with documents in folders, shared settings and importers. An account is
renamed, perhaps to one that is there: the entries have to be those before with the name put in their place here, the
documents moved with their folder, the settings and importers changed where they name it, and undo has to put back every
file.
"""

from __future__ import annotations

import argparse
import datetime
import json
import random
import re
import sys
import tempfile
import tomllib
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from beancount import loader
from beancount.core import data

from shared_diff import Rava

NAMES = ["Assets:Bank", "Assets:Bank:One", "Assets:Bank:One:Deep", "Assets:Banks", "Assets:Bank-Two", "Assets:Cash", "Expenses:Food", "Expenses:Food:Out", "Expenses:Eat", "Expenses:Eat:Out", "Assets:Banks:One", "Assets:Banks:One:Deep", "Liabilities:Card", "Assets:M银行", "Assets:M银行:Z招行"]
NEW = ["Assets:Bank:Main", "Assets:New", "Assets:C中文", "Expenses:Meals", "Assets:Bank:One:Deep:Er", "Liabilities:Was", "Assets:B", "Expenses:Food:Outside"]


def make(rng: random.Random, at: Path) -> None:
    names = rng.sample(NAMES, rng.randrange(4, len(NAMES)))
    files: dict[str, list[str]] = {"main.beancount": [], "sub/a.beancount": [], "b.beancount": []}
    put = lambda s: files[rng.choice(list(files))].append(s)
    for n in names:
        day = f"2020-0{rng.randrange(1, 9)}-01"
        codes = rng.choice(["", "", "", " CNY,USD"])
        meta = rng.choice(["", '\n  name: "x"', f'\n  parent: "{rng.choice(names)}"'])
        put(f"{day} open {n}{codes}{meta}")
        if rng.random() < 0.1:
            put(f"2027-01-01 close {n}")
    day = datetime.date(2021, 1, 1)
    for i in range(rng.randrange(5, 40)):
        day += datetime.timedelta(days=rng.randrange(3))
        a, b = rng.choice(names), rng.choice(names)
        n = rng.randrange(1, 90000) / 100
        kind = rng.random()
        if kind < 0.7:
            meta = f'\n  from: "{a}"' if rng.random() < 0.2 else ""
            gap = " " * rng.randrange(1, 30)
            said = rng.choice(["y", f"to {a}", a])
            put(f'{day} * "P" "{said}" #t{meta}\n  {a}{gap}{n} CNY{rng.choice(["", "  ; " + b])}\n    note: {rng.choice([b, chr(34) + b + chr(34)])}\n  {b}')
        elif kind < 0.8:
            put(f'{day} note {a} "about {a}"')
        elif kind < 0.9:
            put(f'{day} custom "mine" {a} "{b}" "see {b}" {n} CNY')
        elif kind < 0.95:
            put(f"{day} balance {a}  {n} CNY")
        else:
            put(f'{day} query "q{i}" "SELECT account WHERE account ~ \'{a}\'"')
    papers = at / "papers"
    for a in names:
        for i in range(rng.choice([0, 0, 1, 2])):
            p = papers / a.replace(":", "/") / f"2021-02-0{i + 1} {rng.choice(['x', '票'])}{rng.randrange(3)}.txt"
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_text(f"{a} {i}")
            if rng.random() < 0.3:
                put(f'2021-02-0{i + 1} * "Paper"\n  document: "{p.name if rng.random() < 0.5 else p}"\n  {a}  1 CNY\n  {rng.choice(names)}')
            if rng.random() < 0.2:
                (p.parent / "readme.txt").write_text("no date")
    end = rng.choice(["\n", "\r\n"])
    (at / "sub").mkdir()
    head = ['option "documents" "papers"', 'include "sub/*.beancount"', 'include "b.beancount"', '2020-01-01 custom "fava-option" "import-config" "import.toml"']
    tight = rng.random() < 0.4
    for f, all in files.items():
        # in some the entries that open and close accounts follow one another without a line between
        rng.shuffle(all)
        if tight:
            all.sort(key=lambda s: not re.match(r"\S+ (open|close)", s))
        (at / f).write_bytes((end if tight else end + end).join((head if f == "main.beancount" else []) + all + [""]).replace("\r\n", "\n").replace("\n", end).encode())
    if rng.random() < 0.7:
        some = lambda: rng.sample(names, rng.randrange(1, 4))
        s = {"default_funding": rng.choice(names), "networth_exclude": some(), "rules": [{"account": a, "file": "b.beancount"} for a in some()], "templates_pinned": [f"P|y|{a}|CNY" for a in some()], "categories": {"icons": {a: a[-1] for a in some()}, "hidden": some()}, "searches": [{"name": "q", "query": f"account:{names[0]}"}], "mine": names[0]}
        (at / "ledger-x.json").write_text(json.dumps(s, ensure_ascii=False, indent=2, sort_keys=True) + "\n")
    if rng.random() < 0.7:
        a = rng.choice(names)
        (at / "import.toml").write_text(f'# {a}\n[[importer]]\nname = "x"\nfiles = "*.csv" # "{a}"\naccount = "{a}"\ncurrency = "CNY"\n[importer.columns]\ndate = {{ column = 0 }}\namount = {{ column = 1 }}\nnarration = 2\n\n[[rule]]\nwhen = {{ payee = "x" }}\nset = {{ account = "{rng.choice(names)}" }}\n')


def under(a: str, old: str) -> bool:
    return a == old or a.startswith(old + ":")


def plain(entries, put) -> list[str]:
    """The entries without where they are written, their accounts through `put`."""

    def value(k, v):
        if isinstance(v, str):
            if "/papers/" in v or re.match(r"\d{4}-\d\d-\d\d .*\.txt$", v):
                return Path(v).name
            return put(v)
        return v

    def meta(m):
        return sorted((k, str(value(k, v))) for k, v in (m or {}).items() if k not in ("filename", "lineno") and not k.startswith("__"))

    out = []
    for e in entries:
        fields = {}
        for k, v in e._asdict().items():
            if k == "meta":
                v = meta(v)
            elif k in ("account", "source_account"):
                v = put(v)
            elif k == "postings":
                v = [(put(p.account), str(p.units), str(p.cost), str(p.price), p.flag, meta(p.meta)) for p in v]
            elif k == "values":
                v = [(str(put(x.value) if isinstance(x.value, str) else x.value), str(x.dtype)) for x in v]
            elif k == "filename":
                v = Path(v).name
            elif k in ("tags", "links"):
                v = sorted(v or [])
            elif k == "diff_amount":
                v = None
            fields[k] = v
        out.append(f"{type(e).__name__} {fields}")
    return sorted(out)


def texts(at: Path) -> dict[str, bytes]:
    return {str(p.relative_to(at)): p.read_bytes() for p in sorted(at.rglob("*")) if p.is_file()}


def case(asked: tuple[str, int]) -> tuple[str, list[str]]:
    adzuki, seed = asked
    rng = random.Random(seed)
    with tempfile.TemporaryDirectory() as tmp:
        at = Path(tmp).resolve()
        make(rng, at)
        main = at / "main.beancount"
        before, errors, options = loader.load_file(str(main))
        opens = {e.account: e for e in before if isinstance(e, data.Open)}
        old = rng.choice(sorted(opens))
        new = rng.choice(NEW + sorted(opens))
        # accounts under it that meet others too
        several = [(a, b) for a in opens for b in opens if a != b and any(under(c, a) and c != a and b + c[len(a):] in opens for c in opens) and not under(b, a)]
        if several and rng.random() < 0.5:
            old, new = rng.choice(sorted(several))
        r = Rava(adzuki, main)
        try:
            kind, wrong = check(rng, r, at, main, before, errors, opens, old, new)
        finally:
            r.p.kill()
            r.p.wait()
    return kind, [f"seed {seed}: {old} -> {new}: {w}" for w in wrong]


def check(rng, r, at, main, before, errors, opens, old, new) -> tuple[str, list[str]]:
    was = texts(at)
    ask = {"do": "rename", "account": old, "to": new, "force": True}
    names = {a for e in before for a in [getattr(e, "account", None), *(p.account for p in getattr(e, "postings", None) or [])] if a}
    refuse = old == new or under(new, old) and any(a != old and under(a, old) for a in names)
    put = lambda a: new + a[len(old):] if under(a, old) else a
    clash = [p for p in was if p.startswith("papers/" + old.replace(":", "/") + "/") and "readme" not in p and "papers/" + new.replace(":", "/") + p[len("papers/" + old.replace(":", "/")):] in was]
    # a folder is an account only when the ledger has it
    clash = [p for p in clash if str(Path(p).parent.relative_to("papers")).replace("/", ":") in opens]
    status, looked = r.post("/edit/account", {**ask, "look": True})
    if refuse or clash:
        return "refused", [] if status == 400 and texts(at) == was else [f"not refused: {status} {looked}"]
    if status != 200 or texts(at) != was:
        return "", [f"looking: {status} {looked}, or it wrote"]
    merged = sorted(put(a) for a in opens if under(a, old) and put(a) in opens and not under(put(a), old))
    if looked["merge"] != bool(merged):
        return "", [f"merge {looked}, but {merged}"]
    status, done = r.post("/edit/account", ask)
    if status != 200:
        return "", [f"{status} {done}"]

    # the entries before, with the name put in, and one `open` for two
    first = {a: min(opens[a].date, *(opens[b].date for b in opens if put(b) == a)) for a in merged}
    want = []
    for e in before:
        if isinstance(e, (data.Open, data.Close)) and under(e.account, old) and put(e.account) in merged:
            continue
        if isinstance(e, data.Open) and e.account in merged:
            e = e._replace(date=first[e.account])
        want.append(e)
    after, now, _ = loader.load_file(str(main))
    want, got = plain(want, put), plain(after, lambda a: a)
    if want != got:
        return "", [f"entries: lost {[x for x in want if x not in got][:2]}\n  new {[x for x in got if x not in want][:2]}"]
    if not merged and len(now) != len(errors):
        return "", [f"errors: {len(errors)} before, now {[e.message for e in now][:3]}"]
    if any(p.startswith("papers/" + old.replace(":", "/") + "/") and "readme" not in p and str(Path(p).parent.relative_to("papers")).replace("/", ":") in opens and not under(new, old) for p in texts(at)):
        return "", ["a document stayed"]
    now = texts(at)
    if "import.toml" in was:
        a, b = tomllib.loads(was["import.toml"].decode()), tomllib.loads(now["import.toml"].decode())
        a["importer"][0]["account"] = put(a["importer"][0]["account"])
        a["rule"][0]["set"]["account"] = put(a["rule"][0]["set"]["account"])
        if a != b or not now["import.toml"].startswith(was["import.toml"].split(b"\n")[0]):
            return "", [f"importers: {b}"]
    if "ledger-x.json" in was:
        a, b = json.loads(was["ledger-x.json"]), json.loads(now["ledger-x.json"])
        once = lambda l: list(dict.fromkeys(l))
        a["default_funding"] = put(a["default_funding"])
        a["networth_exclude"] = once(map(put, a["networth_exclude"]))
        a["rules"] = [{**x, "account": put(x["account"])} for x in a["rules"]]
        a["templates_pinned"] = once("|".join([*i.split("|")[:2], put(i.split("|")[2]), "CNY"]) for i in a["templates_pinned"])
        c = a["categories"]
        c["hidden"] = once(map(put, c["hidden"]))
        c["icons"] = {**{put(k): v for k, v in c["icons"].items() if under(k, old)}, **{k: v for k, v in c["icons"].items() if not under(k, old)}}
        if a != b:
            return "", [f"settings: {a}\n  {b}"]
    status, back = r.post("/edit/undo", {"version": done["version"]})
    if status != 200 or texts(at) != was:
        return "", [f"undo: {status} {back}, {[p for p in was | texts(at) if was.get(p) != texts(at).get(p)]}"]
    return ("several merged" if len(merged) > 1 else "merged") if merged else "renamed", []


def main() -> int:
    a = argparse.ArgumentParser()
    a.add_argument("adzuki")
    a.add_argument("cases", nargs="?", type=int, default=200)
    a.add_argument("--seed", type=int, default=0)
    o = a.parse_args()
    adzuki = str(Path(o.adzuki).resolve())
    kinds: dict[str, int] = {}
    wrong = []
    with ThreadPoolExecutor(6) as pool:
        for kind, w in pool.map(case, [(adzuki, o.seed + i) for i in range(o.cases)]):
            kinds[kind] = kinds.get(kind, 0) + 1
            wrong += w
    print(*wrong[:5], sep="\n\n")
    print(f"{o.cases} accounts ({', '.join(f'{n} {k}' for k, n in sorted(kinds.items()) if k)}), {len(wrong)} wrong")
    return bool(wrong)


if __name__ == "__main__":
    sys.exit(main())
