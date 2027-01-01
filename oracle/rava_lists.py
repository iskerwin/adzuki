"""What Fava has for Rava's pages of lists (holdings, a query's result, prices, events, documents, statistics, options,
errors), and how a page differs from it; `rava_diff.py` runs them."""

from __future__ import annotations

import datetime
import random
import re
import urllib.parse
from collections import Counter
from decimal import Decimal
from html.parser import HTMLParser

HELD = 'WHERE account_sortkey(account) ~ "^[01]"'
WORTH = ("cost(sum(position)) as book_value, value(sum(position){on}) as market_value, "
         "safediv((abs(sum(number(value(position{on})))) - abs(sum(number(cost(position))))), sum(number(cost(position)))) "
         "* 100 as unrealized_profit_pct")
# Fava's (frontend/src/reports/holdings), but valued on the period's last day (deviation 38)
HOLDINGS = {
    "lot": f"SELECT account, units(sum(position)) as units, cost_number as cost, first(getprice(currency, cost_currency{{on}})) as price, "
           f"{WORTH}, cost_date as acquisition_date {HELD} GROUP BY account, cost_date, currency, cost_currency, cost_number, "
           "account_sortkey(account) ORDER BY account_sortkey(account), currency, cost_date",
    "": f"SELECT account, units(sum(position)) as units, {WORTH} {HELD} GROUP BY account, cost_currency, account_sortkey(account), "
        "currency ORDER BY account_sortkey(account), currency",
    "currency": "SELECT units(sum(position)) as units, safediv(number(only(first(cost_currency), cost(sum(position)))), "
                "number(only(first(currency), units(sum(position))))) as average_cost, "
                f"first(getprice(currency, cost_currency{{on}})) as price, {WORTH} {HELD} GROUP BY currency, cost_currency "
                "ORDER BY currency, cost_currency",
    "cost-currency": f"SELECT units(sum(position)) as units, {WORTH} {HELD} GROUP BY cost_currency ORDER BY cost_currency",
}
QUERIES = (
    "SELECT account, sum(position) GROUP BY account ORDER BY account",
    "SELECT date, payee, narration, account, position, balance WHERE account ~ 'Assets'",
    "SELECT year, month, count(*) AS n, sum(number) AS total GROUP BY year, month ORDER BY year, month",
    "SELECT date, balance WHERE account ~ 'Assets|Income'",
    "SELECT account, currency, value(sum(position)) AS v, cost(sum(position)) AS c GROUP BY account, currency",
    "BALANCES",
    "JOURNAL 'Assets'",
    "SELECT count(*) FROM #prices",
    "SELECT nothing",
    "SELECT",
)


def plain(n) -> str:
    d = Decimal(str(n))
    return "0" if not d else str(d.normalize())


class Lists(HTMLParser):
    """`lists`: the tables by class, each `[name, [cell]]`, a cell `(amounts by currency, number, text)`; the headline
    numbers `stats`; `points` of a chart; the `pre` text; the `problem` said."""

    def __init__(self) -> None:
        super().__init__()
        self.lists: dict[str, list] = {}
        self.links: list[str] = []
        self.stats: dict[str, dict] = {}
        self.points: list = []
        self.pre = self.problem = None
        self.into = ""
        self.cell = self.amounts = None
        self.rows = None

    def handle_starttag(self, tag, attrs):
        a = dict(attrs)
        cls = a.get("class", "").split()
        if tag == "table":
            self.rows = self.lists.setdefault(cls[1], []) if cls[0] == "list" else None
        elif tag == "div" and "data-stat" in a:
            self.amounts, self.rows = self.stats.setdefault(a["data-stat"], {}), None
        elif tag == "small" and cls == ["besides"]:
            self.kept, self.amounts = self.amounts, {}  # the other currencies' line is Rava's own, left out
        elif tag == "tr" and "data-point" in a:
            self.day = a["data-point"]
        elif tag == "tr" and self.rows is not None and "data-name" in a:
            self.rows.append([a["data-name"], []])
        elif tag == "td" and self.rows:
            self.amounts = {}
            self.cell = [self.amounts, None, ""]
            self.rows[-1][1].append(self.cell)
            self.into = "text"
        elif tag == "td" and "data-n" in a:
            self.points.append([self.day, plain(a["data-n"])])
        elif tag in ("a", "span") and "title" in a and self.cell and self.into == "text":
            self.cell[2] += a["title"]  # an account goes by its name, and says in full which it is
            self.into = "named"
        elif tag == "span" and "data-n" in a:
            self.into = ""
            if "data-currency" in a:
                self.amounts[a["data-currency"]] = plain(a["data-n"])
            elif self.cell:
                self.cell[1] = plain(a["data-n"])
        elif tag == "pre":
            self.pre, self.into = "", "pre"
        elif cls == ["wrong"]:
            self.problem = ""
        elif tag == "a" and a["href"].startswith("/document/"):
            self.links.append(urllib.parse.parse_qs(a["href"].split("?")[1])["name"][0])

    def handle_data(self, data):
        if self.into == "text" and self.cell:
            self.cell[2] += data
        elif self.into == "pre":
            self.pre += data

    def handle_endtag(self, tag):
        if tag == "small" and getattr(self, "kept", None) is not None:
            self.amounts, self.kept = self.kept, None
        elif tag in ("a", "span") and self.into == "named":
            self.into = "text"
        elif tag in ("span", "i") and self.cell and self.into == "":
            self.into = "text" if tag == "span" else ""
        elif tag in ("td", "pre"):
            self.into, self.cell = "", None


