"""Diff adzuki's reports against Fava's (docs/reports.md) on many ledgers.

Usage: uv run report_diff.py ADZUKI_BIN PATH... [--cases N] [--seed S] [--show N]

Each PATH is a ledger or a directory searched for *.beancount / *.bean. For each ledger, random periods (Fava's time
filter syntax, the relative forms around the date of an entry picked at random) conversions and, half the time, account and advanced filters; each case compares the period's range with
Fava's `parse_date`, and the trial balance, balances, balance sheet, income statement a random account's journal, the net worth, some accounts' interval totals and the budgets over a random interval, the statistics with
Fava's, and (for three periods a round without filters) the holdings, the register, the capital gains, the cash flow and the returns with beanquery's for the same queries, every number as
text. Python runs in a forked child
per ledger, so a ledger Beancount or Fava fails on is "undefined". Exit status: 0 when every defined ledger matches.
"""

from __future__ import annotations

import argparse
import datetime
import json
import os
import random
import re
import subprocess
import sys
import tempfile
from concurrent.futures import ProcessPoolExecutor
from decimal import Decimal
from pathlib import Path

from diff_corpus import ledgers, refused, unread
from filter_cases import filters
from query_dump import answer
from query_json import table_rows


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
    from fava.core import FavaLedger, FilteredLedger, accounts as fava_accounts
    from fava.core.conversion import UNITS
    from fava.core.filters import FilterError
    from fava.core.group_entries import group_entries_by_type
    from fava.core.conversion import conversion_from_str
    from fava.util import date_parser
    from fava.util.date import END_OF_YEAR, get_interval

    fl = FavaLedger(str(ledger))
    dates = [e.date for e in fl.all_entries] or [datetime.date(2000, 1, 1)]
    years = [d.year for d in dates]
    currencies = sorted({p.units.currency for e in fl.all_entries if isinstance(e, data.Transaction)
                         for p in e.postings if p.units is not None and isinstance(p.units.currency, str)})
    rng = random.Random(f"{seed}:{ledger.name}")
    # deviation 12: these plugins insert entries in set order, and pads then pad in that order
    unordered = any(p.rsplit(".", 1)[-1] in ("close_tree", "check_drained", "auto_accounts")
                    for p, _ in fl.options["plugin"])
    today = rng.choice(dates)
    # parse_date reads the name it imported; the relative periods are taken around `today` on both sides
    date_parser.local_today = lambda: today
    fava_accounts.local_today = lambda: today
    fl.accounts.load_file()  # the balance directives, dated today
    out = []
    for _ in range(cases):
        held = 0
        for period in periods(rng, years):
            try:
                r = date_parser.parse_date(period, fl.fava_options.fiscal_year_end) if period.strip() else None
            except Exception:  # noqa: BLE001 - Fava rejects it: so must adzuki
                out.append({"period": period, "today": str(today), "range": "error"})
                continue
            out.append({"period": period, "today": str(today), "range": r and [str(r.begin), str(r.end)]})
            by_account, advanced = filters(rng, fl.all_entries) if rng.random() < 0.5 else ("", "")
            time = period if period.strip() else None
            try:
                re.compile(by_account)
                filtered = FilteredLedger(fl, account=by_account, filter=advanced, time=time)
            except (FilterError, re.error):  # that adzuki refuses it too is rava_diff.py's
                by_account = advanced = ""
                filtered = FilteredLedger(fl, time=time)
            # beanquery is slow: the holdings and the register of three periods a round
            holdings = None
            # deviation 12: an index within a run of same-date, same-type entries depends on the hash seed
            starts = []
            if unordered:
                plain = filtered.entries_without_prices
                for i, e in enumerate(plain):
                    tie = i and plain[i - 1].date == e.date and type(plain[i - 1]) is type(e)
                    starts.append(starts[-1] if tie else i)
            if held < 3 and not by_account and not advanced:  # these reports refuse the filters
                held += 1
                holdings = {k: answer(fl.all_entries, fl.options, q) for k, q in holdings_queries(fl.options, r)}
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
                    "statistics": {
                        "entries_by_type": group_entries_by_type(filtered.entries).count_by_type(),
                        "balances": {a: text(UNITS.apply(n.balance)) for a, n in tree.items()},
                        "all_balance_directives": fl.accounts.all_balance_directives(),
                    },
                }
                if holdings is not None:
                    reports["holdings"], holdings = holdings, None
                    reports["register"] = {"journal": answer(fl.all_entries, fl.options,
                                                             register_query(account, conv, r))}
                    reports["capital-gains"] = {"gains": answer(fl.all_entries, fl.options, gains_query(r))}
                    reports["cash-flow"] = cash_flow(fl, accounts, r)
                    # returns needs one currency and a portfolio: its own, so every round has some
                    x = rng.choice(currencies) if currencies else "USD"
                    assets = [a for a in sorted(tree) if a.startswith(opts["name_assets"] + ":")] or [account]
                    portfolio = rng.choice([[rng.choice(assets)], [opts["name_assets"]], [account]])
                    reports["returns"] = {"conversion": x, "accounts": ",".join(portfolio),
                                          "want": returns(fl, portfolio, x, r) if r is not None else REFUSED}
                out.append({"period": period, "today": str(today), "conversion": conv, "account": account,
                            "account_filter": by_account, "filter": advanced,
                            "unordered": unordered, "starts": starts,
                            "interval": interval_name, "accounts": ",".join(accounts), "reports": reports})
    return out


