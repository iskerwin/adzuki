"""Diff adzuki's reports against Fava's (docs/reports.md) on many ledgers.

Usage: uv run report_diff.py ADZUKI_BIN PATH... [--cases N] [--seed S] [--show N]

Each PATH is a ledger or a directory searched for *.beancount / *.bean. For each ledger, random periods (Fava's time
filter syntax, the relative forms around the date of an entry picked at random) and conversions; each case compares the period's range with
Fava's `parse_date`, and the trial balance, balances, balance sheet, income statement a random account's journal, the net worth, some accounts' interval totals and the budgets over a random interval with
Fava's, every number as
text. Python runs in a forked child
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


def periods(rng: random.Random, years: list[int]) -> list[str]:
    """Time filter texts around the years of the ledger's entries (picked as often as they have entries): every form
    Fava reads, ranges, variables, and a few it rejects."""
    def year() -> int:
        return rng.choice(years) + rng.choice([-1, 0, 0, 0, 1])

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


TREE_KEYS = ("balance", "balance_children", "cost", "cost_children")
REPORTS = ("trial-balance", "balances", "balance-sheet", "income-statement", "journal", "net-worth", "interval-totals",
           "budgets")


def text(inv) -> dict:
    return {c: str(x) for c, x in inv.items()}


def node(n) -> dict:
    """A Fava serialised tree node, every number as text; costs only when shown (`at_value`)."""
    out = {"account": n.account, "children": [node(c) for c in n.children], "has_txns": n.has_txns}
    out.update({k: text(getattr(n, k)) for k in TREE_KEYS if getattr(n, k) is not None})
    return out


def ours(n: dict) -> dict:
    out = {"account": n["account"], "children": [ours(c) for c in n["children"]], "has_txns": n["has_txns"]}
    out.update({k: text(n[k]) for k in TREE_KEYS if k in n})
    return out


def fava_cases(ledger: Path, cases: int, seed: int) -> list[dict]:
    """Fava's answers for the ledger's random cases."""
    from beancount.core import data
    from fava.core import FavaLedger, FilteredLedger
    from fava.core.conversion import conversion_from_str
    from fava.util import date_parser
    from fava.util.date import END_OF_YEAR, get_interval

    fl = FavaLedger(str(ledger))
    dates = [e.date for e in fl.all_entries] or [datetime.date(2000, 1, 1)]
    years = [d.year for d in dates]
    currencies = sorted({p.units.currency for e in fl.all_entries if isinstance(e, data.Transaction)
                         for p in e.postings if p.units is not None and isinstance(p.units.currency, str)})
    rng = random.Random(f"{seed}:{ledger.name}")
    today = rng.choice(dates)
    # parse_date reads the name it imported; the relative periods are taken around `today` on both sides
    date_parser.local_today = lambda: today
    out = []
    for _ in range(cases):
        for period in periods(rng, years):
            try:
                r = date_parser.parse_date(period, fl.fava_options.fiscal_year_end) if period.strip() else None
            except Exception:  # noqa: BLE001 - Fava rejects it: so must adzuki
                out.append({"period": period, "today": str(today), "range": "error"})
                continue
            out.append({"period": period, "today": str(today), "range": r and [str(r.begin), str(r.end)]})
            filtered = FilteredLedger(fl, time=period) if period.strip() else FilteredLedger(fl)
            opts = fl.options
            for conv in conversions(rng, currencies):
                c = conversion_from_str(conv)

                def show(n, c=c):
                    return node(n.serialise(c, fl.prices, filtered.end_date, with_cost=conv == "at_value"))

                tree, closed = filtered.root_tree, filtered.root_tree_closed
                account = rng.choice([*sorted(tree), "", "Assets:Nowhere"] if len(tree) > 1 else [""])
                journal = fl.account_journal(filtered, account, c,
                                             with_children=fl.fava_options.account_journal_include_children)
                fye = fl.fava_options.fiscal_year_end
                names = ["year", "Quarter", "month", "weekly", "day"]
                if fye != END_OF_YEAR:
                    names += ["fiscal_year", "fiscal_quarter"]
                interval_name = rng.choice(names)
                interval = get_interval(interval_name, fye)
                if interval is None:  # a fiscal year without quarters
                    interval_name, interval = "month", get_interval("month", fye)
                accounts = rng.choice([(opts["name_income"], opts["name_expenses"]), (account,),
                                       (opts["name_assets"],), (account, opts["name_liabilities"])])

                def chart(f):
                    try:
                        return f()
                    except Exception:  # noqa: BLE001 - Fava raises (deviation 20): adzuki gives null
                        return None

                net_worth = chart(lambda: [{"date": str(r.date), "balance": text(r.balance)}
                                           for r in fl.charts.net_worth(filtered, interval, c)])
                totals = chart(lambda: [{"date": str(r.date), "balance": text(r.balance),
                                         "account_balances": {a: text(b) for a, b in r.account_balances.items()},
                                         "budgets": text(r.budgets)}
                                        for r in fl.charts.interval_totals(
                                            filtered, interval, accounts[0] if len(accounts) == 1 else accounts, c)])
                reports = {
                    "trial-balance": show(tree.get("")),
                    "balances": {a: text(c.apply(n.balance, fl.prices, filtered.end_date)) for a, n in tree.items()},
                    "balance-sheet": [show(closed.get(opts[k])) for k in ("name_assets", "name_liabilities", "name_equity")],
                    "income-statement": [show(tree.get(opts["name_income"])),
                                         show(tree.net_profit(opts, "Net Profit")),
                                         show(tree.get(opts["name_expenses"]))],
                    "journal": [{"index": i, "date": str(e.date), "type": type(e).__name__, "change": text(ch),
                                 "balance": text(b)} for i, e, ch, b in journal],
                    "net-worth": net_worth,
                    "interval-totals": totals,
                    "budgets": chart(lambda: [
                        {"begin": str(r.begin), "end": str(r.end),
                         "accounts": {a: {"budget": text(fl.budgets.calculate(a, r.begin, r.end)),
                                          "budget_children": text(fl.budgets.calculate_children(a, r.begin, r.end))}
                                      for a in fl.budgets._budget_entries}}  # noqa: SLF001
                        for r in filtered.interval_ranges(interval)]),
                }
                out.append({"period": period, "today": str(today), "conversion": conv, "account": account,
                            "interval": interval_name, "accounts": ",".join(accounts), "reports": reports})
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
    if "account" in case:
        args += ["--account", case["account"], "--accounts", case["accounts"], "--interval", case["interval"]]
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
    got = adzuki(binary, ledger, ",".join(REPORTS), case)
    where = (f"{case['period']!r} {case['conversion']} (today {case['today']}, account {case['account']!r}, "
             f"{case['interval']} of {case['accounts']!r})")
    if got == "error":
        return f"{where}: adzuki failed"
    for name, want in case["reports"].items():
        have = got[name]
        if name == "balances":
            have = {a: text(b) for a, b in have.items()}
            if have != want:
                diff = sorted(a for a in want.keys() | have.keys() if want.get(a) != have.get(a))
                return f"{name} {where}: {diff[0]!r}: Fava {want.get(diff[0])}, adzuki {have.get(diff[0])}"
            continue
        if name in ("journal", "net-worth", "interval-totals", "budgets"):
            if have is not None:
                have = [{**r, **{k: text(r[k]) for k in ("change", "balance", "budgets") if k in r},
                         **({"account_balances": {a: text(b) for a, b in r["account_balances"].items()}}
                            if "account_balances" in r else {}),
                         **({"accounts": {a: {k: text(v) for k, v in b.items()} for a, b in r["accounts"].items()}}
                            if "accounts" in r else {})} for r in have]
            if have is None or want is None:
                if have != want:
                    return f"{name} {where}: Fava {'raised' if want is None else 'gave rows'}, adzuki {have and 'rows'}"
                continue
            if have != want:
                bad = next((i for i, (w, g) in enumerate(zip(want, have)) if w != g), min(len(want), len(have)))
                return (f"{name} {where}: {len(want)} rows in Fava, {len(have)} in adzuki; row {bad}: "
                        f"Fava {want[bad] if bad < len(want) else None}, adzuki {have[bad] if bad < len(have) else None}")
            continue
        trees = [have] if name == "trial-balance" else have
        wants = [want] if name == "trial-balance" else want
        for w, g in zip(wants, trees, strict=True):
            g = ours(g)
            if g != w:
                return f"{name} {where}: {first_difference(w, g)}"
    return None


def first_difference(want: dict, got: dict) -> str:
    if want["account"] != got["account"] or len(want["children"]) != len(got["children"]):
        return (f"{want['account']!r}: children {[c['account'] for c in want['children']]} in Fava, "
                f"{[c['account'] for c in got['children']]} in adzuki")
    for k in (*TREE_KEYS, "has_txns"):
        if want.get(k) != got.get(k):
            return f"{want['account']!r} {k}: Fava {want.get(k)}, adzuki {got.get(k)}"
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
