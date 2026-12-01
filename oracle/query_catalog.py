"""beanquery's catalog, read from beanquery itself: every table and its typed columns, every function and aggregate
signature, every operator, as JSON, in the order beanquery registers them (it tries signatures in that order). adzuki's catalog is tested against this dump, so the list is never written by hand.

  uv run query_catalog.py > catalog.json
  uv run query_catalog.py --check ../target/release/adzuki    # adzuki's `query --catalog` must be equal
"""

import argparse
import json
import subprocess
import sys

from beancount.parser import options
from beanquery import query
from beanquery import query_compile as c
from beanquery import query_env, types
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
    # the types with attributes (`entry.narration`, `date.year`): beanquery's Structure types
    kinds = {v for v in vars(bc).values() if isinstance(v, type) and issubclass(v, types.Structure) and v is not types.Structure}
    kinds |= set(types.ALIASES.values()) | {query_env.Date}
    structures = {k.name: [[a, name(col.dtype)] for a, col in k.columns.items()] for k in sorted(kinds, key=lambda k: k.name)}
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
    # what `SELECT *` selects from each table, asked of beanquery on an empty ledger
    wildcards = {t.name: [c.name for c in query.run_query([], options.OPTIONS_DEFAULTS, f'SELECT * FROM #{t.name}')[0]] for t in TABLES}
    return {'tables': tables, 'wildcards': wildcards, 'structures': structures, 'functions': functions, 'operators': operators}


def differences(ours: dict, theirs: dict) -> list[str]:
    """What one catalog has that the other lacks, or has in another order."""
    out = []
    for key in ('tables', 'wildcards', 'structures'):
        for t in sorted(set(ours[key]) | set(theirs[key])):
            a, b = theirs[key].get(t), ours[key].get(t)
            if a != b:
                out.append(f"{key} {t}: beanquery {a}, adzuki {b}")
    for key in ('functions', 'operators'):
        a = {json.dumps(x, sort_keys=True) for x in theirs[key]}
        b = {json.dumps(x, sort_keys=True) for x in ours[key]}
        out += [f"{key}: only beanquery {x}" for x in sorted(a - b)]
        out += [f"{key}: only adzuki {x}" for x in sorted(b - a)]
        if a == b and theirs[key] != ours[key]:  # the order is the order signatures are tried in
            out.append(f"{key}: the same signatures in another order")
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
    print(f"catalog: {len(theirs['tables'])} tables, {len(theirs['structures'])} structures, {total} signatures; "
          f"{len(diff)} differences")
    sys.exit(1 if diff else 0)


if __name__ == '__main__':
    main()
