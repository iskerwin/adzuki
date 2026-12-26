"""Random differential testing of BQL against beanquery 0.2.0.

Usage: uv run fuzz_query.py ADZUKI_BIN LEDGER [LEDGER …] [--cases N] [--seed S] [--keep DIR]

Queries are generated from beanquery's own catalog (`query_catalog.py`): each table's columns, every function and
operator signature, with literals of each type. Most are well typed; some are made wrong on purpose (an argument of
another type, a name that doesn't exist, a clause cut short) to compare errors. Each query runs on each ledger
through beanquery and `adzuki query --dump`; column names and types, rows, the text output byte for byte, and the
error's kind, position and message must be equal.

Left out, as deviations.md records: the `id` column's values (beanquery hashes Python's fields), `today()`, and
function arguments of type `set[str]` (beanquery crashes on them). A query on which beanquery raises a Python
exception at run time is counted and skipped.
"""

from __future__ import annotations

import argparse
import json
import random
import subprocess
import sys
import tempfile
from pathlib import Path

from beancount import loader

from query_catalog import catalog
from query_diff import crashed, difference, unrendered
from query_dump import answer

R = random.Random()
CAT = catalog()
# today() changes; joinstr() of a set joins in Python's hash order, which changes from run to run (deviations.md)
SKIP_FUNCS = {"today", "joinstr"}
STRS = ["'Assets'", "'Expenses:Food'", "'USD'", "'^Income'", "'x'", "''", "'filename'", "'name'", "'Hoogle'", "'Café'", "'食堂 é'"]
LITERALS = {
    "int": lambda: str(R.choice([0, 1, 2, 3, 12, 100, -1])),
    "decimal": lambda: R.choice(["1.5", "0.25", "100.00", "2.0", "-3.75"]),
    "str": lambda: R.choice(STRS),
    "date": lambda: R.choice(["2014-01-01", "2015-06-30", "2013-12-31", "2020-02-29"]),
    "bool": lambda: R.choice(["TRUE", "FALSE"]),
}
OPS = {"Add": "+", "Sub": "-", "Mul": "*", "Div": "/", "Mod": "%", "Equal": "=", "NotEqual": "!=", "Less": "<",
       "LessEq": "<=", "Greater": ">", "GreaterEq": ">=", "Match": "~", "NotMatch": "!~", "Matches": "?~"}


class Gen:
    def __init__(self, table: str) -> None:
        self.table = table
        self.columns = [(n, t) for n, t in CAT["tables"][table] if n != "id"]

    def expr(self, ty: str | None, depth: int = 0) -> tuple[str, str]:
        """An expression and its type; of type `ty` when one is asked for and can be made."""
        choices = []
        cols = [(n, t) for n, t in self.columns if ty is None or t == ty]
        if cols:
            choices += ["column"] * 4
        if ty in LITERALS or ty is None:
            choices += ["literal"] * 2
        funcs = [f for f in CAT["functions"] if not f["aggregate"] and f["name"] not in SKIP_FUNCS
                 and (ty is None or f["result"] == ty) and "set[str]" not in f["args"]]
        if funcs and depth < 3:
            choices += ["function"] * 3
        ops = [o for o in CAT["operators"] if o["op"] in OPS and (ty is None or o["result"] == ty)]
        if ops and depth < 3:
            choices += ["operator"] * 2
        if ty in (None, "bool") and depth < 3:
            choices += ["logic", "null"]
        if not choices:
            return LITERALS["str"](), "str"
        kind = R.choice(choices)
        if kind == "column":
            n, t = R.choice(cols)
            return n, t
        if kind == "literal":
            t = ty if ty in LITERALS else R.choice(list(LITERALS))
            return LITERALS[t](), t
        if kind == "function":
            f = R.choice(funcs)
            args = [self.expr(a if a not in ("any", "object") else None, depth + 1)[0] for a in f["args"]]
            return f"{f['name']}({', '.join(args)})", f["result"]
        if kind == "operator":
            o = R.choice(ops)
            a, b = (self.expr(t if t not in ("any", "object") else None, depth + 1)[0] for t in o["args"])
            return f"{a} {OPS[o['op']]} {b}", o["result"]
        if kind == "null":
            e, _ = self.expr(None, depth + 1)
            return f"{e} IS {R.choice(['', 'NOT '])}NULL", "bool"
        a, _ = self.expr("bool", depth + 1)
        b, _ = self.expr("bool", depth + 1)
        return R.choice([f"{a} AND {b}", f"{a} OR {b}", f"NOT {a}", f"({a})"]), "bool"

    def aggregate(self) -> str:
        f = R.choice([f for f in CAT["functions"] if f["aggregate"]])
        if f["args"] == ["*"]:
            return "count(*)"
        arg = f["args"][0]
        e, _ = self.expr(None if arg == "any" else arg, 1)
        return f"{f['name']}({e})"


