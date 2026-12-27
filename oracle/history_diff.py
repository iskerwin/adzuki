"""Check `adzuki history` and `adzuki backup` on random fictional repositories whose every change is known.

  uv run history_diff.py ADZUKI [CASES] [--seed N]

For each: between any two commits, and a commit and the files, the balances that differ are the difference of
Beancount's balances of the two checkouts, and the entries that differ are those the generator changed; each entry's
history is the commits it was changed in, through moves, renamed files and new alignment; `blame` names the last commit
that wrote one of its lines, or moved them; and a backup unpacked elsewhere loads to the same dump. The repository is left as it was.
"""

from __future__ import annotations

import argparse
import json
import os
import random
import shutil
import subprocess
import sys
import tempfile
import zipfile
from collections import defaultdict
from concurrent.futures import ProcessPoolExecutor
from decimal import Decimal
from pathlib import Path

from beancount import loader
from beancount.core import data

ENV = {**{k: v for k, v in os.environ.items() if not k.startswith("GIT_")},
       "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_NOSYSTEM": "1",
       "GIT_AUTHOR_NAME": "Ann", "GIT_AUTHOR_EMAIL": "ann@example.com",
       "GIT_COMMITTER_NAME": "Ann", "GIT_COMMITTER_EMAIL": "ann@example.com"}
ACCOUNTS = ["Expenses:Food", "Expenses:Rent", "Expenses:Travel", "Assets:Bank", "Assets:Cash"]
HEAD = 'include "20*/*.bean"\n\n' + "".join(f"2020-01-01 open {a}\n" for a in [*ACCOUNTS, "Equity:Opening"])
# a pad moves with what it covers: its amount isn't written anywhere
HEAD += "2020-01-02 pad Assets:Cash Equity:Opening\n2020-01-03 balance Assets:Cash 500 USD\n"
NOW = "files"


class Entry:
    """Its lines, each with the commit that wrote it (for blame), and the commits that changed it (for history)."""

    def __init__(self, n: int, rng: random.Random, at: str):
        self.n, self.width = n, 2
        a, b = rng.sample(ACCOUNTS, 2)
        number = f"{rng.randrange(1, 90000) / 100:.2f}"
        self.lines = [[f'2025-{rng.randrange(1, 13):02}-{rng.randrange(1, 28):02} * "Shop {n}" "Bought-{n} thing-{n}" #t{n}', at],
                      [f"  {a} {number} USD ; to {n}", at], [f"  {b} -{number} USD ; from {n}", at]]
        self.changed = [at]
        self.moved: set[str] = set()

    def text(self) -> str:
        return "".join(line.replace(" USD", " " * self.width + "USD") + "\n" for line, _ in self.lines)


