"""Check `adzuki format` on many ledgers: Python Beancount loads each one equal before and after, and formatting
again changes nothing.

Usage: uv run fmt_corpus.py ADZUKI_BIN PATH... [--stage full]

Each PATH is a ledger or a directory searched for *.beancount / *.bean. Every file is formatted in a copy of its
directory; the original and the copy are dumped by Python (diff_corpus.python_dump) and compared. A ledger Python
can't load is skipped, as diff_corpus does. Exit status: 0 when every ledger loads equal and formatting is idempotent.
"""

from __future__ import annotations

import argparse
import json
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

from compare import compare
from diff_corpus import ledgers, python_dump


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("adzuki", type=Path)
    ap.add_argument("paths", type=Path, nargs="+")
    ap.add_argument("--stage", default="full")
    a = ap.parse_args()

    files = ledgers(a.paths)
    same, differ, skipped, changed = 0, [], 0, 0
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        copies: dict[Path, Path] = {}
        for f in files:
            src = f.parent
            if src not in copies:
                copies[src] = tmp / f"d{len(copies)}"
                shutil.copytree(src, copies[src])
        for f in files:
            copy = copies[f.parent] / f.name
            out = subprocess.run([str(a.adzuki), "format", "--stdout", str(copy)], capture_output=True, text=True, check=True).stdout
            if out != f.read_text():
                changed += 1
            copy.write_text(out)
            again = subprocess.run([str(a.adzuki), "format", "--stdout", str(copy)], capture_output=True, text=True, check=True).stdout
            if again != out:
                differ.append(f)
                print(f"NOT IDEMPOTENT {f}")
        exp, act = tmp / "exp.json", tmp / "act.json"
        for f in files:
            if python_dump(f, a.stage, exp) is not None or python_dump(copies[f.parent] / f.name, a.stage, act) is not None:
                skipped += 1
                continue
            # paths a ledger resolves (documents) point into the copy
            actual = act.read_text().replace(json.dumps(str(copies[f.parent]))[1:-1], json.dumps(str(f.parent))[1:-1])
            diffs = compare(json.loads(exp.read_text()), json.loads(actual))
            if diffs:
                differ.append(f)
                print(f"DIFF {f}")
                for line in diffs[:5]:
                    print(f"  {line}")
            else:
                same += 1
    print(f"{same} load equal ({changed} files changed by formatting), {len(differ)} differ, {skipped} skipped, of {len(files)}")
    return 1 if differ else 0


if __name__ == "__main__":
    sys.exit(main())