def query() -> str:
    table = R.choice(["postings"] * 5 + ["entries"] * 2 + list(CAT["tables"]))
    g = Gen(table)
    shape = R.random()
    source = R.choice(["", f" FROM #{table}"]) if table == "postings" else f" FROM #{table}"
    if table == "postings" and R.random() < 0.15:
        e = Gen("entries").expr("bool", 1)[0]
        clauses = R.choice(["", " OPEN ON 2014-01-01", " CLOSE ON 2015-01-01", " OPEN ON 2014-01-01 CLOSE ON 2015-01-01 CLEAR",
                            " CLEAR"])
        source = f" FROM {e}{clauses}" if R.random() < 0.7 else f" FROM{clauses or ' year = 2014'}"
    if shape < 0.08:
        return R.choice(["BALANCES", "BALANCES AT cost", "BALANCES AT units", "JOURNAL 'Assets'",
                         "JOURNAL 'Expenses' AT cost", "PRINT"]) + (source if table == "postings" and "FROM" in source
                                                                    and "#" not in source else "")
    where = f" WHERE {g.expr('bool')[0]}" if R.random() < 0.5 else ""
    if shape < 0.45:
        targets = [g.expr(None)[0] for _ in range(R.randint(1, 4))]
        q = f"SELECT {R.choice(['', 'DISTINCT '])}{', '.join(targets)}{source}{where}"
        if R.random() < 0.5:
            q += " ORDER BY " + ", ".join(f"{R.randint(1, len(targets))}{R.choice(['', ' DESC'])}"
                                          for _ in range(R.randint(1, 2)))
        return q + (f" LIMIT {R.randint(0, 20)}" if R.random() < 0.7 else "")
    if shape < 0.8:
        keys = [g.expr(R.choice(["str", "int", "date"]))[0] for _ in range(R.randint(1, 2))]
        aggs = [g.aggregate() for _ in range(R.randint(1, 3))]
        q = f"SELECT {', '.join(keys + aggs)}{source}{where}"
        if R.random() < 0.6:
            q += " GROUP BY " + ", ".join(str(i + 1) for i in range(len(keys)))
        q += " ORDER BY " + ", ".join(str(i + 1) for i in range(len(keys)))
        return q + (f" LIMIT {R.randint(1, 30)}" if R.random() < 0.5 else "")
    return f"SELECT *{source}{where} LIMIT {R.randint(1, 10)}"


def broken(q: str) -> str:
    """A query made wrong: cut short, a name that doesn't exist, a literal of another type, a doubled keyword."""
    how = R.random()
    words = q.split(" ")
    if how < 0.3 and len(words) > 2:
        return " ".join(words[:R.randint(1, len(words) - 1)])
    if how < 0.5:
        return q.replace("SELECT ", "SELECT nosuch, ", 1)
    if how < 0.7:
        i = R.randrange(len(words))
        words[i] = R.choice(["'x'", "'é食'", "1", "2014-01-01", "NULL", "TRUE", "1.5"])
        return " ".join(words)
    if how < 0.85:
        i = R.randrange(len(words))
        words.insert(i, R.choice(["FROM", "WHERE", "BY", ",", "(", ")", "AND"]))
        return " ".join(words)
    return q.replace("(", "(nosuch(", 1) if "(" in q else q + " nosuch"


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("adzuki", type=Path)
    ap.add_argument("ledgers", type=Path, nargs="+")
    ap.add_argument("--cases", type=int, default=300)
    ap.add_argument("--seed", type=int, default=None)
    ap.add_argument("--keep", type=Path)
    a = ap.parse_args()
    seed = a.seed if a.seed is not None else random.randrange(1 << 30)
    R.seed(seed)
    queries = []
    for _ in range(a.cases):
        q = query()
        queries.append(broken(q) if R.random() < 0.25 else q)
    fails = skipped = raised = 0
    with tempfile.TemporaryDirectory() as tmp:
        qfile = Path(tmp) / "queries.bql"
        qfile.write_text("\n".join(queries) + "\n")
        for ledger in a.ledgers:
            entries, _, options = loader.load_file(str(ledger))
            out = subprocess.run([str(a.adzuki), "query", str(ledger), "--dump", str(qfile)],
                                 capture_output=True, text=True)
            if out.returncode:
                print(f"adzuki failed on {ledger}: {out.stderr.strip()[:500]}")
                return 1
            ours = [json.loads(line) for line in out.stdout.split("\n") if line]
            for got in ours:
                want = answer(entries, options, got["q"])
                if crashed(want):
                    skipped += 1
                    continue
                if unrendered(want):
                    raised += 1
                    print(f"{ledger.name}: UNRENDERED {got['q']}: beanquery's renderer raised {want['text']}")
                problem = difference(want, got, messages=True, text=True)
                if problem:
                    fails += 1
                    print(f"{ledger.name}: {problem}")
                    if a.keep:
                        a.keep.mkdir(parents=True, exist_ok=True)
                        with open(a.keep / "failing.bql", "a") as f:
                            f.write(got["q"] + "\n")
    total = len(queries) * len(a.ledgers)
    print(f"seed {seed}: {total} queries, {fails} differ, {skipped} skipped (beanquery raised at run time), "
          f"{raised} without text (beanquery's renderer raised)")
    return 1 if fails else 0


if __name__ == "__main__":
    sys.exit(main())
