"""beanquery's catalog, read from beanquery itself: every table and its typed columns, every function and aggregate
signature, every operator, as JSON. adzuki's catalog is tested against this dump, so the list is never written by hand.

  uv run query_catalog.py > catalog.json
  uv run query_catalog.py --check ../target/release/adzuki    # adzuki's `query --catalog` must be equal
"""

import argparse
import json
import subprocess
import sys

from beanquery import query_compile as c
from beanquery import types
from beanquery.sources import beancount as bc

TABLES = [bc.AccountsTable, bc.BalancesTable, bc.CommoditiesTable, bc.DocumentsTable, bc.EntriesTable,
          bc.EventsTable, bc.NotesTable, bc.PostingsTable, bc.PricesTable, bc.TransactionsTable]


def name(t) -> str:
    return types.name(t)


def dtype(cls, intypes) -> str | None:
    """The result type: beanquery sets it when the node is built, from operands of the declared types."""
    operands = [c.EvalConstant(None, t) for t in intypes]
    for build in (lambda: cls(None, operands), lambda: cls(*operands)):
        try:
            return name(build().dtype)
        except Exception:
            continue
    return None


def catalog() -> dict:
    tables = {t.name: [[k, name(col.dtype)] for k, col in t.columns.items()] for t in TABLES}
    functions = []
    for fname, impls in sorted(c.FUNCTIONS.items()):
        for cls in impls:
            intypes = list(getattr(cls, '__intypes__', []))
            functions.append({'name': fname, 'args': [name(t) for t in intypes], 'result': dtype(cls, intypes),
                              'aggregate': issubclass(cls, c.EvalAggregator)})
    operators = []
    for node, impls in c.OPERATORS.items():
        for cls in impls:
            intypes = list(getattr(cls, '__intypes__', []))
            operators.append({'op': node.__name__, 'args': [name(t) for t in intypes], 'result': dtype(cls, intypes)})
    operators.sort(key=lambda o: (o['op'], o['args']))
    return {'tables': tables, 'functions': functions, 'operators': operators}


def differences(ours: dict, theirs: dict) -> list[str]:
    """What one catalog has that the other lacks: columns in order, signatures as sets."""
    out = []
    for t in sorted(set(ours['tables']) | set(theirs['tables'])):
        a, b = theirs['tables'].get(t), ours['tables'].get(t)
        if a != b:
            out.append(f"table {t}: beanquery {a}, adzuki {b}")
    for key in ('functions', 'operators'):
        a = {json.dumps(x, sort_keys=True) for x in theirs[key]}
        b = {json.dumps(x, sort_keys=True) for x in ours[key]}
        out += [f"{key}: only beanquery {x}" for x in sorted(a - b)]
        out += [f"{key}: only adzuki {x}" for x in sorted(b - a)]
    return out


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument('--check', metavar='ADZUKI', help="compare with ADZUKI's `query --catalog` instead of printing")
    args = ap.parse_args()
    theirs = catalog()
    if not args.check:
        json.dump(theirs, sys.stdout, indent=1, ensure_ascii=False)
        print()
        return
    ours = json.loads(subprocess.run([args.check, 'query', '--catalog'], check=True, capture_output=True, text=True).stdout)
    diff = differences(ours, theirs)
    for d in diff:
        print(d)
    total = len(theirs['functions']) + len(theirs['operators'])
    print(f"catalog: {len(theirs['tables'])} tables, {total} signatures; {len(diff)} differences")
    sys.exit(1 if diff else 0)


if __name__ == '__main__':
    main()