def cell(v) -> list:
    """A value of Fava's query result, as `Lists` reads it."""
    name = type(v).__name__
    if v is None:
        return [{}, None, ""]
    if isinstance(v, bool):
        return [{}, None, str(v)]
    if isinstance(v, (int, Decimal)):
        return [{}, plain(v), ""]
    if name == "_Amount":
        return [{v.currency: plain(v.number)}, None, ""]
    if name == "_Position":
        return [{v.units.currency: plain(v.units.number)}, None, "cost" if v.cost else ""]
    if hasattr(v, "items"):
        return [{c: plain(n) for c, n in v.items()}, None, ""]
    return [{}, None, ", ".join(sorted(v)) if isinstance(v, (set, frozenset)) else str(v)]


def rows_of(fl, entries, query: str):
    """The rows, or why there are none: `refused` by beanquery, `undefined` for a Python exception (deviation 15)."""
    from fava.helpers import FavaAPIError

    try:
        t = fl.query_shell.execute_query_serialised(entries, query)
    except FavaAPIError:
        return "refused"
    except Exception:  # noqa: BLE001
        return "undefined"
    return [[c.name for c in t.types], [[cell(v) for v in r] for r in t.rows]]


def of_case(fl, filtered, rng: random.Random) -> dict:
    from beancount.core import data

    r = filtered.date_range
    entries = filtered.entries_with_all_prices
    by, query = rng.choice(list(HOLDINGS)), rng.choice(QUERIES)
    held = rows_of(fl, entries, HOLDINGS[by].format(on=f", {r.end_inclusive}" if r else ""))
    # each price once (deviation 37)
    once = [e for e in filtered.entries if not isinstance(e, data.Price)] + list(fl.all_entries_by_type.Price)
    prices = {f"{b}/{q}": [[str(d), plain(n)] for d, n in filtered.prices(b, q)] for b, q in fl.commodity_pairs()}
    counts = Counter((e.currency, e.amount.currency) for e in fl.all_entries_by_type.Price)
    o = fl.options
    kinds = Counter(type(e).__name__ for e in filtered.entries)
    tree = filtered.root_tree
    last = {a: [str(d.last_entry.date), d.uptodate_status, {c: plain(n) for c, n in _units(tree.get(a)).items()}]
            for a, d in fl.accounts.items()
            if a.startswith((o["name_assets"], o["name_liabilities"])) and d.last_entry}
    return {
        "by": by, "holdings": held, "query": query,
        "result": rows_of(fl, entries if "#prices" not in query else once, query),
        "pair": rng.choice([*prices, "NO/PAIR"]), "prices": {k: v for k, v in prices.items() if v},
        # as many both ways: Fava has neither (deviation 37)
        "ties": [f"{b}/{q}" for (b, q), n in counts.items() if counts.get((q, b)) == n],
        "events": sorted([str(e.date), e.type, e.description] for e in filtered.entries if isinstance(e, data.Event)),
        "documents": [e.filename for e in filtered.entries if isinstance(e, data.Document)],
        "kinds": kinds, "accounts": last,
        "errors": [[e.source["lineno"] if e.source else 0, e.message] for e in fl.load_errors],
        "options": {k: str(v) for k, v in o.items() if isinstance(v, (str, int, Decimal, bool)) and not isinstance(v, datetime.date)},
    }


def _units(node) -> dict:
    from fava.core.conversion import UNITS

    return UNITS.apply(node.balance)


