"""Diff the numbers Rava's pages show against Fava's (docs/rava.md) on many ledgers.

Usage: uv run rava_diff.py ADZUKI_BIN PATH... [--cases N] [--seed S] [--show N]

Each PATH is a ledger or a directory searched for *.beancount / *.bean. For each ledger it starts `adzuki serve`, asks
for the income statement, the balance sheet and the trial balance with random time, account and advanced filters,
conversions and intervals, and reads the numbers out of the HTML, each exactly and as it is rounded: which accounts are
shown and in which order, at market value the gains, the currencies without a column, the headline numbers and their
change since the period before, and the points of the charts. Fava's come from its Python API: its filtered ledger, its
trees, its charts, its `format_decimal`; what Rava shows of them is written here from docs/rava.md.
It asks for the journal and a random account's page too (its journal, changes or balances by interval, either order, any
page), and reads every entry (its text, tags, links, metadata, postings, change and balance), the headline numbers, the
charts' points and the accounts by interval; and some entries' own pages: their source, and the balances before and
after them. The pages of lists (holdings, a query, prices, events, documents, statistics, options, errors) are in rava_lists.py.
A filter Fava refuses must be refused (400), with no numbers. Exit status: 0 when nothing differs.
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
import rava_lists
from filter_cases import filters
from report_diff import conversions, periods

PER_PAGE = 500  # entries on a page of a journal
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
        if "data-root" in a:  # a table, or a part of the one with a column for each currency
            self.rows = self.trees.setdefault(a["data-root"], [])
        if tag == "table":
            self.other = False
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
        elif tag == "small" and a.get("class") == "besides":
            self.cells = []  # the other currencies' line is Rava's own; Fava's figure has no such part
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
        if len(main) > 2:  # of many currencies the first, and those there is something in
            stats = {k: [[a for i, a in enumerate(v) if i == 0 or a[1]] for v in both] for k, both in stats.items()}
            stats = {k: [now, change[:1]] for k, (now, change) in stats.items()}  # the others' are left out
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
            under = [a for a in self.known | set(self.filtered.root_tree) if a.startswith((f"{self.roots[3]}:", f"{self.roots[4]}:"))]
            groups |= {a: a for a in under if a.count(":") <= 2}
            out = {}
            of = charts.interval_totals(self.filtered, interval, self.roots[4], self.c)
            out["budget"] = [[str(p.date), {c: [p.budgets.get(c, Decimal(0)), self.shown(p.budgets.get(c, Decimal(0)), c)] for c in main}]
                             for p in of]
            for key, accounts in groups.items():
                account = self.roots[3] if key in ("income", "net") or key.startswith(f"{self.roots[3]}:") else ""
                out[key] = [[str(p.date), {c: self.amount(p.balance, c, account) for c in main}]
                            for p in charts.interval_totals(self.filtered, interval, accounts, self.c)]
        except Exception:  # noqa: BLE001 - Fava raises (deviation 20): Rava has no chart
            return {"interval": self.wanted, "main": []}
        return {"interval": self.wanted, "main": main, **out}

    def amount(self, b, c: str, account: str) -> list:
        v = self.turn(b.get(c, Decimal(0)), account)
        return [v, self.shown(v, c)]


class Listed(HTMLParser):
    """What the journal and an account's page show: `entries` (dicts), the `total` of them, `stats`, the charts'
    `points` by kind (`[name, [[exact, shown] or None by currency]]`), and the accounts by interval (`columns`, `wide`:
    `[account, own, [[currency, exact, shown]] by column]`)."""

    FIELDS = ("payee", "of", "text", "mark", "posting", "units", "cost", "price")

    def __init__(self) -> None:
        super().__init__()
        self.entries: list[dict] = []
        self.total = 0
        self.stats: dict[str, list] = {}
        self.points: dict[str, list] = {}
        self.currencies: list[str] = []
        self.columns: list[str] = []
        self.wide: list = []
        self.budgeted: list[str] = []  # the currencies of `limits`, the budgets of each interval
        self.limits: list = []
        self.within: dict = {}  # the budgets in the table by interval
        self.table = ""
        self.amounts: list = []
        self.into = None  # called with the text that follows
        self.spans: list = []

    def handle_starttag(self, tag, attrs):
        a = dict(attrs)
        cls = a.get("class", "")
        if tag == "table":
            self.table = cls
            if cls == "journal":
                self.total = int(a["data-total"])
            elif cls == "points":
                self.rows = self.points.setdefault(a["data-kind"], [])
                self.interval, self.currencies, self.budgeted, self.limits = a["data-interval"], [], [], []
        elif tag == "div" and "data-stat" in a:
            self.table, self.amounts = "stats", self.stats.setdefault(a["data-stat"], [])
        elif tag == "small":
            self.amounts = self.stats.setdefault("before", [])
        elif self.table == "journal":
            self.entry(tag, a, cls)
        elif self.table == "points":
            if "data-budget" in a:
                if tag == "td":
                    self.limits[-1].append([a["data-budget"], ""])
                    self.into = self.adder(self.limits[-1][-1], 1)
                else:
                    self.budgeted.append(a["data-budget"])
            elif tag == "th" and a["scope"] == "col":
                self.into = self.currencies.append
            elif tag == "tr" and "data-point" in a:
                self.rows.append([a["data-point"], []])
                self.limits.append([])
            elif tag == "td" and self.rows:
                self.rows[-1][1].append([a["data-n"], ""] if "data-n" in a else None)
                if "data-n" in a:
                    self.into = self.adder(self.rows[-1][1][-1], 1)
        elif self.table == "wide":
            if tag == "th" and a["scope"] == "col":
                self.columns.append("")
                self.into = self.adder(self.columns, -1)
            elif tag == "tr" and "data-wide" in a:
                self.wide.append([a["data-wide"], "data-own" in a, []])
            elif tag == "td" and self.wide:
                self.amounts = []
                self.wide[-1][2].append(self.amounts)
        if "data-limit" in a:
            row = self.wide[-1]
            self.within[f"{row[0]} {row[1]} {len(row[2]) - 1} {a['data-currency']}"] = [a["data-limit"], ""]
            self.into = self.adder(self.within[f"{row[0]} {row[1]} {len(row[2]) - 1} {a['data-currency']}"], 1)
        if tag == "span" and "data-n" in a and self.table in ("stats", "wide", "journal"):
            self.amounts.append([a["data-currency"], a["data-n"], ""])
            self.into = self.adder(self.amounts[-1], 2)
        if tag == "span":
            self.spans.append(cls)
        elif tag == "i" and self.table in ("stats", "wide", "journal") and self.spans[-1:] == ["n"]:
            self.into = None  # the currency beside a number

    def entry(self, tag, a, cls):
        e = self.entries[-1] if self.entries else None
        if tag == "tbody":
            self.entries.append({"index": int(a["data-entry"]), "kind": a["data-kind"], "date": "", "flag": "", "payee": "",
                                 "text": "", "of": [], "mark": [], "checked": [], "off": [], "change": [], "balance": [],
                                 "postings": [], "meta": []})
        elif tag == "td" and cls in ("date", "flag"):
            self.into = self.adder(e, cls)
        elif tag == "td" and cls in ("change", "balance"):
            self.amounts = e[cls]
        elif tag == "span" and cls in ("checked", "off"):
            self.amounts = e[cls]
        elif cls in ("payee", "text"):
            self.into = self.adder(e, cls)
        elif cls in ("of", "mark"):
            e[cls].append("")
            self.into = self.adder(e[cls], -1)
        elif tag == "li":
            e["postings"].append({"flag": "", "posting": "", "units": "", "cost": "", "price": "", "meta": []})
            self.meta = e["postings"][-1]["meta"]
        elif tag == "i" and e["postings"] and self.spans[-1:] != ["n"]:
            self.into = self.adder(e["postings"][-1], "flag")
        elif cls in ("posting", "units", "cost", "price"):
            self.into = self.adder(e["postings"][-1], cls)
        elif tag == "tr" and e:
            self.meta = e["meta"]
        elif tag == "dt":
            self.meta.append(["", ""])
            self.into = self.adder(self.meta[-1], 0)
        elif tag == "dd":
            self.into = self.adder(self.meta[-1], 1)

    @staticmethod
    def adder(holder, key):
        def add(text):
            holder[key] += text
        return add

    def handle_data(self, data):
        if self.into:
            self.into(data)

    def handle_endtag(self, tag):
        if tag == "span" and self.spans:
            self.spans.pop()
        if tag not in ("a", "wbr"):
            self.into = None


def touched(e, change, balance, within) -> dict:
    """The balance after an entry as Rava shows it: in what it changes, else moves within, else checks, else the only one."""
    if names := set(change.keys()) or within(e):
        return {c: balance.get(c, Decimal(0)) for c in names}
    if len(balance) == 1:
        return dict(balance.items())
    checked = e.amount.currency if type(e).__name__ == "Balance" else None
    return {c: n for c, n in balance.items() if c == checked}


def number(s: str) -> str:
    return s.replace(",", "").replace("\u2212", "-").strip()


def same(rows: list) -> list:
    """Amounts `[currency, exact, shown]` as compared: by currency, any zero alike."""
    return sorted([c, "0" if not Decimal(n) else str(Decimal(n)), number(t)] for c, n, t in rows)


class Entries:
    """What Fava's journals, account charts and interval balances make on Rava's journal and account pages."""

    def __init__(self, fava: Fava) -> None:
        self.fava, self.fl, self.filtered = fava, fava.fl, fava.filtered

    def amounts(self, b, account: str) -> list:
        return [[c, str(v), self.fava.shown(v, c)] for c, n in b.items() for v in [self.fava.turn(n, account)]]

    def entry(self, index: int, e, account: str | None) -> dict:
        from beancount.core import data
        from fava.template_filters import basename, meta_items

        kind = type(e).__name__.lower()

        def amount(a) -> str:
            return "" if a is None else f"{a.number:f} {a.currency}"

        def meta(m) -> list:
            say = {True: "TRUE", False: "FALSE", None: ""}
            return [[k, say[v] if v is None or isinstance(v, bool) else amount(v) if isinstance(v, data.Amount) else str(v)]
                    for k, v in meta_items(m)]
        out = {"index": index, "kind": kind, "date": str(e.date), "flag": "", "payee": "", "text": "", "of": [], "mark": [],
               "checked": [], "off": [], "postings": [], "meta": meta(e.meta)}
        if kind in ("transaction", "note", "document"):
            out["mark"] = [f"#{t}" for t in sorted(e.tags or ())] + [f"^{x}" for x in sorted(e.links or ())]
        if kind == "transaction":
            out |= {"flag": e.flag, "payee": e.payee or "", "text": e.narration or ""}
            for p in e.postings:
                cost = p.cost and f"{p.cost.number:f} {p.cost.currency}" + (f", {p.cost.date}" if p.cost.date else "") + (
                    f', "{p.cost.label}"' if p.cost.label else "")
                out["postings"].append({"flag": p.flag or "", "posting": p.account, "units": amount(p.units), "cost": cost or "",
                                        "price": amount(p.price), "meta": meta(p.meta)})
        elif kind in ("open", "close", "note", "document"):
            out["of"] = [e.account]
            out["text"] = e.comment if kind == "note" else basename(e.filename) if kind == "document" else ""
        elif kind == "balance":
            out["of"] = [e.account]
            for key, a in (("checked", e.amount), ("off", e.diff_amount)):
                if a is not None:
                    n = self.fava.turn(a.number, e.account) if account is not None else a.number
                    out[key] = [[a.currency, str(n), self.fava.shown(n, a.currency)]]
        elif kind == "pad":
            out["of"] = [e.account, e.source_account]
        elif kind == "event":
            out["text"] = f"{e.type}: {e.description}"
        elif kind == "query":
            out["text"] = e.name
        elif kind == "commodity":
            out["text"] = e.currency
        elif kind == "custom":
            values = [(v.dtype, meta({"x": v.value})[0][1]) for v in e.values or ()]
            account_type = "<AccountDummy>"
            out["of"] = [v for t, v in values if str(t) == account_type]
            out["text"] = " ".join([e.type, *(v for t, v in values if str(t) != account_type)])
        return out

    def slice(self, entries: list, page: int, oldest: bool) -> list:
        page = min(page, max(1, -(-len(entries) // PER_PAGE)))
        return (entries if oldest else entries[::-1])[(page - 1) * PER_PAGE:page * PER_PAGE]

    def journal(self, page: int, oldest: bool) -> dict:
        from fava.core.inventory import CounterInventory

        entries = list(enumerate(self.filtered.entries_without_prices))
        rows = []
        for i, e in self.slice(entries, page, oldest):
            moved: dict[str, Decimal] = {}
            for p in getattr(e, "postings", ()):
                one = CounterInventory()
                one.add_position(p)
                for c, n in self.fava.c.apply(one, self.fl.prices, e.date).items():
                    if n > 0:
                        moved[c] = moved.get(c, Decimal(0)) + n
            rows.append(self.entry(i, e, None) | {"change": [[c, str(n), self.fava.shown(n, c)] for c, n in moved.items()],
                                                  "balance": []})
        return {"entries": rows, "total": len(entries)}

    def account(self, name: str, view: str, page: int, oldest: bool, before) -> dict | None:
        from fava.core.inventory import CounterInventory
        from fava.util.date import get_interval

        fl, c = self.fl, self.fava.c
        lines = fl.account_journal(self.filtered, name, c, with_children=self.fava.f.account_journal_include_children)
        everything = fl.account_journal(self.filtered, name, c, with_children=True)
        node = self.fava.node(self.filtered.root_tree.get(name))
        used = {a for e in fl.all_entries for p in getattr(e, "postings", ()) for a in [p.account]} | {
            e.account for e in fl.all_entries if type(e).__name__ in ("Open", "Close")}
        if not any(a == name or a.startswith(name + ":") for a in used) and not lines and not node.children and not node.has_txns:
            return None
        out: dict = {"entries": [], "total": 0, "stats": {}, "columns": [], "wide": []}
        turned = self.fava.sign(name) == -1
        # what came and went, without what the period opens with
        up, down, net = {}, {}, {}
        begin = self.filtered.date_range and self.filtered.date_range.begin
        for _, e, change, _ in everything:
            if begin and e.date < begin:
                continue
            for x, n in change.items():
                n = -n if turned else n
                net[x] = net.get(x, Decimal(0)) + n
                into, n = (up, n) if n > 0 else (down, -n)
                into[x] = into.get(x, Decimal(0)) + n
        balance = {x: -n if turned else n for x, n in node.balance_children.items()}
        if name.split(":")[0] in self.fava.roots[3:]:
            stats = {"total": balance}
            if before is not None:
                old = Fava(fl, before, "at_cost", self.fava.wanted)
                old.c = c
                t = old.node(before.root_tree.get(name)).balance_children
                stats["before"] = {x: self.fava.turn(node.balance_children.get(x, Decimal(0)) - t.get(x, Decimal(0)), name)
                                   for x in {*node.balance_children.keys(), *t.keys()}}
        else:
            stats = {"balance": balance, "up": up, "down": down} | ({"change": net} if begin else {})
        r = self.filtered.date_range
        if r:
            limits = {x: self.fava.turn(n, name) for x, n in fl.budgets.calculate_children(name, r.begin, r.end).items()}
            stats |= {"budget": limits, "left": {x: n - balance.get(x, Decimal(0)) for x, n in limits.items()}}
        out["stats"] = {k: [[x, str(n), self.fava.shown(n, x)] for x, n in v.items() if n] for k, v in stats.items()}
        charts = fl.charts
        point = lambda p: [str(p.date), {x: [str(n), self.fava.shown(n, x)] for x, v in p.balance.items()  # noqa: E731
                                         for n in [-v if turned else v]}]
        out["balances"] = [point(p) for p in charts.linechart(self.filtered, name, c)]
        interval = get_interval(self.fava.wanted, self.fava.f.fiscal_year_end)
        budget = lambda b: {x: [str(n), self.fava.shown(n, x)] for x, v in b.items() for n in [-v if turned else v]}  # noqa: E731
        out["limits"], out["within"] = [], {}
        try:
            out["limits"] = [budget(p.budgets) for p in charts.interval_totals(self.filtered, interval, name, c)]
            out["changes"] = [point(p) for p in charts.interval_totals(self.filtered, interval, name, c)]
            trees, ranges = fl.interval_balances(self.filtered, interval, name, accumulate=view == "balances")
        except Exception:  # noqa: BLE001 - Fava raises (deviation 20): Rava has none
            out["changes"], trees, ranges = [], [], []
        if view:
            trees, ranges = trees[:100], ranges[:100]
            nodes = [t.get(name).serialise(c, fl.prices, r.end_inclusive, with_cost=False) for t, r in zip(trees, ranges)]
            out["columns"] = [str(r.begin) for r in ranges]
            cells: dict[tuple[str, bool], list] = {}

            def put(n, i: int) -> None:
                for own, b in ((False, n.balance_children), (True, n.balance)):
                    if b and (not own or n.children):
                        cells.setdefault((n.account, own), [[] for _ in nodes])[i] = self.amounts(b, name)
                for x in n.children:
                    put(x, i)
            for i, n in enumerate(nodes):
                put(n, i)
            for a, _ in list(cells):  # an account whose subaccounts add up to nothing is there for them
                while a != name:
                    a = a.rsplit(":", 1)[0]
                    cells.setdefault((a, False), [[] for _ in nodes])
            shown = {a for a, _ in cells}
            for a, own in cells:
                if own and not any(x.startswith(a + ":") for x in shown):
                    continue
                spread = fl.budgets.calculate if own else fl.budgets.calculate_children
                for i, r in enumerate(ranges):
                    for x, n in spread(a, (ranges[-1] if view == "balances" else r).begin, r.end).items():
                        if n:
                            out["within"][f"{a} {own} {i} {x}"] = [str(-n if turned else n), self.fava.shown(-n if turned else n, x)]
            out["wide"] = [[a, own, v] for (a, own), v in cells.items()
                           if not own or any(x.startswith(a + ":") for x in shown)]
        else:
            def within(e) -> set:
                deep = self.fava.f.account_journal_include_children
                names = set()
                for p in getattr(e, "postings", ()):
                    if p.account == name or deep and p.account.startswith(name + ":"):
                        one = CounterInventory()
                        one.add_position(p)
                        names |= set(c.apply(one, fl.prices, e.date).keys())
                return names

            out["entries"] = [self.entry(i, e, name) | {"change": self.amounts(ch, name), "balance": self.amounts(touched(e, ch, b, within), name)}
                              for i, e, ch, b in self.slice(lines, page, oldest)]
            out["total"] = len(lines)
        return out


def listed_differ(want: dict | None, status: int, html: str) -> str | None:
    if want is None:
        return None if status == 404 and "data-n" not in html else f"an unknown account gives {status}"
    if status != 200:
        return f"Rava gives {status}"
    p = Listed()
    p.feed(html)
    if len(p.entries) != len(want["entries"]) or p.total != want["total"]:
        return f"{len(want['entries'])} of {want['total']} entries in Fava, {len(p.entries)} of {p.total} in Rava"
    if want["unordered"]:
        # deviation 12: these plugins open, close and check accounts in the order of a set, and pads then pad in it
        padding = re.compile(r"\(Padding inserted ").match
        key = lambda e: (e["date"], e["text"], e["of"], same(e["checked"]))  # noqa: E731
        for x in (want["entries"], p.entries):
            days = {e["date"] for e in x if padding(e["text"])}
            for kind in ("open", "close", "balance", "transaction"):
                mine = [e["kind"] == kind and (kind != "transaction" or bool(padding(e["text"]))) for e in x]
                in_order = iter(sorted((e for e, m in zip(x, mine) if m), key=key))
                x[:] = [next(in_order) | {"index": e["index"]} if m else e for e, m in zip(x, mine)]
            for e in x:
                if e["date"] in days:
                    e["balance"] = []
    for f, r in zip(want["entries"], p.entries):
        for e in (f, r):
            for k in ("change", "balance", "checked", "off"):
                e[k] = same(e[k])
        if f["kind"] != "transaction":
            r["flag"] = ""
        r["postings"] = [x | {k: number(x[k]) if k == "units" else re.sub(r"(?<=\d),(?=\d{3})", "", x[k]).replace("\u2212", "-")
                              for k in ("units", "cost", "price")} for x in r["postings"]]
        for m in [r["meta"], *(x["meta"] for x in r["postings"])]:
            m[:] = [[k, plain_text(v)] for k, v in m]
        # the sums of what those pads came to are in their order too
        if want["unordered"] and re.match(r"(Opening|Transfer) balance for |Conversion for ", f["text"]):
            for e in (f, r):
                e["postings"].sort(key=str)
        for m in [f["meta"], *(x["meta"] for x in f["postings"])]:
            m[:] = [[k, plain_text(v)] for k, v in m]
        if f["kind"] == "custom":
            r["text"] = re.sub(r"(?<=\d),(?=\d{3})", "", r["text"]).replace("\u2212", "-")
        for k in f:
            if f[k] != r[k]:
                return f"entry {f['index']} ({f['kind']}) {k}: Fava {f[k]}, Rava {r[k]}"
    if "stats" not in want:
        return None
    for k, v in want["stats"].items():
        have = [a for a in same(p.stats.get(k, [])) if a[1] != "0"]
        fava = same(v)
        if k in ("change", "before"):  # with a sign
            have = [[c, n, t.lstrip("+")] for c, n, t in have]
        if want["unordered"]:  # what order it was summed in shows in its last zeros
            fava, have = ([[c, str(Decimal(n).normalize()), t] for c, n, t in x] for x in (fava, have))
        if fava != have:
            return f"stat {k}: Fava {fava}, Rava {have}"
    for i, (f, r) in enumerate(zip(want["limits"], p.limits)):
        r = {c: [n, number(t)] for c, (n, t) in zip(p.budgeted, r)}
        if {c: x for c, x in f.items() if Decimal(x[0])} != {c: x for c, x in r.items() if Decimal(x[0])}:
            return f"budget of interval {i}: Fava {f}, Rava {r}"
    if want["within"] != (have := {k: [n, number(t).lstrip("/ ")] for k, (n, t) in p.within.items()}):
        k = next(k for k in {**want["within"], **have} if want["within"].get(k) != have.get(k))
        return f"budget {k}: Fava {want['within'].get(k)}, Rava {have.get(k)}"
    if extra := {k for k, v in p.stats.items() if any(Decimal(a[1]) for a in v)} - want["stats"].keys():
        return f"stats {extra} Fava has no numbers for"
    for kind, fava in (("balance", want["balances"]), ("change", want["changes"] if want["balances"] else [])):
        have = p.points.get(kind, [])
        if len(fava) != len(have):
            return f"{kind}: {len(fava)} points in Fava, {len(have)} in Rava"
        for (day, f), (name, cells) in zip(fava, have):
            r = {c: ["0" if not Decimal(x[0]) else x[0], number(x[1])] for c, x in zip(p.currencies, cells) if x}
            f = {c: ["0" if not Decimal(x[0]) else x[0], x[1]] for c, x in f.items()}
            if f != r or (kind == "balance" and name != day):
                return f"{kind} until {day} ({name}): Fava {f}, Rava {r}"
    have = [[a, own, [same(c) for c in cells]] for a, own, cells in p.wide]
    fava = [[a, own, [same(c) for c in cells]] for a, own, cells in want["wide"]]
    if fava and len(p.columns) != len(want["columns"]):
        return f"{len(want['columns'])} intervals in Fava, {len(p.columns)} in Rava"
    for begin, name in zip(want["columns"], p.columns):
        if fava and name[:4] != begin[:4]:
            return f"the interval from {begin} is {name}"
    if sorted(fava) != sorted(have):
        w, g = next(((w, g) for w, g in zip(sorted(fava), sorted(have)) if w != g), (len(fava), len(have)))
        return f"by interval: Fava {w}, Rava {g}"
    return None


def plain_text(s: str) -> str:
    """A metadata value with its numbers written one way."""
    m = re.fullmatch(r"([-\u2212]?[\d,]+(?:\.\d*)?)( [A-Z][A-Z0-9'._-]*)?", s)
    return number(m[1]) + (m[2] or "") if m else s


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


def accounts_of(e) -> list[str]:
    if type(e).__name__ == "Transaction":
        return [p.account for p in e.postings]
    return [e.account] if hasattr(e, "account") else []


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
        entries = Entries(fava)
        names = sorted({a for e in fl.all_entries for a in accounts_of(e)}) or ["Assets"]
        name = rng.choice([*names, rng.choice(names).rsplit(":", 1)[0], rng.choice(names).split(":")[0], "Assets:Nowhere"])
        view, oldest = rng.choice(["", "", "changes", "balances"]), rng.random() < 0.5
        page = rng.choice([1, 1, 2, 3, 99])
        unordered = any(
            p.rsplit(".", 1)[-1] in ("close_tree", "check_drained", "auto_accounts", "auto", "pedantic")
            for p, _ in o["plugin"])
        case |= {"name": name, "view": view, "order": "asc" if oldest else "", "page": page,
                 "lists": rava_lists.of_case(fl, filtered, rng),
                 "journal": entries.journal(page, oldest), "of": entries.account(name, view, page, oldest, before)}
        case["limits"] = []
        if r := filtered.date_range:
            tree = fava.node(filtered.root_tree.get(fava.roots[4]))

            def spent(n, a: str):
                return n.balance_children if n.account == a else next(
                    (x for k in n.children if (x := spent(k, a)) is not None), None)
            for a in fl.budgets._budget_entries:  # noqa: SLF001
                if (a + ":").startswith(fava.roots[4] + ":"):
                    for c, n in fl.budgets.calculate_children(a, r.begin, r.end).items():
                        if n > 0:
                            s = (spent(tree, a) or {}).get(c, Decimal(0))
                            case["limits"].append([a, s, n - s, c])
        case["export"] = export_of(filtered, not account and not advanced, [str(e.message) for e in fl.load_errors],
                                   o["plugin_processing_mode"] == "raw")
        for x in (case["journal"], case["of"]):
            if x is not None:
                x["unordered"] = unordered
        case["lists"]["unordered"] = unordered
    return {"today": str(today), "unread": 0, "cases": out, "entries": entries_of(fl, rng)}


def entries_of(fl, rng: random.Random) -> list:
    """Some entries' source and what Fava says of the balances around them: `[index, source, before, after]`."""
    from beancount.core import data
    from fava.beans.funcs import hash_entry
    from fava.core.file import get_entry_slice

    if any(p.rsplit(".", 1)[-1] in ("close_tree", "check_drained", "auto_accounts", "auto", "pedantic") for p, _ in fl.options["plugin"]):
        return []  # deviation 12
    all_ = [e for e in fl.all_entries if not isinstance(e, data.Price)]  # as the journal counts them
    out = []
    for i in rng.sample(range(len(all_)), min(6, len(all_))):
        e = all_[i]
        try:
            source = get_entry_slice(e).slice
        except Exception:  # noqa: BLE001 - a plugin's: in no file
            source = None
        if getattr(e, "flag", "") == "P":
            source = None  # Fava opens the pad it came of (deviation 43)
        before = after = None
        if isinstance(e, (data.Transaction, data.Balance)):
            hashed = hash_entry(e)
            if sum(hash_entry(x) == hashed for x in all_) > 1:
                continue  # Fava can't tell which
            try:
                _, before, after = fl.context(hashed)
            except Exception:  # noqa: BLE001 - a lot without a date, which Fava can't write
                continue
            after = before if after is None else after
        out.append([i, source, before, after])
    return out