class Case:
    def __init__(self, seed: int, top: Path):
        self.rng, self.top = random.Random(seed), top
        self.files: dict[str, list[Entry]] = {"2025/a.bean": [], "2025/b c.bean": []}
        self.count = 0
        self.versions: list[tuple[str, dict[int, str]]] = []
        self.git("init", "-q", "-b", "main")
        (top / "main.bean").write_text(HEAD)

    def git(self, *args: str) -> str:
        return subprocess.run(["git", "-C", self.top, *args], check=True, env=ENV, capture_output=True, text=True).stdout

    def step(self, at: str) -> None:
        rng = self.rng
        for _ in range(rng.randrange(1, 5)):
            full = [(f, e) for f, all_ in self.files.items() for e in all_]
            op = rng.choice(["add", "add", "add", "number", "note", "unnote", "delete", "move", "align", "rename"])
            if op == "add" or not full:
                self.count += 1
                self.files[rng.choice(list(self.files))].append(Entry(self.count, rng, at))
                continue
            f, e = rng.choice(full)
            if op == "number":
                new = f"{rng.randrange(1, 90000) / 100:.2f}"
                for i, sign in ((1, ""), (2, "-")):
                    words = e.lines[i][0].split()
                    line = f"  {words[0]} {sign}{new} {' '.join(words[2:])}"
                    if line != e.lines[i][0]:
                        e.lines[i] = [line, at]
                        self.touch(e, at)
            elif op == "note" and len(e.lines) == 3:
                e.lines.append([f'  note: "about {e.n}, {at}"', at])
                self.touch(e, at)
            elif op == "unnote" and len(e.lines) == 4 and e.changed[-1] != at:
                e.lines.pop()
                self.touch(e, at)
            elif op == "delete":
                self.files[f].remove(e)
            elif op == "move":
                to = rng.choice([x for x in self.files if x != f])
                self.files[f].remove(e)
                self.files[to].append(e)
                e.moved.add(at)
            elif op == "align":
                e.width = rng.randrange(1, 12)
            elif op == "rename" and len(self.files[f]) > 2:
                for x in self.files[f]:
                    x.moved.add(at)
                self.files = {(f"2025/{at}-{len(x)}.bean" if x == f else x): v for x, v in self.files.items()}

    @staticmethod
    def touch(e: Entry, at: str) -> None:
        if e.changed[-1] != at:
            e.changed.append(at)

    def write(self) -> None:
        for old in self.top.glob("20*/*.bean"):
            old.unlink()
        for f, all_ in self.files.items():
            (self.top / f).parent.mkdir(exist_ok=True)
            (self.top / f).write_text("\n".join(e.text() for e in all_))

    def state(self) -> dict[int, str]:
        return {e.n: "".join(x for x, _ in e.lines) for all_ in self.files.values() for e in all_}


def balances(main: Path) -> dict[tuple[str, str], Decimal]:
    entries, errors, _ = loader.load_file(str(main))
    assert not errors, errors
    out: dict[tuple[str, str], Decimal] = defaultdict(Decimal)
    for e in entries:
        if isinstance(e, data.Transaction):
            for p in e.postings:
                out[p.account, p.units.currency] += p.units.number
    return out


def number(text: str) -> int:
    return int(text.split('"Shop ')[1].split('"')[0])


