"""Diff adzuki's reports against Fava's (docs/reports.md) on many ledgers.

Usage: uv run report_diff.py ADZUKI_BIN PATH... [--cases N] [--seed S] [--show N]

Each PATH is a ledger or a directory searched for *.beancount / *.bean. For each ledger, random periods (Fava's time
filter syntax, the relative forms around a day picked in the ledger's span) and conversions; each case compares the period's range with
Fava's `parse_date` and the trial balance with Fava's root tree, every number as text. Python runs in a forked child
per ledger, so a ledger Beancount or Fava fails on is "undefined". Exit status: 0 when every defined ledger matches.
"""

from __future__ import annotations

import argparse
import datetime
import json
import os
import random
import subprocess
import sys
import tempfile
from decimal import Decimal
from pathlib import Path

from diff_corpus import ledgers


def periods(rng: random.Random, first: int, last: int) -> list[str]:
    """Time filter texts around the ledger's years: every form Fava reads, ranges, variables, and a few it rejects."""
    def year() -> int:
        return rng.randint(first - 1, last + 1)

    def atom() -> str:
        y = year()
        return rng.choice([
            f"{y}", f"{y}-{rng.randint(1, 12):02d}", f"{y}-{rng.randint(1, 12):02d}-{rng.randint(1, 31):02d}",
            f"{y}-Q{rng.randint(1, 4)}", f"{y}-W{rng.randint(1, 53):02d}", f"FY{y}", f"FY{y}-Q{rng.randint(1, 4)}",
            rng.choice(["year", "quarter", "month", "week", "day", "fiscal_year", "fiscal_quarter"])
            + rng.choice(["", f"-{rng.randint(1, 15)}", f"+{rng.randint(1, 3)}"]),
            "(month)-10", f"{y}-{rng.randint(1, 12)}",
        ])

    out = [atom() for _ in range(4)] + [f"{atom()} - {atom()}" for _ in range(3)]
    out += [rng.choice(["2014 to 2015", "2014-13", "2014-02-30", "fy14", "", "2015 - 2014", "Year-1", " 2014 "])]
    return out


def conversions(rng: random.Random, currencies: list[str]) -> list[str]:
    out = ["at_cost", "at_value", "units"]
    if currencies:
        out.append(rng.choice(currencies))
        out.append(",".join(rng.sample(currencies, min(2, len(currencies)))))
    return out


def node(n) -> dict:
    """A Fava tree node, every number as text."""
    return {"account": n.account, "balance": {c: str(x) for c, x in n.balance.items()},
            "balance_children": {c: str(x) for c, x in n.balance_children.items()},
            "children": [node(c) for c in n.children], "has_txns": n.has_txns}


def ours(n: dict) -> dict:
    return {"account": n["account"], "balance": {c: str(x) for c, x in n["balance"].items()},
            "balance_children": {c: str(x) for c, x in n["balance_children"].items()},
            "children": [ours(c) for c in n["children"]], "has_txns": n["has_txns"]}


def fava_cases(ledger: Path, cases: int, seed: int) -> list[dict]:
    """Fava's answers for the ledger's random cases."""
    from beancount.core import data
    from fava.core import FavaLedger, FilteredLedger
    from fava.core.conversion import conversion_from_str
    from fava.util import date_parser

    fl = FavaLedger(str(ledger))
    dates = [e.date for e in fl.all_entries] or [datetime.date(2000, 1, 1)]
    years = [d.year for d in dates]
    currencies = sorted({p.units.currency for e in fl.all_entries if isinstance(e, data.Transaction)
                         for p in e.postings if p.units is not None and isinstance(p.units.currency, str)})
    rng = random.Random(f"{seed}:{ledger.name}")
    today = datetime.date.fromordinal(rng.randint(min(dates).toordinal(), max(dates).toordinal()))
    # parse_date reads the name it imported; the relative periods are taken around `today` on both sides
    date_parser.local_today = lambda: today
    out = []
    for _ in range(cases):
        for period in periods(rng, min(years), max(years)):
            try:
                r = date_parser.parse_date(period, fl.fava_options.fiscal_year_end) if period.strip() else None
            except Exception:  # noqa: BLE001 - Fava rejects it: so must adzuki
                out.append({"period": period, "today": str(today), "range": "error"})
                continue
            out.append({"period": period, "today": str(today), "range": r and [str(r.begin), str(r.end)]})
            filtered = FilteredLedger(fl, time=period) if period.strip() else FilteredLedger(fl)
            for conv in conversions(rng, currencies):
                tree = filtered.root_tree.get("").serialise(conversion_from_str(conv), fl.prices, filtered.end_date)
                out.append({"period": period, "today": str(today), "conversion": conv, "trial": node(tree)})
    return out


