"""Diff the numbers Rava's pages show against Fava's (docs/rava.md) on many ledgers.

Usage: uv run rava_diff.py ADZUKI_BIN PATH... [--cases N] [--seed S] [--show N]

Each PATH is a ledger or a directory searched for *.beancount / *.bean. For each ledger it starts `adzuki serve`, asks
for the income statement, the balance sheet and the trial balance with random time, account and advanced filters,
conversions and intervals, and reads the numbers out of the HTML, each exactly and as it is rounded: which accounts are
shown and in which order, at market value the gains, the currencies without a column, the headline numbers and their
change since the period before, and the points of the charts. Fava's come from its Python API: its filtered ledger, its
trees, its charts, its `format_decimal`; what Rava shows of them is written here from docs/rava.md. A filter Fava refuses must be refused (400), with no numbers. Exit status: 0 when nothing differs.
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
    """What a page shows: `trees` by root (`[account, "own" / "total" / "", cells]`), `others` (`[currency, account,
    column, exact, shown]`), `stats` by name (`[amounts, changes]`), and the charts' `points`. A cell is `[currency,
    exact, shown, gain exact, gain shown]`."""

    def __init__(self) -> None:
        super().__init__()
        self.trees: dict[str, list] = {}
        self.others: list = []
        self.stats: dict[str, list] = {}
        self.points: list[dict] = []
        self.cells: list = []
        self.into: list | None = None
        self.other = self.change = False
        self.column = 0

    def handle_starttag(self, tag, attrs):
        a = dict(attrs)
        self.into = None
        if tag == "table":
            self.other = False
            if "data-root" in a:
                self.rows = self.trees.setdefault(a["data-root"], [])
            if "data-kind" in a:
                self.points.append({**{k[5:]: v for k, v in a.items() if k.startswith("data-")}, "columns": [], "rows": []})
        elif tag == "tr" and "data-account" in a:
            self.cells = []
            self.rows.append([a["data-account"], "own" if "data-own" in a else "total" if "data-total" in a else "", self.cells])
        elif tag == "tr" and "data-other" in a:
            self.other, self.column, self.holder = True, -1, (a["data-other"], a["data-holder"])
        elif tag == "tr" and "data-point" in a:
            self.points[-1]["rows"].append([a["data-point"]])
        elif tag == "tfoot":
            self.points[-1]["rows"].append(["sums"])
        elif tag == "div" and "data-stat" in a:
            self.stat = self.stats.setdefault(a["data-stat"], [[], []])
            self.cells, self.change = self.stat[0], False
        elif tag == "small":
            self.cells = self.stat[1]
        elif tag == "th" and "data-key" in a:
            self.points[-1]["columns"].append([a["data-key"], a["data-group"]])
        elif tag == "td":
            self.column += 1
            if "data-n" in a:
                self.points[-1]["rows"][-1].append([a["data-n"], ""])
                self.into = [self.points[-1]["rows"][-1][-1], 1]
        elif tag == "span" and "data-n" in a:
            if self.other:
                self.others.append([*self.holder, self.column, a["data-n"], ""])
                self.into = [self.others[-1], 4]
            elif a["class"] == "n":
                self.cells.append([a["data-currency"], a["data-n"], "", None, None])
                self.into = [self.cells[-1], 2]
            else:
                cell = next(c for c in self.cells if c[0] == a["data-currency"])
                cell[3:] = [a["data-n"], ""]
                self.into = [cell, 4]

    def handle_data(self, data):
        if self.into:
            cell, i = self.into
            cell[i] += data.strip().replace(",", "").replace("\u2212", "-")

    def handle_endtag(self, tag):
        self.into = None


class Fava:
    """What Fava's trees and charts make on Rava's pages, for one case."""

    def __init__(self, fl, filtered, conv: str, interval: str) -> None:
        from fava.core.conversion import conversion_from_str

        self.fl, self.filtered, self.f = fl, filtered, fl.fava_options
        self.c, self.with_cost, self.wanted = conversion_from_str(conv), conv == "at_value", interval
        o = fl.options
        self.roots = [o[f"name_{k}"] for k in ("assets", "liabilities", "equity", "income", "expenses")]
        self.turned = (self.roots[3], self.roots[1], self.roots[2], "Net Profit")
        self.end = filtered.date_range.end if filtered.date_range else None
        self.known = set(fl.attributes.accounts)
        # Rava turns the signs unless the ledger says not to (deviation 34)
        said = {str(e.values[0].value).replace("-", "_") for e in fl.all_entries_by_type.Custom
                if e.type == "fava-option" and e.values}
        self.invert = self.f.invert_income_liabilities_equity or "invert_income_liabilities_equity" not in said
        # and hides accounts without a balance unless it says to show them (deviation 35)
        self.zero_balance = self.f.show_accounts_with_zero_balance and "show_accounts_with_zero_balance" in said

    def sign(self, account: str) -> int:
        return -1 if self.invert and account.startswith(self.turned) else 1

    def turn(self, n: Decimal, account: str) -> Decimal:
        return n if self.sign(account) == 1 else -n

    def shown(self, n: Decimal, currency: str) -> str:
        s = self.fl.format_decimal(n, currency).replace(",", "")
        return s if Decimal(s) else s.lstrip("-")

    def signed(self, n: Decimal, currency: str) -> str:
        return ("+" if n > 0 else "") + self.shown(n, currency)

    def node(self, t):
        return t.serialise(self.c, self.fl.prices, self.filtered.end_date, with_cost=self.with_cost)

    def main_of(self, nodes: list) -> list[str]:
        """The currencies with columns: the operating ones there are, else the one most accounts have."""
        counts: dict[str, int] = {}

        def count(n) -> None:
            for c in [*n.balance.keys(), *(n.cost.keys() if n.cost is not None else ())]:
                counts[c] = counts.get(c, 0) + 1
            for x in n.children:
                count(x)
        for n in nodes:
            count(n)
        main = [c for c in dict.fromkeys(self.fl.options["operating_currency"]) if c in counts]
        return main or sorted(counts, key=lambda c: (-counts[c], c))[:1]

    def tree(self, root, main: list[str], in_order: bool) -> list:
        """A root's rows: its total, then the accounts under it."""
        def cells(n, own: bool) -> list:
            value = n.balance if own else n.balance_children
            cost = n.cost if own else n.cost_children
            out = []
            for c in main:
                if c not in value and (cost is None or c not in cost):
                    continue
                v = value.get(c, Decimal(0))
                g = v - cost.get(c, Decimal(0)) if cost is not None else None
                v, g = self.turn(v, n.account), g and self.turn(g, n.account)
                out.append([c, v, self.shown(v, c), *((g, self.signed(g, c)) if g else (None, None))])
            return out

        def ordered(n) -> list:
            if in_order or not main:
                return n.children
            return sorted(n.children, key=lambda x: -abs(x.balance_children.get(main[0], Decimal(0))))

        def add(n, depth: int) -> list:
            parts = [rows for x in ordered(n) if (rows := add(x, depth + 1))]
            meta = self.fl.accounts.get(n.account)
            closed = meta is not None and meta.close_date is not None and (self.end is None or meta.close_date < self.end)
            option = (n.account in self.known and (self.f.show_closed_accounts or not closed) and self.zero_balance
                      and (self.f.show_accounts_with_zero_transactions or n.has_txns))
            if not parts and not cells(n, True) and not cells(n, False) and not (
                    option and not n.balance and not n.balance_children):
                return []
            if len(parts) == 1 and not cells(n, True):
                return [[d - 1, *r] for d, *r in parts[0]]  # joined to the one account it holds
            own = [[depth + 1, n.account, "own", cells(n, True)]] if parts and cells(n, True) else []
            return [[depth, n.account, "", cells(n, False)], *own, *(r for rows in parts for r in rows)]

        rows = [r for x in ordered(root) for r in add(x, 0)]
        if cells(root, True):
            rows.insert(0, [0, root.account, "own", cells(root, True)])
        if len(rows) > 2 and sum(r[0] == 0 for r in rows) == 1 and rows[1][2] != "own":
            rows = rows[1:]  # a level that only holds everything else
        if not rows and not cells(root, False):
            return []
        return [[root.account, "total", cells(root, False)], *(r[1:] for r in rows)]

    def others(self, nodes: list, total, main: list[str]) -> list:
        """The other currencies: each root's total of one, then the accounts that have it."""
        held = []

        def hold(n, i: int) -> None:
            if n.balance:
                held.append((i, n))
            for x in n.children:
                hold(x, i)
        for i, n in enumerate(nodes):
            hold(n, i)
        out = []
        for c in sorted({c for _, n in held for c in n.balance.keys()} - set(main)):
            def cell(account: str, i: int, name: str, b) -> list:
                v = self.turn(b.get(c, Decimal(0)), account)
                return [c, name, i, v, self.shown(v, c)]
            out += [cell(n.account, i, "", n.balance_children) for i, n in enumerate([*nodes, *([total] if total else [])])]
            out += [cell(n.account, i, n.account, n.balance) for i, n in held if c in n.balance]
        return out

    def stat(self, b, account: str, main: list[str], old=None) -> list:
        amounts, changes = [], []
        for c in main:
            v = self.turn(b.get(c, Decimal(0)), account)
            amounts.append([c, v, self.shown(v, c), None, None])
            if old is not None:
                d = self.turn(b.get(c, Decimal(0)) - old.get(c, Decimal(0)), account)
                changes.append([c, d, self.signed(d, c), None, None])
        return [amounts, changes]

    def page(self, name: str, before) -> dict:
        t, closed, o = self.filtered.root_tree, self.filtered.root_tree_closed, self.fl.options
        assets, liabilities, equity, income, expenses = self.roots
        total, stats = None, {}
        if name == "income-statement":
            nodes, total = [self.node(t.get(income)), self.node(t.get(expenses))], self.node(t.net_profit(o, "Net Profit"))
        elif name == "balance-sheet":
            nodes = [self.node(closed.get(a)) for a in (assets, liabilities, equity)]
        else:
            total = self.node(t.get(""))
            nodes = total.children
        main = self.main_of(nodes)
        trees = {n.account: rows for n in nodes if (rows := self.tree(n, main, name == "trial-balance"))}
        others = self.others(nodes, total, main)
        if name == "income-statement":
            old = [None] * 3
            if before is not None:
                x = Fava(self.fl, before, "at_cost", self.wanted)
                x.c = self.c
                old = [x.node(n).balance_children for n in (before.root_tree.net_profit(o, "Net Profit"),
                                                           before.root_tree.get(income), before.root_tree.get(expenses))]
            stats = {k: self.stat(n.balance_children, n.account, main, p)
                     for k, n, p in zip(("net", "income", "expenses"), (total, *nodes), old)}
        elif name == "balance-sheet":
            net = {c: nodes[0].balance_children.get(c, Decimal(0)) + nodes[1].balance_children.get(c, Decimal(0)) for c in main}
            stats = {"worth": self.stat(net, "", main), "assets": self.stat(nodes[0].balance_children, assets, main),
                     "liabilities": self.stat(nodes[1].balance_children, liabilities, main)}
            if self.with_cost:
                gain = {c: nodes[0].balance_children.get(c, Decimal(0)) - nodes[0].cost_children.get(c, Decimal(0)) for c in main}
                stats["gain"] = [[[c, v, self.signed(v, c), None, None] for c, v in gain.items()], []]
        else:
            stats = {"total": self.stat(total.balance_children, "", main)}
        empty = not any(len(r) > 1 for r in trees.values()) and not others
        if empty:
            return {"trees": {}, "others": [], "stats": {}, "charts": {}}
        return {"trees": trees, "others": others, "stats": stats, "charts": {} if name == "trial-balance" else self.charts(name, main)}

    def charts(self, name: str, main: list[str]) -> dict:
        """Every interval's points, since the page says which it chose; the categories are every group a page may have."""
        from fava.util.date import get_interval

        interval, charts = get_interval(self.wanted, self.f.fiscal_year_end), self.fl.charts
        try:
            if name == "balance-sheet":
                points = charts.net_worth(self.filtered, interval, self.c)
                return {"interval": self.wanted, "main": main, "worth": [
                    [str(p.date), {c: self.amount(p.balance, c, "") for c in main}] for p in points]}
            groups = {"income": self.roots[3], "expenses": self.roots[4], "net": (self.roots[3], self.roots[4])}
            under = [a for a in self.known | set(self.filtered.root_tree) if a.startswith(f"{self.roots[4]}:")]
            groups |= {a: a for a in under if a.count(":") <= 2}
            out = {}
            for key, accounts in groups.items():
                account = self.roots[3] if key in ("income", "net") else ""
                out[key] = [[str(p.date), {c: self.amount(p.balance, c, account) for c in main}]
                            for p in charts.interval_totals(self.filtered, interval, accounts, self.c)]
        except Exception:  # noqa: BLE001 - Fava raises (deviation 20): Rava has no chart
            return {"interval": self.wanted, "main": []}
        return {"interval": self.wanted, "main": main, **out}

    def amount(self, b, c: str, account: str) -> list:
        v = self.turn(b.get(c, Decimal(0)), account)
        return [v, self.shown(v, c)]


def previous(time: str) -> str | None:
    """The year, quarter or month before the one `time` names."""
    m = re.fullmatch(r"(\d{4})(?:-(?:([Qq])([1-4])|(0[1-9]|1[0-2])))?", time.strip(), re.ASCII)
    if not m:
        return None
    y, q, n, month = int(m[1]), m[2], m[3], m[4]
    if n or month:
        count = 4 if q else 12
        y, k = divmod(y * count + int(n or month) - 2, count)
        return f"{y:04}-Q{k + 1}" if q else f"{y:04}-{k + 1:02}"
    return f"{y - 1:04}" if y > 1 else None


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
        interval = rng.choice(["year", "quarter", "month", "week", "day"])
        case = {"time": time, "account": account, "filter": advanced, "conversion": conv, "interval": interval}
        out.append(case)
        try:
            re.compile(f"(^|:){account}(:|$)")  # Fava does only when an entry has an account
            filtered = FilteredLedger(fl, account=account, filter=advanced, time=time)
        except (FilterError, re.error):
            case["pages"] = None
            continue
        before = previous(time)
        try:
            before = before and FilteredLedger(fl, account=account, filter=advanced, time=before)
        except FilterError:
            before = None
        fava = Fava(fl, filtered, conv, interval)
        case["pages"] = {p: fava.page(p, before) for p in PAGES}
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


def differences(want: dict, html: str) -> str | None:
    p = Rows()
    p.feed(html)
    for name, fava, rava in (("trees", want["trees"], p.trees), ("others", want["others"], p.others),
                             ("stats", want["stats"], p.stats)):
        fava, rava = plain(json.loads(json.dumps(fava, default=str))), plain(rava)
        if name == "stats":  # a difference of nothing: how many digits its zero has is nobody's business
            for cell in (c for x in (fava, rava) for both in x.values() for cells in both for c in cells):
                cell[1] = cell[1] if Decimal(cell[1]) else "0"
        if fava == rava:
            continue
        if isinstance(fava, dict):
            if fava.keys() != rava.keys():
                return f"{name}: {list(fava)} in Fava, {list(rava)} in Rava"
            key = next(k for k in fava if fava[k] != rava[k])
            fava, rava = fava[key], rava[key]
        for w, g in zip(fava, rava):
            if w != g:
                return f"{name}: Fava {w}, Rava {g}"
        return f"{name}: {len(fava)} in Fava, {len(rava)} in Rava: {(fava + rava)[min(len(fava), len(rava)):][:3]}"
    return charts_differ(want["charts"], p.points)


def plain(x):
    """The same with one way to write zero: which digits a sum of nothing has is nobody's business."""
    if isinstance(x, dict):
        return {k: plain(v) for k, v in x.items()}
    if isinstance(x, list):
        return [plain(v) for v in x]
    return "0" if isinstance(x, str) and re.fullmatch(r"-?0E[-+]\d+", x) else x


def charts_differ(want: dict, have: list[dict]) -> str | None:
    if not want:
        return "a chart without Fava's" if have else None
    if [t["currency"] for t in have] != want["main"]:
        return f"charts of {want['main']} in Fava, {[t['currency'] for t in have]} in Rava"
    for t in have:
        c = t["currency"]
        if t["interval"] != want["interval"]:
            return f"by {t['interval']}, not {want['interval']}"
        rows = [r for r in t["rows"] if r[0] != "sums"]
        rest = None
        for i, (key, group) in enumerate(t["columns"], 1):
            if key == "rest":
                rest = i
                continue
            fava = want[group or key]
            if len(fava) != len(rows):
                return f"{len(fava)} points in Fava, {len(rows)} in Rava"
            for (day, amounts), row in zip(fava, rows):
                if plain([str(x) for x in amounts[c]]) != plain(row[i]):
                    return f"{group or key} until {day}: Fava {amounts[c]}, Rava {row[i]}"
                if t["kind"] == "worth" and row[0] != day:
                    return f"a point on {row[0]}, not {day}"
        if t["kind"] == "flow":  # the categories, with the rest, are all the expenses
            for row in rows:
                parts = sum(Decimal(x[0]) for x in row[4:])
                if abs(parts - Decimal(row[2][0])) > Decimal("1e-9") * max(1, abs(parts)):
                    return f"{row[0]}: categories of {parts}, expenses of {row[2][0]}{'' if rest else ', nothing else'}"
    return None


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
            q = urllib.parse.urlencode({k: case[k] for k in ("time", "account", "filter", "conversion", "interval")})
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