def run(args: tuple[str, int]) -> list[str]:
    adzuki, seed = args
    bad: list[str] = []

    def ask(*a: str) -> object:
        r = subprocess.run([adzuki, *a, "--json"], capture_output=True, text=True, env=ENV)
        if r.returncode or r.stderr:
            bad.append(f"seed {seed}: {a}: {r.returncode} {r.stderr}")
            return None
        return json.loads(r.stdout)

    with tempfile.TemporaryDirectory() as tmp:
        c = Case(seed, Path(tmp).resolve())
        rng = c.rng
        sums = {}
        for i in range(rng.randrange(3, 8)):
            at = f"c{i}"
            c.step(at)
            c.write()
            sums[at] = balances(c.top / "main.bean")
            c.git("add", "-A")
            c.git("commit", "-q", "--allow-empty", "-m", at)
            c.versions.append((at, c.state()))
        c.step(NOW)
        c.write()
        sums[NOW] = balances(c.top / "main.bean")
        main = str(c.top / "main.bean")
        ids = dict(line.split(" ") for line in c.git("log", "--format=%s %H").splitlines())

        def repository() -> dict[str, bytes]:
            return {str(p): p.read_bytes() for p in (c.top / ".git").rglob("*") if p.is_file()}

        was = repository()

        states = dict(c.versions) | {NOW: c.state()}
        names = list(states)
        for _ in range(4):
            a, b = rng.choice(names[:-1]), rng.choice(names)
            got = ask("history", "diff", main, ids[a], *([] if b == NOW else [ids[b]]))
            if got is None:
                continue
            keys = sums[a].keys() | sums[b].keys()
            want = {k: (sums[a].get(k, 0), sums[b].get(k, 0)) for k in keys if sums[a].get(k, 0) != sums[b].get(k, 0)}
            have = {(x["account"], x["currency"]): (Decimal(x["before"]), Decimal(x["after"])) for x in got["balances"]}
            if want != have:
                bad.append(f"seed {seed}: balances {a}..{b}: {have} for {want}")
            old, new = states[a], states[b]
            want = {(n if n in old else None, n if n in new else None)
                    for n in old.keys() | new.keys() if old.get(n) != new.get(n)}
            have = [tuple(x[s] and number(x[s]["text"]) for s in ("before", "after")) for x in got["entries"]]
            if len(have) != len(set(have)) or set(have) != want:
                bad.append(f"seed {seed}: entries {a}..{b}: {have} for {want}")

        for f, all_ in c.files.items():
            text = (c.top / f).read_text().splitlines()
            for e in rng.sample(all_, min(3, len(all_))):
                line = 1 + next(i for i, x in enumerate(text) if f'"Shop {e.n}"' in x) + rng.randrange(len(e.lines))
                got = ask("history", "entry", main, f"{f}:{line}")
                have = got and [s["commit"]["subject"] if s["commit"] else NOW for s in got]
                if have != e.changed[::-1]:
                    bad.append(f"seed {seed}: entry {e.n}: {have} for {e.changed[::-1]}")
            got = ask("history", "blame", main, f)
            order = {n: i for i, n in enumerate(names)}
            committed = f in c.git("ls-tree", "-r", "-z", "--name-only", "HEAD").split("\0")
            # git may count a line moved to another file as written there, or, taking the file for a renamed one, not
            want = {}
            for e in all_:
                last = max((x for _, x in e.lines), key=order.get)
                want[e.n] = {last} | {m for m in e.moved if order[m] > order[last]} if committed else {NOW}
            have = got and {number(b["entry"]["text"]): b["commit"]["subject"] if b["commit"] else NOW for b in got}
            if all_ and (not have or have.keys() != want.keys() or any(have[n] not in want[n] for n in want)):
                bad.append(f"seed {seed}: blame {f}: {have} for {want}")

        # not even the index is written
        if repository() != was:
            bad.append(f"seed {seed}: the repository changed")

        with tempfile.TemporaryDirectory() as other:
            # a document outside the ledger's folder, too
            place = Path(other).resolve()
            books, papers = place / "old/books", place / "old/papers"
            shutil.copytree(c.top, books)
            papers.mkdir()
            (papers / "收据 1.pdf").write_bytes(rng.randbytes(3000))
            with (books / "main.bean").open("a") as out:
                out.write('2025-01-01 document Assets:Bank "../papers/收据 1.pdf"\n')
            # the settings of the ledger, in a folder above it
            (place / "old/ledger-x.json").write_text('{"main": "books/main.bean"}')
            zipped = place / "b.zip"
            r = subprocess.run([adzuki, "backup", books / "main.bean", "--output", zipped], capture_output=True, text=True)
            again = subprocess.run([adzuki, "backup", books / "main.bean", "--output", zipped], capture_output=True)
            if r.returncode or again.returncode != 2:
                bad.append(f"seed {seed}: backup {r.returncode} {r.stderr}, again {again.returncode}")
                return bad
            with zipfile.ZipFile(zipped) as z:
                if z.testzip() or any(".git" in n for n in z.namelist()):
                    bad.append(f"seed {seed}: backup has {z.namelist()}")
                z.extractall(place / "new")

            if not (place / "new/ledger-x.json").is_file():
                bad.append(f"seed {seed}: the backup is without the settings")

            def dump(root: Path) -> str:
                r = subprocess.run([adzuki, "dump", root / "books/main.bean"], capture_output=True, text=True, check=True)
                return r.stdout.replace(str(root), "")

            if dump(place / "old") != dump(place / "new"):
                bad.append(f"seed {seed}: the backup loads otherwise")
    return bad


def main() -> int:
    p = argparse.ArgumentParser()
    p.add_argument("adzuki")
    p.add_argument("cases", nargs="?", type=int, default=100)
    p.add_argument("--seed", type=int, default=1)
    a = p.parse_args()
    adzuki = str(Path(a.adzuki).resolve())
    with ProcessPoolExecutor() as pool:
        bad = [b for b in pool.map(run, [(adzuki, a.seed * 100_000 + i) for i in range(a.cases)]) if b]
    for b in bad[:8]:
        print("\n".join(b[:3]))
    print(f"{a.cases} repositories, {len(bad)} differ")
    return bool(bad)


if __name__ == "__main__":
    sys.exit(main())
