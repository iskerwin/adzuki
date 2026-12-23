"""Diff the numbers Rava's pages show against Fava's (docs/rava.md) on many ledgers.

Usage: uv run rava_diff.py ADZUKI_BIN PATH... [--cases N] [--seed S] [--show N]

Each PATH is a ledger or a directory searched for *.beancount / *.bean. For each ledger it starts `adzuki serve`, asks
for the income statement, the balance sheet and the trial balance with random time, account and advanced filters and
conversions, and reads the rows out of the HTML: which accounts are shown, each number exactly and as it is rounded,
its currency, and at market value the gain over the cost. Fava's come from its Python API: its filtered ledger, its
trees, its `format_decimal`; which rows its front end hides and which signs it turns are written here from its
documented options. A filter Fava refuses must be refused (400), with no numbers. Exit status: 0 when nothing differs.
"""

from __future__ import annotations

import argparse
import json
import os
import random
import re
import subprocess
import sys
import tempfile
import urllib.error
import urllib.parse
import urllib.request
from concurrent.futures import ProcessPoolExecutor
from decimal import Decimal
from html.parser import HTMLParser
from pathlib import Path

from diff_corpus import ledgers, unread
from filter_cases import filters
from report_diff import conversions, periods

PAGES = ("income-statement", "balance-sheet", "trial-balance")


class Rows(HTMLParser):
    """The rows of a page: `[account, "own" / "total" / "", [[currency, exact, shown, gain exact, gain shown]]]`."""

    def __init__(self) -> None:
        super().__init__()
        self.rows: list = []
        self.into: list | None = None

    def handle_starttag(self, tag, attrs):
        a = dict(attrs)
        self.into = None
        if tag == "tr" and "data-account" in a:
            self.rows.append([a["data-account"], "own" if "data-own" in a else "total" if "data-total" in a else "", []])
        elif tag == "span" and "data-n" in a:
            cells = self.rows[-1][2]
            if a["class"] == "n":
                cells.append([a["data-currency"], a["data-n"], "", None, None])
                self.into = [cells[-1], 2]
            else:
                cells[-1][3:] = [a["data-n"], ""]
                self.into = [cells[-1], 4]

    def handle_data(self, data):
        if self.into:
            cell, i = self.into
            cell[i] += data.strip().replace(",", "").replace("\u2212", "-")

    def handle_endtag(self, tag):
        self.into = None


def rows_of(fl, filtered, trees, conv: str, total: str | None) -> list:
    """The rows Fava's trees make on a Rava page."""
    from fava.core.conversion import conversion_from_str

    o, f = fl.options, fl.fava_options
    c = conversion_from_str(conv)
    end = filtered.date_range.end if filtered.date_range else None
    known = set(fl.attributes.accounts)
    turned = (o["name_income"], o["name_liabilities"], o["name_equity"], "Net Profit")

    # Rava turns the signs unless the ledger says not to (deviation 34)
    said = any(e.type == "fava-option" and e.values and str(e.values[0].value).replace("-", "_")
               == "invert_income_liabilities_equity" for e in fl.all_entries_by_type.Custom)
    invert = f.invert_income_liabilities_equity or not said

    def cells(n, own: bool) -> list:
        sign = -1 if invert and n.account.startswith(turned) else 1
        value = n.balance if own else n.balance_children
        cost = n.cost if own else n.cost_children
        out = []
        for currency in sorted({*value.keys(), *(cost.keys() if cost is not None else ())}):
            v = value.get(currency, Decimal(0))
            g = v - cost.get(currency, Decimal(0)) if cost is not None else None
            v, g = (v if sign == 1 else -v), (g if sign == 1 or g is None else -g)
            out.append([currency, v, shown(v, currency), *((g, shown(g, currency)) if g else (None, None))])
        return out

    def shown(n: Decimal, currency: str) -> str:
        s = fl.format_decimal(n, currency).replace(",", "")
        return s if Decimal(s) else s.lstrip("-")

    def add(n) -> list:
        below = [r for x in n.children for r in add(x)]
        meta = fl.accounts.get(n.account)
        closed = meta is not None and meta.close_date is not None and (end is None or meta.close_date < end)
        empty = (n.account in known and (f.show_closed_accounts or not closed)
                 and (f.show_accounts_with_zero_balance or n.balance)
                 and (f.show_accounts_with_zero_transactions or n.has_txns))
        if not below and not n.balance_children and not empty:
            return []
        own = [[n.account, "own", cells(n, True)]] if below and n.balance else []
        return [[n.account, "", cells(n, False)], *own, *below]

    nodes = [t.serialise(c, fl.prices, filtered.end_date, with_cost=conv == "at_value") for t in trees]
    if total is None:
        return [r for n in nodes for r in add(n)]
    last = nodes.pop()
    out = [r for n in (nodes if total == "profit" else last.children) for r in add(n)]
    if not out:
        return []
    cs = cells(last, False)
    have = {c[0] for c in cs}
    cs += [[x, Decimal(0), shown(Decimal(0), x), None, None]
           for x in dict.fromkeys(o["operating_currency"]) if x not in have]
    at = len(add(nodes[0])) if total == "profit" else len(out)  # the net profit is under Income
    return [*out[:at], [last.account, "total", cs], *out[at:]]