def python_cases(ledger: Path, cases: int, seed: int, dest: Path) -> list[dict] | str:
    pid = os.fork()
    if pid == 0:
        try:
            dest.write_text(json.dumps(fava_cases(ledger, cases, seed)))
            os._exit(0)
        except BaseException as e:  # noqa: BLE001 - any Python failure is reported, not raised
            dest.write_text(f"{type(e).__name__}: {e}")
            os._exit(3)
    _, status = os.waitpid(pid, 0)
    if os.WIFSIGNALED(status):
        return f"signal {os.WTERMSIG(status)}"
    if os.WEXITSTATUS(status) != 0:
        return dest.read_text()
    return json.loads(dest.read_text())


def adzuki(binary: Path, ledger: Path, name: str, case: dict):
    period = case["period"]
    args = [binary, "report", name, ledger, "--conversion", case.get("conversion", "at_cost"), "--today", case["today"]]
    if period.strip():
        args += ["--period", period]
    r = subprocess.run(args, capture_output=True, text=True)
    if r.returncode != 0:
        return "error"
    return json.loads(r.stdout, parse_float=Decimal, parse_int=Decimal)


def check(binary: Path, ledger: Path, case: dict) -> str | None:
    if "range" in case:
        got = adzuki(binary, ledger, "period", case)
        got = got if got in ("error", None) else [got["begin"], got["end"]]
        if got != case["range"]:
            return f"period {case['period']!r} (today {case['today']}): Fava {case['range']}, adzuki {got}"
        return None
    got = adzuki(binary, ledger, "trial-balance", case)
    if got == "error":
        return f"trial balance {case['period']!r} {case['conversion']} (today {case['today']}): adzuki failed"
    got = ours(got)
    if got != case["trial"]:
        return f"trial balance {case['period']!r} {case['conversion']} (today {case['today']}): {first_difference(case['trial'], got)}"
    return None


def first_difference(want: dict, got: dict) -> str:
    if want["account"] != got["account"] or len(want["children"]) != len(got["children"]):
        return (f"{want['account']!r}: children {[c['account'] for c in want['children']]} in Fava, "
                f"{[c['account'] for c in got['children']]} in adzuki")
    for k in ("balance", "balance_children", "has_txns"):
        if want[k] != got[k]:
            return f"{want['account']!r} {k}: Fava {want[k]}, adzuki {got[k]}"
    for w, g in zip(want["children"], got["children"]):
        if w != g:
            return first_difference(w, g)
    return "?"


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("adzuki", type=Path)
    ap.add_argument("paths", type=Path, nargs="+")
    ap.add_argument("--cases", type=int, default=1, help="rounds of random periods per ledger")
    ap.add_argument("--seed", type=int, default=1)
    ap.add_argument("--show", type=int, default=10, help="differences to print")
    a = ap.parse_args()

    files = ledgers(a.paths)
    matched, checked, differ, undefined = 0, 0, [], []
    with tempfile.TemporaryDirectory() as tmp:
        for ledger in files:
            cases = python_cases(ledger.resolve(), a.cases, a.seed, Path(tmp) / "fava.json")
            if isinstance(cases, str):
                undefined.append((ledger, cases))
                continue
            problems = [p for c in cases if (p := check(a.adzuki, ledger.resolve(), c))]
            checked += len(cases)
            if problems:
                differ.append((ledger, problems))
            else:
                matched += 1
    for ledger, why in undefined:
        print(f"UNDEFINED {ledger.name}: {why.splitlines()[0] if why else ''}"[:300])
    for ledger, problems in differ[: a.show]:
        print(f"DIFFER {ledger.name} ({len(problems)})\n  " + "\n  ".join(p[:400] for p in problems[:3]))
    print(f"{matched} match, {len(differ)} differ, {len(undefined)} undefined, of {len(files)} ledgers; {checked} cases")
    return 1 if differ else 0


if __name__ == "__main__":
    sys.exit(main())