POSITION = re.compile(r", (?![^{]*\})")


def positions(texts: list[str]) -> list[str]:
    return sorted(re.sub(r"(?<![\w.-])-?\d+(\.\d+)?(E[-+]?\d+)?(?![\w-])", lambda m: f"{Decimal(m[0]).normalize():f}", t) for t in texts)


class Own(HTMLParser):
    """An entry's page: its source and `context`: `[account, before, after]`."""

    def __init__(self) -> None:
        super().__init__()
        self.source, self.context, self.at = "", [], ""

    def handle_starttag(self, tag, attrs):
        a = dict(attrs)
        if tag == "tr" and "data-context" in a:
            self.context.append([a["data-context"]])
        if tag == "td" and self.context:
            self.context[-1].append("")
        self.at = tag

    def handle_endtag(self, tag):
        self.at = ""

    def handle_data(self, data):
        if self.at == "textarea":
            self.source += data
        elif self.at == "td" and self.context:
            self.context[-1][-1] += data


def entry_differs(want: list, base: str) -> str | None:
    i, source, before, after = want
    _, html = get(f"{base}journal/?order=asc&page={i // PER_PAGE + 1}")
    m = re.search(rf'<tbody [^>]*data-entry="{i}"[^>]*>', html)
    id_ = m and re.search(r'data-id="(\d+)"', m[0])
    if not id_:
        return None if source is None else f"entry {i} is in a file, and can't be opened"
    status, html = get(f"{base}entry/{id_[1]}/")
    if status != 200:
        return f"entry {i}: Rava gives {status}"
    p = Own()
    p.feed(html)
    tidy = lambda s: s.replace("\r\n", "\n").strip("\n").rstrip()  # noqa: E731
    if source is not None and tidy(source) != tidy(p.source):
        return f"entry {i}: source in Fava {source!r}, in Rava {p.source!r}"
    # Rava groups thousands and writes a minus sign, as it does every other figure
    plain = lambda t: re.sub(r"(?<=\d),(?=\d{3})", "", t).replace("\u2212", "-")  # noqa: E731
    have = {a: [positions([x for x in POSITION.split(plain(t)) if x != "0"]) for t in (b, c)] for a, b, c in p.context}
    fava = {a: [positions(before[a]), positions(after[a])] for a in before or {}}
    return None if fava == have else f"entry {i}: around it in Fava {fava}, in Rava {have}"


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
        rests = set()
        for i, (key, group) in enumerate(t["columns"], 1):
            if key in ("rest", "other-income"):
                rests.add(key)
                continue
            fava = want[group or key]
            if len(fava) != len(rows):
                return f"{len(fava)} points in Fava, {len(rows)} in Rava"
            for (day, amounts), row in zip(fava, rows):
                if plain([str(x) for x in amounts[c]]) != plain(row[i]):
                    return f"{group or key} until {day}: Fava {amounts[c]}, Rava {row[i]}"
                if t["kind"] == "worth" and row[0] != day:
                    return f"a point on {row[0]}, not {day}"
        if t["kind"] == "flow" and any(Decimal(a[c][0]) for _, a in want["budget"]) != any(k == "budget" for k, _ in t["columns"]):
            return f"a budget in {c} on one side only"
        if t["kind"] == "flow":  # the categories, with the rest, are all the expenses, and the sources all the income
            for row in rows:
                for at, name, rest in ((2, "category", "rest"), (1, "source", "other-income")):
                    parts = sum(Decimal(x[0]) for x, (k, _) in zip(row[4:], t["columns"][3:]) if k in (name, rest))
                    if abs(parts - Decimal(row[at][0])) > Decimal("1e-9") * max(1, abs(parts)):
                        return f"{row[0]}: {name} sums of {parts}, all of {row[at][0]}{'' if rest in rests else ', nothing else'}"
    return None


