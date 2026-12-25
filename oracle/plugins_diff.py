"""Check WASM plugins and `adzuki export` (docs/extensions.md) against Python Beancount.

  uv run plugins_diff.py ADZUKI PLUGIN.wasm [LEDGER | DIR]... [--sample N]

PLUGIN.wasm is `plugins/` built. On each ledger, made an `.adzuki` one in a folder of its own: a plugin that gives back
every entry leaves the whole dump as it was; those that add, replace, remove and report do what `plugins/checks.py` does
in Beancount; and Beancount reads what `adzuki export` makes of each as the same entries and errors. An export may
refuse, and then must leave nothing. At last, what must fail does, soon and without changing an entry.
"""

from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys
import tempfile
import time
from collections import Counter
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

import compare
import dump

sys.path.insert(0, str(Path(__file__).parent / "plugins"))
MODES = ["same", "add", "tag", "replace", "remove", "report"]


def ledgers(args: list[Path], sample: int | None) -> list[Path]:
    out: list[Path] = []
    for a in args:
        all_ = sorted(p for p in a.rglob("*") if p.suffix in (".beancount", ".bean")) if a.is_dir() else [a]
        out += all_[:: max(1, len(all_) // sample)] if sample else all_
    return out


def run(*a: object) -> subprocess.CompletedProcess[str]:
    return subprocess.run([str(x) for x in a], capture_output=True, text=True, timeout=120)


def dumped(adzuki: str, root: Path) -> dict:
    p = run(adzuki, "dump", root)
    if not p.stdout:
        raise RuntimeError(p.stderr)
    return settle(json.loads(p.stdout))


def settle(d: dict) -> dict:
    """The dump without the names that differ on purpose."""
    text = json.dumps(d).replace("main.adzuki", "main").replace("main.beancount", "main")
    d = json.loads(text)
    d["options"]["plugin"] = [p for p in d["options"]["plugin"] if p[0] not in ("checks.wasm", "checks")]
    return d


def placeless(d: dict, base: Path) -> tuple[Counter, Counter]:
    """The entries and errors without files, lines and what an engine keeps for itself."""

    def bare(v: object) -> object:
        if isinstance(v, dict):
            v = {k: bare(x) for k, x in v.items() if k not in ("filename", "lineno") and not k.startswith("__")}
            return {k: x for k, x in v.items() if not (k == "meta" and not x)}
        if isinstance(v, list):
            return [bare(x) for x in v]
        return v

    entries = []
    for e in d["entries"]:
        name = e.get("filename")
        e = bare(e)
        if name:
            e["file"] = os.path.relpath(name, base)
        entries.append(json.dumps(e, sort_keys=True))
    return Counter(entries), Counter(e["type"] for e in d["errors"] if e["type"] != "PluginError")


def one(job: tuple[str, str, Path]) -> tuple[int, int, list[str], list[str]]:
    adzuki, wasm, ledger = job
    bad: list[str] = []
    refused: list[str] = []
    exported = 0
    try:
        text = ledger.read_text(encoding="utf-8")
    except UnicodeDecodeError:
        return 0, 0, [], []
    if text and not text.endswith("\n"):
        text += "\n"
    with tempfile.TemporaryDirectory(prefix="adzuki-plugins-") as t:
        top = Path(t).resolve()
        home = top / "ledger"
        home.mkdir()
        many = sum(1 for _ in ledger.parent.iterdir())
        for f in ledger.parent.iterdir():
            # the corpus is hundreds of ledgers in one folder, on their own unless one includes another
            if not f.name.startswith("main.") and (many <= 60 or f.is_dir() or f.name in text or "*" in text):
                (home / f.name).symlink_to(f.resolve())
        (home / "checks.wasm").symlink_to(Path(wasm).resolve())
        a, b = home / "main.adzuki", home / "main.beancount"
        for mode in MODES:
            a.write_text(text + f'plugin "checks.wasm" "{mode}"\n', encoding="utf-8")
            b.write_text(text + f'plugin "checks" "{mode}"\n', encoding="utf-8")
            act = dumped(adzuki, a)
            try:
                raw = dump.dump(b)
            except Exception:  # noqa: BLE001 - Python's loader itself fails on it: nothing to compare with
                return 0, 0, [], [f"{ledger.name}: Python can't load it"]
            what = compare.compare(settle(raw), act)
            if mode == "same":
                b.write_text(text + "\n", encoding="utf-8")
                plain = dumped(adzuki, b)
                if plain != act:
                    bad.append(f"{ledger} same: the dump changed: {compare.compare(plain, act)[:2]}")
                b.write_text(text + f'plugin "checks" "{mode}"\n', encoding="utf-8")
                # what differs without the plugin too is another check's business
                what = [] if compare.compare(settle(dump.dump(b)), plain) else what
            if what:
                bad.append(f"{ledger} {mode}: {what[:2]}")
                continue
            to = top / f"plain-{mode}"
            p = run(adzuki, "export", a, "--to", to)
            left = [f.name for f in top.iterdir() if f.name.startswith("plain-") and f.name not in done(top)]
            if p.returncode:
                if left:
                    bad.append(f"{ledger} {mode}: a refused export left {left}")
                refused.append(f"{ledger.name} {mode}: {' '.join(p.stderr.split())[:260]}")
                continue
            exported += 1
            (top / f"{to.name}.done").touch()
            got = dump.dump(Path(p.stdout.strip()))
            if placeless(got, to) != placeless(raw, home):
                x, y = placeless(raw, home), placeless(got, to)
                bad.append(f"{ledger} {mode}: exported: lacks {list((x[0] - y[0]) + (x[1] - y[1]))[:1]}, has {list((y[0] - x[0]) + (y[1] - x[1]))[:1]}")
    return len(MODES), exported, bad, refused


def done(top: Path) -> set[str]:
    names = {f.name for f in top.glob("*.done")}
    return names | {n.removesuffix(".done") for n in names}


def failures(adzuki: str, wasm: str) -> list[str]:
    """What must fail: an error each, soon, and every entry as it was."""
    bad = []
    text = '2020-01-01 open Assets:A\n2020-01-02 note Assets:A "n"\n'
    expect = {
        "refuse": "it won't", "panic": "it stopped", "endless": "billion steps", "memory": "it stopped", "nowhere": "changed entry",
        "twice": "twice", "date": "not a date", "account": "not an account", "half": "not a date", "": "unknown check",
    }  # fmt: skip
    with tempfile.TemporaryDirectory(prefix="adzuki-plugins-") as t:
        a = Path(t) / "main.adzuki"
        files = {
            "checks.wasm": Path(wasm).read_bytes(),
            "text.wasm": b"not wasm",
            "cut.wasm": Path(wasm).read_bytes()[:5000],
            # a module that asks for a file function of WASI's
            "wasi.wasm": bytes.fromhex("0061736d01000000010401600000021f0116776173695f736e617073686f745f70726576696577310466642d78000003020100070701037275" "6e0001")
            + b"\n\x04\x01\x02\x00\x0b",
        }
        for n, c in files.items():
            (Path(t) / n).write_bytes(c)
        cases = [("checks.wasm", m, why) for m, why in expect.items()]
        cases += [("text.wasm", "", "not a WASM file"), ("cut.wasm", "", "can't be"), ("wasi.wasm", "", "asks for wasi_snapshot_preview1 fd-x"), ("gone.wasm", "", "not found")]
        for name, mode, why in cases:
            a.write_text(text + f'plugin "{name}" "{mode}"\n', encoding="utf-8")
            start = time.monotonic()
            d = dumped(adzuki, a)
            took = time.monotonic() - start
            errors = [e["message"] for e in d["errors"]]
            if len(errors) != 1 or why not in errors[0] or len(d["entries"]) != 2 or took > 60:
                bad.append(f"{name} {mode}: {took:.1f} s, {len(d['entries'])} entries, {errors}")
            else:
                print(f"  {name} {mode}: {took:.1f} s: {errors[0][:170]}")
            if run(adzuki, "export", a, "--to", Path(t) / "out").returncode == 0:
                bad.append(f"{name} {mode}: exported")
        # in a plain file, and in an included one, it doesn't run
        b = Path(t) / "main.beancount"
        b.write_text(text + 'plugin "checks.wasm" "remove"\n', encoding="utf-8")
        d = dumped(adzuki, b)
        if len(d["entries"]) != 2 or "Error importing" not in str(d["errors"]):
            bad.append(f"a plain ledger: {d['errors']}")
        (Path(t) / "more.adzuki").write_text('plugin "checks.wasm" "remove"\n')
        a.write_text(text + 'include "more.adzuki"\n', encoding="utf-8")
        d = dumped(adzuki, a)
        if len(d["entries"]) != 2 or "only the main file" not in str(d["errors"]):
            bad.append(f"an included one: {d['errors']}")
    return bad


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("adzuki")
    ap.add_argument("plugin")
    ap.add_argument("ledgers", nargs="*", type=Path)
    ap.add_argument("--sample", type=int, help="only so many of the ledgers in each folder, spread over it")
    ap.add_argument("--show", type=int, default=10)
    a = ap.parse_args()
    adzuki = str(Path(a.adzuki).resolve())
    bad = failures(adzuki, a.plugin)
    refused: list[str] = []
    runs = exported = 0
    all_ = ledgers(a.ledgers, a.sample)
    with ProcessPoolExecutor(max(2, (os.cpu_count() or 4) - 2)) as pool:
        for n, x, b, r in pool.map(one, [(adzuki, a.plugin, p) for p in all_], chunksize=4):
            runs, exported = runs + n, exported + x
            bad += b
            refused += r
    for r in refused[: a.show]:
        print("refused:", r)
    for b in bad[: a.show]:
        print("DIFFERS:", b)
    print(f"{len(all_)} ledgers, {runs} runs, {exported} exported, {len(refused)} refused, {len(bad)} differ")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
