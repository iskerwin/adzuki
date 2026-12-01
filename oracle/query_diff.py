"""Run a file of queries through beanquery (`query_dump.py`) and `adzuki query --dump` on one ledger and list where
they differ: columns and types, rows, or the error (kind and position; messages compared separately). A query on
which beanquery raises a Python exception at run time is skipped and counted.

  uv run query_diff.py ADZUKI LEDGER QUERIES [--messages]
"""

from __future__ import annotations

import argparse
import json
import subprocess
import sys

from beancount import loader

from query_dump import answer


# beanquery's own errors; any other kind is a Python exception escaping beanquery at run time (deviations.md)
BQL_ERRORS = ('ParseError', 'CompilationError')


def crashed(want: dict) -> bool:
    """Whether beanquery raised a Python exception at run time instead of answering."""
    return 'error' in want and want['error']['kind'] not in BQL_ERRORS


def difference(want: dict, got: dict, messages: bool = False) -> str | None:
    """How adzuki's answer differs from beanquery's, or None. The `id` column, a hash of Python's fields, is not
    compared (deviations.md)."""
    if 'error' in want or 'error' in got:
        w, g = want.get('error'), got.get('error')
        keys = ('kind', 'start', 'end', 'message') if messages else ('kind', 'start', 'end')
        if w and g and all(w[k] == g[k] for k in keys):
            return None
        return f"ERROR {got['q']}\n  beanquery {w or want.get('columns')}\n  adzuki    {g or got.get('columns')}"
    if want['columns'] != got['columns']:
        return f"COLUMNS {got['q']}\n  beanquery {want['columns']}\n  adzuki    {got['columns']}"
    ids = [i for i, (name, _) in enumerate(want['columns']) if name == 'id']
    rows = [[[v for i, v in enumerate(r) if i not in ids] for r in x['rows']] for x in (want, got)]
    if rows[0] == rows[1]:
        return None
    first = next(i for i, (x, y) in enumerate(zip(rows[0] + [None], rows[1] + [None])) if x != y)
    return (f"ROWS {got['q']} ({len(rows[0])} vs {len(rows[1])}; first difference at {first})\n"
            f"  beanquery {rows[0][first] if first < len(rows[0]) else None}\n"
            f"  adzuki    {rows[1][first] if first < len(rows[1]) else None}")


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument('adzuki')
    ap.add_argument('ledger')
    ap.add_argument('queries')
    ap.add_argument('--messages', action='store_true', help='also compare error messages')
    a = ap.parse_args()
    entries, _, options = loader.load_file(a.ledger)
    out = subprocess.run([a.adzuki, 'query', a.ledger, '--dump', a.queries], capture_output=True, text=True, check=True)
    ours = [json.loads(line) for line in out.stdout.splitlines()]
    bad = crashes = 0
    for got in ours:
        want = answer(entries, options, got['q'])
        if crashed(want):
            crashes += 1
            continue
        d = difference(want, got, a.messages)
        if d:
            bad += 1
            print(d)
    print(f"{len(ours)} queries, {bad} differ, {crashes} skipped (beanquery raised at run time)")
    return 1 if bad else 0


if __name__ == '__main__':
    sys.exit(main())