def differ(want: dict, q: str, get) -> str | None:
    """`get` fetches a page by its path and query."""
    def page(path: str, **own) -> tuple[int, Lists]:
        status, html = get(f"{path}/?{q}&{urllib.parse.urlencode(own)}")
        p = Lists()
        p.feed(html)
        return status, p

    def rows(p: Lists, name: str) -> list:
        return [cells for _, cells in p.lists.get(name, [])]

    def table(fava: list, rava: list, what: str) -> str | None:
        key = lambda r: [[sorted(a.items()), n or "", t] for a, n, t in r]  # noqa: E731
        # a lot's cost is checked by query_diff.py; here that there is one
        norm = lambda r: [[a, n, "cost" if a and t.startswith("{") else t] for a, n, t in r]  # noqa: E731
        fava, rava = sorted(map(norm, fava), key=key), sorted(map(norm, rava), key=key)
        if len(fava) != len(rava):
            return f"{what}: {len(fava)} rows in Fava, {len(rava)} in Rava"
        return next((f"{what}: Fava {f}, Rava {r}" for f, r in zip(fava, rava) if f != r), None)

    status, p = page("holdings", by=want["by"])
    if not isinstance(want["holdings"], str):
        names, fava = want["holdings"]
        at = {n: i for i, n in enumerate(names)}
        fava = [r for r in fava if r[at["units"]][0]]
        gains = []
        for r in fava:
            value, cost = r[at["market_value"]][0], r[at["book_value"]][0]
            gain = {c: plain(Decimal(value.get(c, 0)) - Decimal(cost.get(c, 0))) for c in {*value, *cost}}
            gains.append({c: n for c, n in gain.items() if n != "0"})
            pct = r[at["unrealized_profit_pct"]]
            r[at["unrealized_profit_pct"]] = [{}, None, ""] if pct[1] == "0" else pct
            r.insert(at["market_value"] + 1, [gains[-1], None, ""])
        if status != 200:
            return f"holdings: Rava gives {status}"
        if d := table(fava, rows(p, "holds"), f"holdings by {want['by'] or 'account'}"):
            return d
        for key, column in (("value", "market_value"), ("cost", "book_value")):
            for c, n in p.stats.get(key, {}).items():
                whole = sum(Decimal(r[at[column]][0].get(c, 0)) for r in fava)
                if whole != Decimal(n):
                    return f"holdings {key} in {c}: Fava {whole}, Rava {n}"
    status, p = page("query", query_string=want["query"])
    if want["result"] == "refused":
        if status != 400 or p.problem is None or p.lists:
            return f"a query beanquery refuses gives {status}: {want['query']}"
    elif want["result"] != "undefined":
        if status != 200:
            return f"query: Rava gives {status}: {want['query']}"
        names, fava = want["result"]
        rava = rows(p, "result")
        if want["unordered"]:  # what a balance runs through is in the order of a set (deviation 12)
            fava, rava = ([[c for c, n in zip(r, names) if n != "balance"] for r in x] for x in (fava, rava))
        if len(fava) <= 5000 and (d := table(fava, rava, want["query"])):
            return d
    _, p = page("prices", pair=want["pair"])
    listed = {n: cells for n, cells in p.lists.get("pairs", []) if n not in want["ties"] or n in want["prices"]}
    if listed.keys() != want["prices"].keys():
        return f"prices: {list(want['prices'])} in Fava, {list(listed)} in Rava"
    for n, points in want["prices"].items():
        if [listed[n][1][1], listed[n][2][2], listed[n][3][1]] != [points[-1][1], points[-1][0], plain(len(points))]:
            return f"prices of {n}: Fava ends {points[-1]}, {len(points)}, Rava {listed[n]}"
    if want["pair"] in want["prices"] and p.points != want["prices"][want["pair"]]:
        return f"prices of {want['pair']}: {len(want['prices'][want['pair']])} points in Fava, {len(p.points)} other ones in Rava"
    _, p = page("events")
    if (fava := sorted([d, t] for d, _, t in want["events"])) != (rava := sorted([r[0][2], r[1][2]] for r in rows(p, "events"))):
        return f"events: Fava {fava[:3]}, Rava {rava[:3]}"
    _, p = page("documents")
    if sorted(want["documents"]) != sorted(p.links):
        return f"documents: {len(want['documents'])} in Fava, {len(p.links)} in Rava"
    _, p = page("statistics")
    kinds = {n: int(Decimal(cells[1][1])) for n, cells in p.lists.get("types", [])}
    if want["kinds"] and kinds != want["kinds"] | {"total": sum(want["kinds"].values())}:
        return f"entries by type: Fava {want['kinds']}, Rava {kinds}"
    words = {"Checked": "green", "Check failed": "red", "Not checked since": "yellow", "": None}
    have = {n: [c[1][2], words[c[2][2]] if len(c) > 3 else None, c[-1][0]] for n, c in p.lists.get("accounts", [])}
    if have != want["accounts"]:
        n = next(n for n in {**have, **want["accounts"]} if have.get(n) != want["accounts"].get(n))
        return f"where {n} stands: Fava {want['accounts'].get(n)}, Rava {have.get(n)}"
    return None


def whole_differ(want: dict, get) -> str | None:
    """The pages no filter changes."""
    p = Lists()
    p.feed(get("errors/")[1])
    # the lines alone: diff_corpus.py compares what the errors say
    have = sorted(int(c[0][2].rsplit(":", 1)[1]) if c[0][2] else 0 for _, c in p.lists.get("errors-list", []))
    if have != (fava := sorted(line for line, _ in want["errors"])):
        return f"errors: on lines {fava} in Fava, {have} in Rava"
    p = Lists()
    p.feed(get("options/")[1])
    have = {n: c[1][2] for n, c in p.lists.get("options", [])}
    for k, v in want["options"].items():
        if k in have and have[k] != v and not re.search("Booking", v):
            return f"option {k}: Fava {v!r}, Rava {have[k]!r}"
    return None
