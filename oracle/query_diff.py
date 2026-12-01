"""Run a file of queries through beanquery (`query_dump.py`) and `adzuki query --dump` on one ledger and list where
they differ: columns and types, rows, or the error (kind and position; messages compared separately). A query on
which beanquery raises a Python exception at run time is skipped and counted.

  uv run query_diff.py ADZUKI LEDGER QUERIES [--messages]
"""

from __future__ import annotations

import argparse
import re
import json
import subprocess
import sys

from beancount import loader

import query_json
from query_dump import answer


# beanquery's own errors; any other kind is a Python exception escaping beanquery at run time (deviations.md)
BQL_ERRORS = ('ParseError', 'CompilationError')


def crashed(want: dict) -> bool:
    """Whether beanquery raised a Python exception at run time instead of answering."""
    return 'error' in want and want['error']['kind'] not in BQL_ERRORS


FROZENSET = re.compile(r"frozenset\(\{([^{}]*)\}\)")


def sorted_sets(text: str) -> str:
    """The items of each `frozenset({...})` sorted: Python writes them in hash order, adzuki sorted (deviation 16)."""
    return FROZENSET.sub(lambda m: 'frozenset({' + ', '.join(sorted(m.group(1).split(', '))) + '})', text)


ENTRY = re.compile(r"\d{4}-\d\d-\d\d \S+")


def sorted_ties(text: str) -> str:
    """A PRINT's entries with those tied on date and type sorted: plugins insert some from a set, which Python orders
    by hash, adzuki by account and currency (deviation 12). Blank lines keep their places."""
    chunks: list[list[str]] = []  # [blank lines before, the entry's lines]
    blank = ''
    for line in text.splitlines(keepends=True):
        if line == '\n':
            blank += line
        elif ENTRY.match(line) or not chunks:
            chunks.append([blank, line])
            blank = ''
        else:
            chunks[-1][1] += blank + line
            blank = ''
    out = []
    i = 0
    while i < len(chunks):
        m = ENTRY.match(chunks[i][1])
        j = i + 1
        while m and j < len(chunks) and (n := ENTRY.match(chunks[j][1])) and n.group() == m.group():
            j += 1
        group = chunks[i:j]
        out.extend(b + e for (b, _), e in zip(group, sorted(e for _, e in group)))
        i = j
    return ''.join(out) + blank


def unrendered(want: dict) -> bool:
    """Whether beanquery answered but its text renderer raised (so there is no text to compare)."""
    return isinstance(want.get('text'), dict)


def text_difference(want: dict, got: dict) -> str | None:
    """How adzuki's text or CSV differs from beanquery's, byte for byte but for the order in sets (deviation 16), or
    None. Not compared: a result with an `id` column, and what beanquery's renderer failed to write."""
    if any(name == 'id' for name, _ in want['columns']):
        return None
    for key in ('text', 'csv'):
        w, g = want.get(key), got.get(key)
        if not isinstance(w, str):
            continue
        w = sorted_sets(w)
        if got['q'].lstrip()[:5].upper() == 'PRINT':
            w, g = sorted_ties(w), sorted_ties(g or '')
        if w == g:
            continue
        wl, gl = w.splitlines(keepends=True), (g or '').splitlines(keepends=True)
        first = next(i for i, (x, y) in enumerate(zip(wl + [None], gl + [None])) if x != y)
        return (f"{key.upper()} {got['q']} (line {first})\n"
                f"  beanquery {wl[first] if first < len(wl) else None!r}\n"
                f"  adzuki    {gl[first] if first < len(gl) else None!r}")
    return None


def json_difference(want: dict, got: dict, ids: list[int]) -> str | None:
    """How adzuki's JSON, read back into Python's objects, differs from beanquery's columns and rows, or None."""
    if not isinstance(got.get('json'), str):
        return None
    try:
        columns, rows = query_json.rows(got['json'])
    except Exception as e:  # noqa: BLE001 - JSON that doesn't read back is a difference
        return f"JSON {got['q']}: can't read it back: {type(e).__name__}: {e}"
    if columns != want['columns']:
        return f"JSON {got['q']}\n  beanquery {want['columns']}\n  adzuki    {columns}"
    rows = [[v for i, v in enumerate(r) if i not in ids] for r in rows]
    wanted = [[v for i, v in enumerate(r) if i not in ids] for r in want['rows']]
    if rows == wanted:
        return None
    first = next(i for i, (x, y) in enumerate(zip(wanted + [None], rows + [None])) if x != y)
    return (f"JSON {got['q']} (row {first})\n"
            f"  beanquery {wanted[first] if first < len(wanted) else None}\n"
            f"  adzuki    {rows[first] if first < len(rows) else None}")


def difference(want: dict, got: dict, messages: bool = False, text: bool = False) -> str | None:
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
        return (text_difference(want, got) or json_difference(want, got, ids)) if text else None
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
    ap.add_argument('--text', action='store_true', help='also compare the text output')
    a = ap.parse_args()
    entries, _, options = loader.load_file(a.ledger)
    out = subprocess.run([a.adzuki, 'query', a.ledger, '--dump', a.queries], capture_output=True, text=True, check=True)
    ours = [json.loads(line) for line in out.stdout.split("\n") if line]
    bad = crashes = raised = 0
    for got in ours:
        want = answer(entries, options, got['q'])
        if crashed(want):
            crashes += 1
            continue
        if a.text and unrendered(want):
            raised += 1
            print(f"UNRENDERED {got['q']}: beanquery's renderer raised {want['text']}")
        d = difference(want, got, a.messages, a.text)
        if d:
            bad += 1
            print(d)
    print(f"{len(ours)} queries, {bad} differ, {crashes} skipped (beanquery raised at run time)"
          + (f", {raised} without text (beanquery's renderer raised)" if a.text else ""))
    return 1 if bad else 0


if __name__ == '__main__':
    sys.exit(main())