class Limits(HTMLParser):
    """The income statement's budgets: `[account, currency, left, spent]`."""

    def __init__(self) -> None:
        super().__init__()
        self.rows: list = []

    def handle_starttag(self, tag, attrs):
        a = dict(attrs)
        if "data-budgeted" in a:
            self.rows.append([a["data-budgeted"]])
        elif "data-spent" in a:
            self.rows[-1].append(a["data-spent"])
        elif "data-left" in a:
            self.rows[-1] += [a["data-left"], a["data-currency"]]


def limits_differ(want: list, html: str) -> str | None:
    p = Limits()
    p.feed(html)
    tidy = lambda rows: sorted([a, c, Decimal(s), Decimal(n)] for a, s, n, c in rows)  # noqa: E731
    fava, rava = tidy(want), tidy(p.rows)
    return None if fava == rava else f"budgets: Fava {fava}, Rava {rava}"


def held(entries) -> dict[str, str]:
    """Every account's lots, the empty ones left out."""
    lots: dict[tuple, Decimal] = {}
    for e in entries:
        for p in getattr(e, "postings", ()):
            c = p.cost and (p.cost.number, p.cost.currency, p.cost.date or e.date, p.cost.label)
            key = (p.account, p.units.currency, str(c and (c[0].normalize(), *map(str, c[1:]))))
            lots[key] = lots.get(key, Decimal(0)) + p.units.number
    return {" ".join(k): str(n.normalize()) for k, n in sorted(lots.items()) if n}


