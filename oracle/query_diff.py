"""Run a file of queries through beanquery (`query_dump.py`) and `adzuki query --dump` on one ledger and list where
they differ: columns and types, rows, or the error (kind and position; messages compared separately).

  uv run query_diff.py ADZUKI LEDGER QUERIES [--messages]
"""

from __future__ import annotations

import argparse
import json
import subprocess
import sys

from beancount import loader

from query_dump import answer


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
    bad = 0
    for got in ours:
        want = answer(entries, options, got['q'])
        if 'error' in want or 'error' in got:
            w, g = want.get('error'), got.get('error')
            keys = ('kind', 'start', 'end', 'message') if a.messages else ('kind', 'start', 'end')
            if not (w and g and all(w[k] == g[k] for k in keys)):
                bad += 1
                print(f"ERROR {got['q']}\n  beanquery {w or want.get('columns')}\n  adzuki    {g or got.get('columns')}")
            continue
        if want['columns'] != got['columns']:
            bad += 1
            print(f"COLUMNS {got['q']}\n  beanquery {want['columns']}\n  adzuki    {got['columns']}")
        elif want['rows'] != got['rows']:
            bad += 1
            first = next(i for i, (x, y) in enumerate(zip(want['rows'] + [None], got['rows'] + [None])) if x != y)
            print(f"ROWS {got['q']} ({len(want['rows'])} vs {len(got['rows'])}; first difference at {first})\n"
                  f"  beanquery {want['rows'][first] if first < len(want['rows']) else None}\n"
                  f"  adzuki    {got['rows'][first] if first < len(got['rows']) else None}")
    print(f"{len(ours)} queries, {bad} differ")
    return 1 if bad else 0


if __name__ == '__main__':
    sys.exit(main())