REFUSED = "refused"  # a report adzuki must refuse for the case: it fails, printing nothing


def returns(fl, portfolio: list[str], x: str, r) -> dict:
    """The portfolio's Modified Dietz return in `x`, from beanquery's values and flows and the formula in
    docs/reports.md."""
    from beanquery import query

    opts = fl.options
    p = "^({})(:|$)".format("|".join(portfolio))
    sheet = "^({}|{}|{})(:|$)".format(opts["name_assets"], opts["name_liabilities"], opts["name_equity"])

    def value(t):
        eve = t - datetime.timedelta(1)
        _, rows = query.run_query(fl.all_entries, opts, f"SELECT convert(value(sum(position), {eve}), '{x}', {eve}) "
                                                        f"FROM CLOSE ON {t} WHERE account ~ '{p}'")
        total = Decimal(0)
        for pos in (rows[0][0] if rows and rows[0][0] is not None else []):
            if pos.units.currency != x or pos.cost is not None:
                return None
            total = total + pos.units.number
        return total

    v0, v1 = value(r.begin), value(r.end)
    _, rows = query.run_query(fl.all_entries, opts, f"SELECT date, convert(neg(weight), '{x}', date) "
                                                    f"WHERE has_account('{p}') AND NOT account ~ '{p}' "
                                                    f"AND account ~ '{sheet}' AND date >= {r.begin} AND date < {r.end}")
    span = Decimal((r.end - r.begin).days)
    flows, net, weighted = [], Decimal(0), Decimal(0)
    for d, amount in rows:
        if amount is None:
            continue
        n = amount.number if amount.currency == x else None
        flows.append({"date": str(d), "amount": None if n is None else str(n)})
        w = Decimal((r.end - d).days) / span
        net = None if net is None or n is None else net + n
        weighted = None if weighted is None or n is None else weighted + n * w
    ret = None
    if None not in (v0, v1, net, weighted) and v0 + weighted != 0:
        ret = ((v1 - v0) - net) / (v0 + weighted)
    text_ = lambda n: None if n is None else str(n)  # noqa: E731
    return {"currency": x, "begin": str(r.begin), "end": str(r.end), "start_value": text_(v0), "end_value": text_(v1),
            "flows": flows, "net_flow": text_(net), "return": text_(ret)}


