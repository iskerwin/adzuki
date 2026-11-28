"""Compare two canonical dumps (see docs/dump-format.md) and report semantic differences.

Usage: uv run compare.py EXPECTED.json ACTUAL.json [--limit N]

Exit status: 0 when they match, 1 when they differ, 2 on bad input.
Error messages, engine name and version are not compared; everything else is.
"""

from __future__ import annotations

import argparse
import json
import sys
from collections import Counter
from pathlib import Path


def entry_key(e: dict) -> str:
    m = e.get("meta") or {}
    return f"{e.get('type')} {e.get('date')} {m.get('filename')}:{m.get('lineno')}"


def diff(a, b, path: str, out: list[str]) -> None:
    if type(a) is not type(b):
        out.append(f"{path}: {a!r} != {b!r}")
    elif isinstance(a, dict):
        for k in sorted(set(a) | set(b)):
            if k not in a:
                out.append(f"{path}.{k}: missing in expected, actual {b[k]!r}")
            elif k not in b:
                out.append(f"{path}.{k}: missing in actual, expected {a[k]!r}")
            else:
                diff(a[k], b[k], f"{path}.{k}", out)
    elif isinstance(a, list):
        if len(a) != len(b):
            out.append(f"{path}: length {len(a)} != {len(b)}")
        for i, (x, y) in enumerate(zip(a, b)):
            diff(x, y, f"{path}[{i}]", out)
    elif a != b:
        out.append(f"{path}: {a!r} != {b!r}")


def compare(exp: dict, act: dict) -> list[str]:
    out: list[str] = []
    for k in ("format", "stage"):
        if exp.get(k) != act.get(k):
            return [f"{k} {exp.get(k)} != {act.get(k)}"]
    diff(exp["files"], act["files"], "files", out)
    diff(exp["options"], act["options"], "options", out)

    ee, ae = exp["entries"], act["entries"]
    if len(ee) != len(ae):
        out.append(f"entries: count {len(ee)} != {len(ae)}")
    for i, (x, y) in enumerate(zip(ee, ae)):
        if entry_key(x) != entry_key(y):
            out.append(f"entries[{i}]: order differs, expected {entry_key(x)}, actual {entry_key(y)}")
            break  # Everything after a misalignment is noise.
        diff(x, y, f"entries[{i}] ({entry_key(x)})", out)

    # A multiset: every LoadError shares the key ("LoadError", "<load>", 0),
    # so three of them must not match one.
    keys = lambda errs: Counter((e["type"], e["file"], e["line"]) for e in errs)
    ce, ca = keys(exp["errors"]), keys(act["errors"])
    for k in sorted(set(ce) | set(ca), key=str):
        if ce[k] != ca[k]:
            out.append(f"errors: {k} expected {ce[k]}, actual {ca[k]}")
    return out


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("expected", type=Path)
    ap.add_argument("actual", type=Path)
    ap.add_argument("--limit", type=int, default=50)
    a = ap.parse_args()
    try:
        exp = json.loads(a.expected.read_text(encoding="utf-8"))
        act = json.loads(a.actual.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as e:
        print(f"compare: {e}", file=sys.stderr)
        return 2
    out = compare(exp, act)
    for line in out[: a.limit]:
        print(line)
    if len(out) > a.limit:
        print(f"... {len(out) - a.limit} more")
    print(f"{'MATCH' if not out else 'DIFF'}: {len(exp['entries'])} entries, {len(out)} differences")
    return 1 if out else 0


if __name__ == "__main__":
    sys.exit(main())
