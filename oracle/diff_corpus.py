"""Diff adzuki against Python Beancount on many ledgers.

Usage: uv run diff_corpus.py ADZUKI_BIN PATH... [--stage parse] [--show N] [--out DIR]

Each PATH is a ledger or a directory searched for *.beancount / *.bean.
Python runs in a forked child per ledger, so a crash in Beancount's C code
(it segfaults or corrupts its state on division by zero) marks that ledger "undefined" instead of
killing the run. A ledger that differs and uses a plugin adzuki has not
ported yet (adzuki reports it with a LoadError starting with
UNSUPPORTED) is counted as "unsupported", not as a difference. Exit status:
0 when every defined, supported ledger matches.
"""

from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

from compare import compare
from dump import dump


def ledgers(paths: list[Path]) -> list[Path]:
    out: list[Path] = []
    for p in paths:
        if p.is_dir():
            out.extend(sorted(q for q in p.rglob("*") if q.suffix in (".beancount", ".bean")))
        else:
            out.append(p)
    return out


UNSUPPORTED = "Plugin not ported to adzuki"


def unsupported(dump: dict) -> list[str]:
    return [e["message"] for e in dump["errors"]
            if e["type"] == "LoadError" and e["message"].startswith(UNSUPPORTED)]


def python_dump(ledger: Path, stage: str, dest: Path) -> str | None:
    """Dump in a child process; None on success, else why it failed."""
    pid = os.fork()
    if pid == 0:
        try:
            d = dump(ledger, stage)
            dest.write_text(json.dumps(d, ensure_ascii=False))
            # A failed C call that Beancount does not check (division by zero)
            # leaves an exception set; the next call then reports SystemError
            # and everything after it is garbage.
            os._exit(4 if any("SystemError" in e["message"] for e in d["errors"]) else 0)
        except BaseException as e:  # noqa: BLE001 - any Python failure is reported, not raised
            dest.write_text(f"{type(e).__name__}: {e}")
            os._exit(3)
    _, status = os.waitpid(pid, 0)
    if os.WIFSIGNALED(status):
        return f"signal {os.WTERMSIG(status)}"
    if os.WEXITSTATUS(status) == 4:
        return "SystemError: Beancount left a C error unchecked"
    if os.WEXITSTATUS(status) != 0:
        return dest.read_text()
    return None


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("adzuki", type=Path)
    ap.add_argument("paths", type=Path, nargs="+")
    ap.add_argument("--stage", default="parse")
    ap.add_argument("--show", type=int, default=5, help="differences to print per ledger")
    ap.add_argument("--out", type=Path, help="keep both dumps of differing ledgers here")
    a = ap.parse_args()

    files = ledgers(a.paths)
    matched, differ, undefined, skipped = 0, [], [], []
    with tempfile.TemporaryDirectory() as tmp:
        exp, act = Path(tmp) / "exp.json", Path(tmp) / "act.json"
        for ledger in files:
            why = python_dump(ledger, a.stage, exp)
            if why is not None:
                undefined.append((ledger, why.splitlines()[0] if why else "?"))
                continue
            r = subprocess.run([str(a.adzuki), "dump", str(ledger), "--stage", a.stage, "-o", str(act)],
                               capture_output=True, text=True)
            if r.returncode != 0:
                differ.append(ledger)
                print(f"DIFF {ledger}: adzuki failed: {r.stderr.strip()[:300]}")
                continue
            actual = json.loads(act.read_text())
            out = compare(json.loads(exp.read_text()), actual)
            if not out:
                matched += 1
                continue
            if why := unsupported(actual):
                skipped.append((ledger, why[0]))
                continue
            differ.append(ledger)
            print(f"DIFF {ledger}")
            for line in out[: a.show]:
                print(f"  {line}")
            if a.out:
                a.out.mkdir(parents=True, exist_ok=True)
                stem = ledger.stem
                (a.out / f"{stem}.expected.json").write_text(exp.read_text())
                (a.out / f"{stem}.actual.json").write_text(act.read_text())
    for ledger, why in undefined:
        print(f"UNDEFINED {ledger}: {why}")
    for ledger, why in skipped:
        print(f"UNSUPPORTED {ledger}: {why}")
    print(f"{matched} match, {len(differ)} differ, {len(undefined)} undefined, "
          f"{len(skipped)} unsupported, of {len(files)}")
    return 1 if differ else 0


if __name__ == "__main__":
    sys.exit(main())