def cases_of(ledger: Path, cases: int, seed: int):
    """Fava's rows for the ledger's random cases, or the number of files that weren't read."""
    from beancount.core import data
    from fava.core import FavaLedger, FilteredLedger
    from fava.core.filters import FilterError
    from fava.util import date_parser

    fl = FavaLedger(str(ledger))
    if n := unread(fl.load_errors):
        return {"today": "2020-01-01", "unread": n, "cases": []}
    dates = [e.date for e in fl.all_entries]
    if not dates:
        return {"today": "2020-01-01", "unread": 0, "cases": []}
    rng = random.Random(f"{seed}:{ledger.name}")
    currencies = sorted({p.units.currency for e in fl.all_entries if isinstance(e, data.Transaction)
                         for p in e.postings if p.units is not None and isinstance(p.units.currency, str)})
    today = rng.choice(dates)
    date_parser.local_today = lambda: today
    out = []
    o = fl.options
    for _ in range(cases):
        time = rng.choice(["", "", *periods(rng, [d.year for d in dates])])
        account, advanced = filters(rng, fl.all_entries)
        conv = rng.choice(conversions(rng, currencies))
        case = {"time": time, "account": account, "filter": advanced, "conversion": conv}
        out.append(case)
        try:
            re.compile(f"(^|:){account}(:|$)")  # Fava does only when an entry has an account
            filtered = FilteredLedger(fl, account=account, filter=advanced, time=time)
        except (FilterError, re.error):
            case["pages"] = None
            continue
        tree, closed = filtered.root_tree, filtered.root_tree_closed
        case["pages"] = {
            "income-statement": rows_of(fl, filtered, [tree.get(o["name_income"]), tree.get(o["name_expenses"]),
                                                       tree.net_profit(o, "Net Profit")], conv, "profit"),
            "balance-sheet": rows_of(fl, filtered, [closed.get(o[k]) for k in
                                                    ("name_assets", "name_liabilities", "name_equity")], conv, None),
            "trial-balance": rows_of(fl, filtered, [tree.get("")], conv, "root"),
        }
    return {"today": str(today), "unread": 0, "cases": out}


def in_child(ledger: Path, cases: int, seed: int, dest: Path):
    """`cases_of` in a child, since Beancount crashes on some ledgers; a string says why there are none."""
    pid = os.fork()
    if pid == 0:
        try:
            dest.write_text(json.dumps(cases_of(ledger, cases, seed), default=str))
            os._exit(0)
        except BaseException as e:  # noqa: BLE001 - any Python failure is reported, not raised
            dest.write_text(f"{type(e).__name__}: {e}")
            os._exit(3)
    _, status = os.waitpid(pid, 0)
    if os.WIFSIGNALED(status):
        return f"signal {os.WTERMSIG(status)}"
    return json.loads(dest.read_text()) if os.WEXITSTATUS(status) == 0 else dest.read_text()


