"""Compare adzuki's query layer with beanquery: the plans of `crates/adzuki-query/examples/query_check.rs`, each run as
its BQL by beanquery 0.2.0, must give the same column names, types and rows.

Usage: uv run query_check.py LEDGER [--bin PATH_TO_query_check]
"""

from __future__ import annotations

import argparse
import datetime
import json
import subprocess
import sys
from decimal import Decimal

from beancount import loader
from beancount.core.amount import Amount
from beancount.core.inventory import Inventory
from beancount.core.position import Position
from beanquery import query

TYPES = {date_t: n for date_t, n in [(datetime.date, "Date"), (str, "Str"), (int, "Int"), (Decimal, "Decimal"), (Amount, "Amount"),
                                     (Position, "Position"), (Inventory, "Inventory"), (set, "Set"), (frozenset, "Set"), (bool, "Bool")]}


def canon(v) -> str:
    if v is None:
        return "None"
    if isinstance(v, Inventory):
        return "; ".join(sorted(str(p) for p in v))
    if isinstance(v, (Amount, Position)):
        return str(v)
    if isinstance(v, (set, frozenset, list)):
        return ",".join(sorted(v))
    if isinstance(v, bool):
        return "True" if v else "False"
    return str(v)


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("ledger")
    ap.add_argument("--bin", default="../target/release/examples/query_check")
    a = ap.parse_args()
    entries, _, options = loader.load_file(a.ledger)
    out = subprocess.run([a.bin, a.ledger], capture_output=True, text=True, check=True).stdout
    bad = 0
    lines = [json.loads(line) for line in out.splitlines()]
    for got in lines:
        types, rows = query.run_query(entries, options, got["bql"])
        want_cols = [[c.name, TYPES.get(c.datatype, c.datatype.__name__)] for c in types]
        want_rows = [[canon(v) for v in r] for r in rows]
        if "error" in got:
            bad += 1
            print(f"ERROR {got['bql']}: {got['error']}")
            continue
        if got["columns"] != want_cols:
            bad += 1
            print(f"COLUMNS {got['bql']}\n  adzuki {got['columns']}\n  python {want_cols}")
            continue
        if got["rows"] != want_rows:
            bad += 1
            print(f"ROWS {got['bql']}: {len(got['rows'])} against {len(want_rows)}")
            for i, (x, y) in enumerate(zip(got["rows"], want_rows)):
                if x != y:
                    print(f"  row {i}\n    adzuki {x}\n    python {y}")
                    break
    print(f"{len(lines) - bad} of {len(lines)} queries equal beanquery's")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