def cash_flow(fl, cash: list[str], r) -> list[dict]:
    """The cash flow of the accounts `cash`, from beanquery's postings and the rule in docs/reports.md."""
    from beanquery import query

    period = f" AND date >= {r.begin} AND date < {r.end}" if r is not None else ""
    pattern = "^({})(:|$)".format("|".join(cash))
    _, rows = query.run_query(fl.all_entries, fl.options,
                              f"SELECT id, account, weight WHERE has_account('{pattern}'){period}")
    by_entry: dict[str, list] = {}
    for i, account, w in rows:
        by_entry.setdefault(i, []).append((account, w))
    is_cash = re.compile(pattern).match
    flows: dict[str, dict] = {}
    for postings in by_entry.values():
        currencies = {w.currency for a, w in postings if is_cash(a) and w is not None}
        for a, w in postings:
            if is_cash(a) or w is None or w.currency not in currencies:
                continue
            d = flows.setdefault(a, {})
            total = -w.number + d.get(w.currency, Decimal(0))  # Counter.add: number + held, or + 0 when new
            if total:
                d[w.currency] = total
            else:
                d.pop(w.currency, None)
    return [{"account": a, "flow": {c: str(n) for c, n in d.items()}} for a, d in sorted(flows.items()) if d]


def gains_query(r) -> str:
    """The capital gains query, as docs/reports.md defines it."""
    period = f" AND date >= {r.begin} AND date < {r.end}" if r is not None else ""
    return ("SELECT account, currency, cost_currency, sum(neg(number) * (number(price) - cost_number)) AS gain "
            "WHERE number < 0 AND cost_number IS NOT NULL AND price IS NOT NULL AND currency(price) = cost_currency"
            f"{period} GROUP BY account, currency, cost_currency ORDER BY account, currency, cost_currency")


def register_query(account: str, conv: str, r) -> str:
    """The register's JOURNAL statement, as docs/reports.md defines it."""
    q = "JOURNAL"
    if account:
        q += " '^{}(:|$)'".format(account.replace("'", "\\'"))
    q += {"units": " AT units", "at_cost": " AT cost", "at_value": " AT value"}.get(conv, "")
    if r is not None:
        q += f" FROM OPEN ON {r.begin} CLOSE ON {r.end}"
    return q


def holdings_queries(options, r) -> list[tuple[str, str]]:
    """The holdings report's queries, as docs/reports.md defines them."""
    assets, liabilities = options["name_assets"], options["name_liabilities"]
    if r is None:
        frm, at = "", ""
    else:
        frm, at = f" FROM CLOSE ON {r.end}", f", {r.end - datetime.timedelta(1)}"
    where = f"{frm} WHERE account ~ '^({assets}|{liabilities})(:|$)'"
    value = f"value(sum(position){at}) AS market_value"
    return [
        ("by_account", f"SELECT account, units(sum(position)) AS units, cost(sum(position)) AS cost, {value}{where} "
                       "GROUP BY account ORDER BY account"),
        ("by_currency", f"SELECT currency, units(sum(position)) AS units, cost(sum(position)) AS cost, {value}{where} "
                        "GROUP BY currency ORDER BY currency"),
        ("by_cost_currency", f"SELECT cost_currency, cost(sum(position)) AS cost, {value}{where} "
                             "GROUP BY cost_currency ORDER BY cost_currency"),
    ]


def python_cases(ledger: Path, cases: int, seed: int, dest: Path) -> list[dict] | str:
    pid = os.fork()
    if pid == 0:
        try:
            from beancount import loader
            n = unread(loader.load_file(str(ledger))[1])
            dest.write_text(json.dumps([{"unread": n}] if n else fava_cases(ledger, cases, seed)))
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
        args += [f"--account-filter={case['account_filter']}", f"--filter={case['filter']}"]
    r = subprocess.run(args, capture_output=True, text=True)
    if r.returncode != 0:
        return "error"
    return json.loads(r.stdout, parse_float=Decimal, parse_int=Decimal)