def get(url: str) -> tuple[int, str]:
    try:
        with urllib.request.build_opener(urllib.request.ProxyHandler({})).open(url, timeout=60) as r:
            return r.status, r.read().decode()
    except urllib.error.HTTPError as e:
        return e.code, e.read().decode()


def differences(want: list, html: str) -> str | None:
    p = Rows()
    p.feed(html)
    # the balance sheet's and the trial balance's tables come in Fava's order; cells by currency
    have = [[a, k, sorted(c)] for a, k, c in p.rows]
    want = [[a, k, sorted([list(x) for x in c])] for a, k, c in want]
    if have == [[a, k, [plus(x) for x in c]] for a, k, c in want]:
        return None
    for w, g in zip(want, have):
        w = [w[0], w[1], [plus(x) for x in w[2]]]
        if w != g:
            return f"Fava {w}, Rava {g}"
    return f"{len(want)} rows in Fava, {len(have)} in Rava: {[r[:2] for r in (want + have)[min(len(want), len(have)):]][:3]}"


def plus(cell: list) -> list:
    """Rava writes a gain's sign."""
    c, n, s, g, gs = cell
    return [c, n, s, g, gs if gs is None or g.startswith("-") else f"+{gs}"]


def one(job) -> tuple[str | int, int, list[str]]:
    binary, ledger, cases, seed, dest = job
    found = in_child(ledger, cases, seed, dest)
    if isinstance(found, str):
        return found, 0, []
    server = subprocess.Popen([binary, "serve", ledger, "--port", "0", "--today", found["today"], "--lang", "en"],
                              stdout=subprocess.PIPE, text=True)
    problems, refused = [], 0
    try:
        base = server.stdout.readline().strip()
        if found["unread"]:
            _, html = get(f"{base}trial-balance/")
            if "data-n" in html or 'role="alert"' not in html:
                problems.append("an incomplete ledger's numbers are shown")
        for case in found["cases"]:
            q = urllib.parse.urlencode({k: case[k] for k in ("time", "account", "filter", "conversion")})
            refused += case["pages"] is None
            for page in PAGES:
                status, html = get(f"{base}{page}/?{q}")
                if case["pages"] is None:
                    d = None if status == 400 and "data-n" not in html else f"Fava refuses the filter, Rava gives {status}"
                else:
                    d = differences(case["pages"][page], html) if status == 200 else f"Rava gives {status}"
                if d:
                    problems.append(f"{page} {({k: v for k, v in case.items() if k != 'pages'})}: {d}"[:1500])
    finally:
        server.kill()
        server.wait()
    return len(found["cases"]), refused, problems


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("adzuki", type=Path)
    ap.add_argument("paths", type=Path, nargs="+")
    ap.add_argument("--cases", type=int, default=5, help="random cases per ledger")
    ap.add_argument("--seed", type=int, default=1)
    ap.add_argument("--show", type=int, default=10, help="differences to print")
    ap.add_argument("--jobs", type=int, default=os.cpu_count(), help="ledgers checked at once")
    a = ap.parse_args()
    files = ledgers(a.paths)
    total = refused = differ = 0
    undefined: list[str] = []
    with tempfile.TemporaryDirectory() as tmp, ProcessPoolExecutor(a.jobs) as pool:
        jobs = [(a.adzuki.resolve(), f.resolve(), a.cases, a.seed, Path(tmp) / f"{i}.json") for i, f in enumerate(files)]
        for f, (n, r, problems) in zip(files, pool.map(one, jobs)):
            if isinstance(n, str):
                undefined.append(f"{f.name}: {n[:200]}")
                continue
            total, refused, differ = total + n, refused + r, differ + bool(problems)
            for p in problems[:1]:
                if differ <= a.show:
                    print(f"DIFF {f}: {p}")
    for u in undefined[:a.show]:
        print(f"undefined {u}")
    print(f"{len(files)} ledgers, {total} cases on {len(PAGES)} pages ({refused} refused by both sides' filters), "
          f"{len(undefined)} undefined, {differ} ledgers differ")
    return 1 if differ or not total else 0


if __name__ == "__main__":
    sys.exit(main())
