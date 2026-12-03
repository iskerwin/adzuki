"""Dump a ledger as Python Beancount loads it, in adzuki's canonical JSON format.

Usage: uv run dump.py LEDGER [--stage full|book|parse] [-o OUT.json]

`full` (the default) is what `loader.load_file` returns, run through
`loader._load` so no pickle cache is read or written next to the ledger. `parse` stops
before booking: entries are parsed, merged across includes and sorted, as
the loader has them just before `booking.book`. `book` is `parse` followed
by `booking.book`, before plugins and validation.

The format is defined in docs/dump-format.md. In short:
- entries are kept in loader order (this also checks adzuki's sort);
- every number is str(Decimal), so scale and exponent survive;
- paths are relative to the root file's directory, so dumps are portable;
- errors carry type, file and line; the message is kept but never compared.
"""

from __future__ import annotations

import argparse
import datetime
import decimal
import enum
import json
import os
import sys
from pathlib import Path

import beancount
from beancount.core.display_context import Precision
from beancount import loader
from beancount.core import data, number
from beancount.parser import booking

FORMAT = 3

# Options that describe the run rather than the ledger.
SKIP_OPTIONS = {"filename", "include", "input_hash", "dcontext", "insert_pythonpath", "pythonpath"}


class Dumper:
    def __init__(self, root: Path):
        # Lexical, like the loader's normpath: symlinks are not followed.
        self.base = os.path.dirname(os.path.normpath(os.path.abspath(root)))

    def path(self, p: str) -> str:
        # Names such as "<load>" or "<auto_accounts>" are not paths; keep them.
        if not os.path.isabs(p):
            return p
        return Path(os.path.relpath(os.path.normpath(p), self.base)).as_posix()

    def value(self, v):
        if v is number.MISSING:
            return {"type": "MISSING"}
        if isinstance(v, type):
            # A custom value's dtype: str, Decimal, date, bool, Amount.
            return v.__name__
        if v is None or isinstance(v, (bool, int, str)):
            return v
        if isinstance(v, decimal.Decimal):
            return str(v)
        if isinstance(v, datetime.date):
            return v.isoformat()
        if isinstance(v, enum.Enum):
            return v.name
        if isinstance(v, (set, frozenset)):
            return sorted(self.value(x) for x in v)
        if isinstance(v, (list, tuple)) and not hasattr(v, "_fields"):
            return [self.value(x) for x in v]
        if isinstance(v, dict):
            return {str(k): self.value(x) for k, x in sorted(v.items(), key=lambda kv: str(kv[0]))}
        if hasattr(v, "_fields"):
            return self.record(v)
        return str(v)

    def meta(self, m) -> dict | None:
        if m is None:
            return None
        out = {}
        for k, v in sorted(m.items()):
            if k == "filename":
                out[k] = self.path(v)
            else:
                out[k] = self.value(v)
        return out

    def record(self, r) -> dict:
        out = {"type": type(r).__name__}
        for f in r._fields:
            v = getattr(r, f)
            out[f] = self.meta(v) if f == "meta" else self.value(v)
        return out

    def error(self, e) -> dict:
        src = getattr(e, "source", None) or {}
        return {
            "type": type(e).__name__,
            "file": self.path(src["filename"]) if src.get("filename") else None,
            "line": src.get("lineno"),
            "message": str(getattr(e, "message", e)),
        }


def load(ledger: Path, stage: str):
    path = os.path.normpath(os.path.abspath(ledger))
    if stage == "full":
        # load_file without its cache (Beancount 3.2.3).
        return loader._load([(path, True)], None, None, None)
    # Mirrors the start of loader._load.
    entries, errors, options = loader._parse_recursive([(path, True)], None, None)
    entries.sort(key=data.entry_sortkey)
    if stage == "book":
        entries, booking_errors = booking.book(entries, options)
        errors = errors + booking_errors
    return entries, errors, options


def display(dcontext) -> dict:
    """Each currency's fractional digits: [most common, maximum], as the display context gives them."""
    out = {}
    for currency, c in sorted(dcontext.ccontexts.items()):
        digits = [c.get_fractional(Precision.MOST_COMMON), c.get_fractional(Precision.MAXIMUM)]
        if currency != "__default__" and digits != [None, None]:
            out[currency] = digits
    return out


def dump(ledger: Path, stage: str = "full") -> dict:
    entries, errors, options = load(ledger, stage)
    d = Dumper(ledger)
    return {
        "format": FORMAT,
        "engine": "beancount",
        "version": beancount.__version__,
        "stage": stage,
        "files": sorted(d.path(p) for p in options["include"]),
        "options": {k: d.value(v) for k, v in sorted(options.items()) if k not in SKIP_OPTIONS},
        "display": display(options["dcontext"]),
        "entries": [d.record(e) for e in entries],
        "errors": [d.error(e) for e in errors],
    }


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("ledger", type=Path)
    ap.add_argument("--stage", choices=["full", "book", "parse"], default="full")
    ap.add_argument("-o", "--output", type=Path)
    a = ap.parse_args()
    out = json.dumps(dump(a.ledger, a.stage), ensure_ascii=False, indent=1) + "\n"
    if a.output:
        a.output.write_text(out, encoding="utf-8")
    else:
        sys.stdout.write(out)
    return 0


if __name__ == "__main__":
    sys.exit(main())
