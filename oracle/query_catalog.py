"""beanquery's catalog, read from beanquery itself: every table and its typed columns, every function and aggregate
signature, every operator, as JSON. adzuki's catalog is tested against this dump, so the list is never written by hand.

  uv run query_catalog.py > catalog.json
"""

import json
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


def main() -> None:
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
    json.dump({'tables': tables, 'functions': functions, 'operators': operators}, sys.stdout, indent=1, ensure_ascii=False)
    print()


if __name__ == '__main__':
    main()