def returns_difference(binary: Path, ledger: Path, case: dict, returns: dict) -> str | None:
    """How adzuki's returns, for the case's period and the returns' own currency and portfolio, differ from the
    formula's; without a period, whether adzuki refuses."""
    have = adzuki(binary, ledger, "returns", {**case, "conversion": returns["conversion"], "accounts": returns["accounts"]})
    where = f"returns {case['period']!r} in {returns['conversion']} of {returns['accounts']!r}"
    want = returns["want"]
    if want == REFUSED or have == "error":
        return None if want == REFUSED and have == "error" else f"{where}: want {str(want)[:200]}, adzuki {have}"
    have = {k: (v if k in ("currency", "begin", "end") else
                [{"date": x["date"], "amount": None if x["amount"] is None else str(x["amount"])} for x in v]
                if k == "flows" else None if v is None else str(v)) for k, v in have.items()}
    if have != want:
        k = next(k for k in want if want[k] != have.get(k))
        return f"{where}: {k}: the formula {str(want[k])[:300]}, adzuki {str(have.get(k))[:300]}"
    return None


def check(binary: Path, ledger: Path, case: dict) -> str | None:
    if "unread" in case:
        out = subprocess.run([binary, "report", "trial-balance", ledger], capture_output=True, text=True)
        return refused(out, case["unread"])
    if "range" in case:
        got = adzuki(binary, ledger, "period", case)
        got = got if got in ("error", None) else [got["begin"], got["end"]]
        if got != case["range"]:
            return f"period {case['period']!r} (today {case['today']}): Fava {case['range']}, adzuki {got}"
        return None
    got = adzuki(binary, ledger, ",".join(n for n in case["reports"] if n != "returns"), case)
    where = (f"{case['period']!r} {case['conversion']} (today {case['today']}, account {case['account']!r}, "
             f"{case['interval']} of {case['accounts']!r}, only {case['account_filter']!r} {case['filter']!r})")
    if got == "error":
        return f"{where}: adzuki failed"
    for name, want in case["reports"].items():
        if name == "returns":
            if d := returns_difference(binary, ledger, case, want):
                return d
            continue
        have = got[name]
        if name in ("holdings", "register", "capital-gains"):
            for k, w in want.items():
                g = have[k] if name == "holdings" else have
                if "error" in w or "error" in g:
                    if ("error" in w) != ("error" in g):
                        return f"{name} {k} {where}: beanquery {w.get('error')}, adzuki {g.get('error')}"
                    continue
                columns, rows = table_rows(g)
                wanted = w["rows"]
                if name == "register" and case.get("unordered"):
                    rows, wanted = date_runs(rows), date_runs(wanted)
                if columns != w["columns"] or rows != wanted:
                    bad = next((i for i, (x, y) in enumerate(zip(wanted, rows)) if x != y), None)
                    return (f"{name} {k} {where}: columns {columns == w['columns']}; row {bad}: "
                            f"beanquery {wanted[bad] if bad is not None else len(wanted)}, "
                            f"adzuki {rows[bad] if bad is not None else len(rows)}")[:2000]
            continue
        if name == "cash-flow":
            have = [{"account": x["account"], "flow": text(x["flow"])} for x in have]
            if have != want:
                bad = next((i for i, (w, g) in enumerate(zip(want, have)) if w != g), min(len(want), len(have)))
                return (f"{name} {where}: {len(want)} rows by the rule, {len(have)} in adzuki; row {bad}: "
                        f"rule {want[bad] if bad < len(want) else None}, adzuki {have[bad] if bad < len(have) else None}")
            continue
        if name == "statistics":
            have = {**have, "balances": {a: text(b) for a, b in have["balances"].items()}}
            if have != want:
                k = next(k for k in want if want[k] != have.get(k))
                return f"{name} {where}: {k}: Fava {want[k]!r}, adzuki {have.get(k)!r}"[:2000]
            continue
        if name == "balances":
            have = {a: text(b) for a, b in have.items()}
            if have != want:
                diff = sorted(a for a in want.keys() | have.keys() if want.get(a) != have.get(a))
                return f"{name} {where}: {diff[0]!r}: Fava {want.get(diff[0])}, adzuki {have.get(diff[0])}"
            continue
        if name in ("journal", "net-worth", "interval-totals", "budgets"):
            if have is not None:
                if name == "journal" and case.get("unordered"):
                    starts = case["starts"]
                    have = [{**r, "index": starts[int(r["index"])]} for r in have]
                    want = [{**r, "index": starts[int(r["index"])]} for r in want]
                    have, want = tie_groups(have), tie_groups(want)
                have = [{**r, **{k: text(r[k]) for k in ("change", "balance", "budgets")
                                 if isinstance(r.get(k), dict)},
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


def date_runs(rows: list[list]) -> list:
    """A register's rows with each run of one date made one item (deviation 12): its rows without the running
    balance, sorted, and the balance after the run."""
    out: list = []
    for r in rows:
        if out and out[-1][0] == r[0]:
            out[-1][1].append(r[:-1])
            out[-1][1].sort(key=repr)
            out[-1][2] = r[-1]
        else:
            out.append([r[0], [r[:-1]], r[-1]])
    return out


def tie_groups(rows: list[dict]) -> list[dict]:
    """Journal rows with each run of the same date and type made one row (deviation 12): its indexes (each its run's
    first, in the ledger), its changes as a sorted list, the balance after it."""
    out: list[dict] = []
    for r in rows:
        change = sorted(text(r["change"]).items())
        last = out[-1] if out else None
        if last and last["date"] == r["date"] and last["type"] == r["type"]:
            last["index"].append(int(r["index"]))
            last["change"] = sorted([*last["change"], *change])
            last["balance"] = r["balance"]
        else:
            out.append({"index": [int(r["index"])], "date": r["date"], "type": r["type"], "change": change,
                        "balance": r["balance"]})
    return out


def label(ledger: Path) -> str:
    """The ledger's name, with its folder's when it is a generated case's `case.bean`."""
    return f"{ledger.parent.name}/{ledger.name}" if ledger.name == "case.bean" else ledger.name


def one(job: tuple[Path, Path, int, int, Path]) -> tuple[list[dict] | str, list[str]]:
    """One ledger: its cases from Python, or why there are none, and its differences."""
    binary, ledger, cases, seed, dest = job
    found = python_cases(ledger, cases, seed, dest)
    if isinstance(found, str):
        return found, []
    return found, [p for c in found if (p := check(binary, ledger, c))]


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("adzuki", type=Path)
    ap.add_argument("paths", type=Path, nargs="+")
    ap.add_argument("--cases", type=int, default=1, help="rounds of random periods per ledger")
    ap.add_argument("--seed", type=int, default=1)
    ap.add_argument("--show", type=int, default=10, help="differences to print")
    ap.add_argument("--jobs", type=int, default=os.cpu_count(), help="ledgers checked at once")
    a = ap.parse_args()

    files = ledgers(a.paths)
    matched, checked, differ, undefined = 0, 0, [], []
    with tempfile.TemporaryDirectory() as tmp:
        jobs = [(a.adzuki, ledger.resolve(), a.cases, a.seed, Path(tmp) / f"fava-{i}.json")
                for i, ledger in enumerate(files)]
        # each ledger is seeded by its name: check them side by side, in processes (python_cases forks), and
        # report in order
        with ProcessPoolExecutor(a.jobs) as pool:
            for ledger, (cases, problems) in zip(files, pool.map(one, jobs)):
                if isinstance(cases, str):
                    undefined.append((ledger, cases))
                    continue
                checked += len(cases)
                if problems:
                    differ.append((ledger, problems))
                else:
                    matched += 1
    for ledger, why in undefined:
        print(f"UNDEFINED {label(ledger)}: {why.splitlines()[0] if why else ''}"[:300])
    for ledger, problems in differ[: a.show]:
        print(f"DIFFER {label(ledger)} ({len(problems)})\n  " + "\n  ".join(p[:400] for p in problems[:3]))
    print(f"{matched} match, {len(differ)} differ, {len(undefined)} undefined, of {len(files)} ledgers; {checked} cases")
    return 1 if differ else 0


if __name__ == "__main__":
    sys.exit(main())
