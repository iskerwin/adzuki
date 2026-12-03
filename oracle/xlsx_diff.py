"""Diff adzuki's Excel output (docs/query-formats.md) against beanquery's values.

Usage: uv run xlsx_diff.py ADZUKI_BIN LEDGER QUERIES

Runs each query of QUERIES (one per line) with `adzuki query --format xlsx`, reads the workbook with openpyxl, and
checks every cell against the value beanquery gives: empty for null; a boolean; a number equal to `float()` of an
int, a Decimal (formatted with its own decimals) or an amount's number (formatted naming its currency); a date; text
equal to a string, to Beancount's printer for an entry, and to `str()` for anything else (sets sorted, deviation 16).
A query beanquery or adzuki rejects, or a PRINT, is skipped; the `id` column is not compared (deviations.md).
"""

from __future__ import annotations

import argparse
import datetime
import subprocess
import sys
import tempfile
from decimal import Decimal
from pathlib import Path

import openpyxl
from beancount import loader
from beancount.core import data, display_context
from beancount.core.amount import Amount
from beancount.parser import printer
from beanquery import query

from query_diff import sorted_sets


def decimals(d: Decimal) -> str:
    digits = max(0, -d.as_tuple().exponent)
    return "0." + "0" * digits if digits else "0"


def problem(v, cell, options) -> str | None:
    """How the cell differs from beanquery's value `v`, or None."""
    x = cell.value
    if v is None:
        return None if x is None else f"not empty: {x!r}"
    if isinstance(v, bool):
        return None if x is v else f"{x!r}, not the boolean {v}"
    if isinstance(v, (int, Decimal)):
        if isinstance(x, bool) or not isinstance(x, (int, float)) or float(x) != float(v):
            return f"{x!r}, not the number {v}"
        if isinstance(v, Decimal) and cell.number_format != decimals(v):
            return f"format {cell.number_format!r}, not {decimals(v)!r}"
        return None
    if isinstance(v, Amount):
        if not isinstance(x, (int, float)) or float(x) != float(v.number):
            return f"{x!r}, not the number of {v}"
        if not cell.number_format.endswith(f' "{v.currency}"'):
            return f"format {cell.number_format!r} doesn't name {v.currency}"
        return None
    if isinstance(v, datetime.date):
        if v.year < 1900:
            return None if x == v.isoformat() else f"{x!r}, not the text {v}"
        if not isinstance(x, datetime.datetime) or x.date() != v or cell.number_format != "yyyy-mm-dd":
            return f"{x!r} ({cell.number_format}), not the date {v}"
        return None
    if isinstance(v, data.ALL_DIRECTIVES):
        dcontext = display_context.DisplayContext()
        dcontext.set_commas(options['dcontext'].commas)
        want = printer.format_entry(v, dcontext)
    elif isinstance(v, str):
        if v == '' and x is None:  # an empty string is an empty cell
            return None
        want = v
    else:
        want = sorted_sets(str(v))
        if isinstance(v, set):  # deviation 16 sorts a set's items too
            want = '{' + ', '.join(sorted(repr(x) for x in v)) + '}' if v else 'set()'
    got = sorted_sets(x) if isinstance(x, str) else x
    return None if got == want else f"{x!r}, not the text {want!r}"


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("adzuki")
    ap.add_argument("ledger")
    ap.add_argument("queries")
    a = ap.parse_args()
    entries, _, options = loader.load_file(a.ledger)
    queries = [q for q in Path(a.queries).read_text(encoding="utf-8").splitlines() if q.strip()]
    checked = skipped = 0
    bad = []
    with tempfile.TemporaryDirectory() as tmp:
        out = Path(tmp) / "result.xlsx"
        for q in queries:
            if q.lstrip()[:5].upper() == "PRINT":
                skipped += 1
                continue
            try:
                cols, rows = query.run_query(entries, options, q)
            except Exception:  # noqa: BLE001 - beanquery rejects it: nothing to compare
                skipped += 1
                continue
            out.unlink(missing_ok=True)
            r = subprocess.run([a.adzuki, "query", a.ledger, q, "--format", "xlsx", "--output", out],
                               capture_output=True, text=True)
            if r.returncode != 0:
                bad.append(f"FAILED {q}: {r.stderr.strip()}")
                continue
            sheet = openpyxl.load_workbook(out).active
            cells = list(sheet.iter_rows())
            names = [c.value for c in cells[0]] if cells else []
            if names != [c.name for c in cols]:
                bad.append(f"HEADER {q}\n  beanquery {[c.name for c in cols]}\n  adzuki    {names}")
                continue
            # a row of nulls and empty strings has no cells; at the end, Excel keeps no row for it at all
            if len(cells) - 1 > len(rows) or any(any(v not in (None, '') for v in r) for r in rows[len(cells) - 1:]):
                bad.append(f"ROWS {q}: {len(rows)} in beanquery, {len(cells) - 1} in the workbook")
                continue
            ids = {i for i, c in enumerate(cols) if c.name == "id"}
            found = next(((i, j, p) for i, (row, line) in enumerate(zip(rows, cells[1:]))
                          for j, (v, cell) in enumerate(zip(row, line))
                          if j not in ids and (p := problem(v, cell, options))), None)
            if found:
                i, j, p = found
                bad.append(f"CELL {q} (row {i}, column {cols[j].name}): {p}"[:600])
            checked += 1
    for b in bad:
        print(b)
    print(f"{checked} queries, {len(bad)} differ, {skipped} skipped (PRINT, or beanquery rejects it)")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
