"""Write broken queries for comparing syntax errors with beanquery: each query of the given files cut short after
each token, with a keyword or symbol put in before each token, or with a token swapped for a literal. A sample of
them, the same for the same seed, goes to stdout, one per line.

  uv run parse_errors.py queries.bql periods.bql render.bql [--count N] [--seed S] > parse_errors.bql

Most are syntax errors, so where beanquery puts the error is compared (`query_diff.py`); the rest parse and are
compared as any query is.
"""

from __future__ import annotations

import argparse
import random
import re
import sys

# words, numbers and dates, strings, two-character operators, any other character
TOKEN = re.compile(r"[A-Za-z_][A-Za-z0-9_]*|[0-9][0-9.\-]*|\.[0-9]+|'[^']*'|\"[^\"]*\"|[!<>?]=|!~|\?~|\S")
INSERTED = ["SELECT", "FROM", "WHERE", "GROUP BY", "ORDER BY", "BY", "PIVOT BY", "LIMIT", "HAVING", "AS", "AND",
            "OR", "NOT", "IN", "IS", "NULL", "BETWEEN", "DESC", "OPEN ON", "CLOSE", "CLEAR", "DISTINCT", ",", "(",
            ")", "[", ".", "*", "+", "-", "=", "~", "#", ";", "/*", "'", "'食'", "é"]
SWAPPED = ["1", "1.5", "2014-01-01", "'x'", '"x"', "TRUE", "NULL", "x", "(1, 2)", "count(*)", "-1", "'é食'", "食"]


def mutations(q: str) -> list[str]:
    spans = [m.span() for m in TOKEN.finditer(q)]
    out = []
    for i, (start, end) in enumerate(spans):
        out.append(q[:end])
        out += [f"{q[:start]}{w} {q[start:]}" for w in INSERTED]
        out += [f"{q[:start]}{w}{q[end:]}" for w in SWAPPED]
        if i + 1 < len(spans):
            out.append(q[:start] + q[spans[i + 1][0]:])
    return out


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("files", nargs="+")
    ap.add_argument("--count", type=int, default=2000)
    ap.add_argument("--seed", type=int, default=1)
    a = ap.parse_args()
    queries = [line.strip() for f in a.files for line in open(f) if line.strip() and not line.startswith("--")]
    every = sorted({m for q in queries for m in mutations(q) if "\n" not in m})
    rng = random.Random(a.seed)
    for q in rng.sample(every, min(a.count, len(every))):
        print(q)
    return 0


if __name__ == "__main__":
    sys.exit(main())
