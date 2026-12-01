"""beanquery's answers for a list of queries on one ledger, as JSON lines: for each query its typed columns and rows, or
its error (kind, start and end offset in the query, message). `adzuki query --dump` writes the same format, and
`fuzz_query.py` compares the two.

  uv run query_dump.py LEDGER QUERIES     (QUERIES: a file with one query per line)
"""

from __future__ import annotations

import argparse
import io
import json
import sys

from beancount import loader
from beanquery import query, query_render, types
from beanquery.render import beancount as print_render

from beancount.core import data
from beancount.core.inventory import Inventory
from beancount.core.position import Cost

from beancount.core.amount import Amount
from beancount.core.position import Position


def plain(v) -> str:
    if v is None:
        return "None"
    if isinstance(v, Inventory):
        return "; ".join(sorted(str(p) for p in v))
    if isinstance(v, (Amount, Position)):
        return str(v)
    if isinstance(v, (set, frozenset, list)):
        return ",".join(sorted(plain(x) for x in v))
    if isinstance(v, bool):
        return "True" if v else "False"
    return str(v)


def canon(v) -> str:
    """A value as text both sides write the same way: an entry by its type and place, a dict by its sorted items, a
    cost as a position writes it."""
    if isinstance(v, data.ALL_DIRECTIVES):
        return f"{type(v).__name__} {v.meta['filename']}:{v.meta['lineno']}"
    if isinstance(v, dict) and not isinstance(v, Inventory):
        return '{' + ', '.join(sorted(f"{k}: {canon(x)}" for k, x in v.items())) + '}'
    if isinstance(v, Cost):
        return ', '.join([f"{v.number} {v.currency}"] + ([str(v.date)] if v.date else [])
                         + ([f'"{v.label}"'] if v.label else []))
    return plain(v)


def text(cols, rows, options, prints: bool) -> str:
    """The result as beanquery's shell prints it: a table (`render.text`, nothing for no rows), or a PRINT's entries
    as ledger text (`render.beancount`)."""
    out = io.StringIO()
    if prints:
        print_render.render(cols, rows, out, dcontext=options['dcontext'])
    elif rows:
        query_render.render_text(cols, rows, options['dcontext'], out)
    return out.getvalue()


def answer(entries, options, q: str) -> dict:
    try:
        cols, rows = query.run_query(entries, options, q)
    except Exception as e:  # beanquery's errors, and anything else it raises: the kind is the class
        p = getattr(e, 'parseinfo', None)
        return {'q': q, 'error': {'kind': type(e).__name__, 'start': getattr(p, 'pos', None),
                                  'end': getattr(p, 'endpos', None), 'message': str(e)}}
    prints = q.lstrip()[:5].upper() == 'PRINT'
    shown = rendered(lambda: text(cols, rows, options, prints))
    as_csv = None if prints else rendered(lambda: csv(cols, rows, options))
    return {'q': q, 'columns': [[c.name, types.name(c.datatype)] for c in cols],
            'rows': [[canon(v) for v in r] for r in rows], 'text': shown, 'csv': as_csv}


def rendered(render) -> str | dict:
    """What a renderer writes, or, when it raises (beanquery's fail on some values), the kind and message."""
    try:
        return render()
    except Exception as e:  # the kind is the class
        return {'kind': type(e).__name__, 'message': str(e)}


def csv(cols, rows, options) -> str:
    """The result as beanquery's shell writes it with `format csv` (`render_csv`): the header even for no rows."""
    out = io.StringIO()
    query_render.render_csv(cols, rows, options['dcontext'], out)
    return out.getvalue()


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