def export_of(filtered, whole: bool, said: list[str], raw: bool) -> dict:
    """What the exported journal must load to: the same lots when no transaction was left out, else that it parses."""
    from beancount.core import data

    return {"held": held(filtered.entries) if whole else None, "sound": whole and not said and not filtered.date_range, "said": said,
            "count": sum(raw or not isinstance(e, data.Pad) for e in filtered.entries)}


def export_differs(want: dict, status: int, text: str, dest: Path) -> str | None:
    if status != 200:
        return f"export: Rava gives {status}"
    pid = os.fork()
    if pid == 0:  # Beancount may crash
        try:
            from beancount import loader
            from beancount.parser import parser

            parsed, wrong, _ = parser.parse_string(text)
            entries, errors, _ = loader.load_string(text)
            dest.write_text(json.dumps([len(parsed), [str(e.message) for e in wrong], held(entries), [str(e.message) for e in errors]]))
            os._exit(0)
        except BaseException as e:  # noqa: BLE001
            dest.write_text(f"{type(e).__name__}: {e}")
            os._exit(3)
    _, status = os.waitpid(pid, 0)
    if status:
        return f"export: Beancount fails to load it: {dest.read_text()[:200]}"
    count, wrong, have, errors = json.loads(dest.read_text())
    # an account written before the option that renames its root, which only the whole file's options find wrong
    # or what is as wrong in the ledger
    wrong = [m for m in wrong if not m.startswith("Invalid account name") and m not in want["said"]]
    errors = [m for m in errors if not m.startswith("File does not exist")]
    if wrong or count != want["count"]:
        return f"export: {want['count']} entries, {count} parsed: {wrong[:2]}"
    # an amount left out was filled in beside a short lot of the same commodity; written, it is a sale from that lot,
    # and one of another cost finds none
    unsold = re.compile(r"Not enough lots to reduce|No position matches .* against balance \((.*, )?-\d", re.S)
    short = any(unsold.match(m) for m in errors) and any(
        n.startswith("-") and not k.endswith(" None") for k, n in (want["held"] or {}).items())
    if want["held"] is not None and have != want["held"] and not short:
        k = next(k for k in {**have, **want["held"]} if have.get(k) != want["held"].get(k))
        return f"export: {k}: Fava {want['held'].get(k)}, exported {have.get(k)}; {errors[:2]}"
    return f"export: {errors[:2]}" if want["sound"] and errors else None


