"""Diff adzuki's PRINT against beanquery's on many ledgers: every entry, as ledger text.

Usage: uv run print_corpus.py ADZUKI_BIN PATH... [--show N]

Each PATH is a ledger or a directory searched for *.beancount / *.bean. Python runs in a forked child per ledger, so
a crash in Beancount (or Beancount raising) marks that ledger "undefined" instead of failing the run. Exit status: 0
when every defined ledger matches.
"""

from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

from beancount import loader

from diff_corpus import ledgers, refused, unread
from query_diff import difference
from query_dump import answer

QUERY = "PRINT"


def python_answer(ledger: Path, dest: Path) -> dict | str:
    """beanquery's answer, from a child process; a string saying why when it has none."""
    pid = os.fork()
    if pid == 0:
        try:
            entries, errors, options = loader.load_file(str(ledger))
            dest.write_text(json.dumps({**answer(entries, options, QUERY), "unread": unread(errors)},
                                       ensure_ascii=False))
            os._exit(0)
        except BaseException as e:  # noqa: BLE001 - any Python failure is reported, not raised
            dest.write_text(f"{type(e).__name__}: {e}")
            os._exit(3)
    _, status = os.waitpid(pid, 0)
    if os.WIFSIGNALED(status):
        return f"signal {os.WTERMSIG(status)}"
    if os.WEXITSTATUS(status) != 0:
        return dest.read_text()
    want = json.loads(dest.read_text())
    if "error" in want:
        return f"beanquery raised {want['error']['kind']}"
    if isinstance(want.get("text"), dict):
        return f"beanquery's printer raised {want['text']['kind']}"
    return want


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("adzuki", type=Path)
    ap.add_argument("paths", type=Path, nargs="+")
    ap.add_argument("--show", type=int, default=10, help="differing ledgers to print")
    a = ap.parse_args()

    files = ledgers(a.paths)
    matched, differ, undefined = 0, [], []
    with tempfile.TemporaryDirectory() as tmp:
        queries = Path(tmp) / "print.bql"
        queries.write_text(QUERY + "\n")
        for ledger in files:
            want = python_answer(ledger, Path(tmp) / "want.json")
            if isinstance(want, str):
                undefined.append((ledger, want))
                continue
            out = subprocess.run([a.adzuki, "query", ledger, "--dump", queries], capture_output=True, text=True)
            if want["unread"]:
                d = refused(out, want["unread"])
            else:
                got = json.loads(out.stdout) if out.returncode == 0 else {"q": QUERY, "error": {"kind": out.stderr}}
                d = difference(want, got, messages=True, text=True)
            if d:
                differ.append((ledger, d))
            else:
                matched += 1
    for ledger, why in undefined:
        print(f"UNDEFINED {ledger.name}: {why.splitlines()[0] if why else ''}"[:300])
    for ledger, d in differ[: a.show]:
        print(f"DIFFER {ledger.name}\n{d}")
    print(f"{matched} match, {len(differ)} differ, {len(undefined)} undefined, of {len(files)}")
    return 1 if differ else 0


if __name__ == "__main__":
    sys.exit(main())
