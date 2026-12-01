"""beanquery's answers for a list of queries on one ledger, as JSON lines: for each query its typed columns and rows, or
its error (kind, start and end offset in the query, message). `adzuki query --dump` writes the same format, and
`fuzz_query.py` compares the two.

  uv run query_dump.py LEDGER QUERIES     (QUERIES: a file with one query per line)
"""

from __future__ import annotations

import argparse
import json
import sys

from beancount import loader
from beanquery import query, types

from query_check import canon


def answer(entries, options, q: str) -> dict:
    try:
        cols, rows = query.run_query(entries, options, q)
    except Exception as e:  # beanquery's errors, and anything else it raises: the kind is the class
        p = getattr(e, 'parseinfo', None)
        return {'q': q, 'error': {'kind': type(e).__name__, 'start': getattr(p, 'pos', None),
                                  'end': getattr(p, 'endpos', None), 'message': str(e)}}
    return {'q': q, 'columns': [[c.name, types.name(c.datatype)] for c in cols],
            'rows': [[canon(v) for v in r] for r in rows]}


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument('ledger')
    ap.add_argument('queries')
    a = ap.parse_args()
    entries, _, options = loader.load_file(a.ledger)
    with open(a.queries, encoding='utf-8') as f:
        for line in f:
            q = line.rstrip('\n')
            if q.strip():
                print(json.dumps(answer(entries, options, q), ensure_ascii=False))
    return 0


if __name__ == '__main__':
    sys.exit(main())