def said(case: dict) -> dict:
    return {k: v for k, v in case.items() if k not in ("pages", "journal", "of", "lists", "limits", "export")}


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
                if not d and case["pages"] and page == "income-statement" and "data-stat" in html:
                    d = limits_differ(case["limits"], html)
                if d:
                    problems.append(f"{page} {said(case)}: {d}"[:1500])
            if case["pages"] is None:
                continue
            q += "&" + urllib.parse.urlencode({k: case[k] for k in ("view", "order", "page")})
            for page, want in (("journal", case["journal"]), (f"account/{urllib.parse.quote(case['name'])}", case["of"])):
                if d := listed_differ(want, *get(f"{base}{page}/?{q}")):
                    problems.append(f"{page} {said(case)}: {d}"[:1500])
            if d := export_differs(case["export"], *get(f"{base}journal/journal.beancount?{q}"), dest):
                problems.append(f"{said(case)}: {d}"[:1500])
            if d := rava_lists.differ(case["lists"], q, lambda path: get(base + path)):
                problems.append(f"{said(case)}: {d}"[:1500])
        for want in found.get("entries", []):
            if d := entry_differs(want, base):
                problems.append(d[:1500])
        if whole := next((c["lists"] for c in found["cases"] if "lists" in c), None):
            if d := rava_lists.whole_differ(whole, lambda path: get(base + path)):
                problems.append(d[:1500])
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
    print(f"{len(files)} ledgers, {total} cases on {len(PAGES) + 11} pages ({refused} refused by both sides' filters), "
          f"{len(undefined)} undefined, {differ} ledgers differ")
    return 1 if differ or not total else 0


if __name__ == "__main__":
    sys.exit(main())
