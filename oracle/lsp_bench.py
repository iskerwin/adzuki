"""Completion answers under 20 ms (docs/editor.md, M3b): on a generated fictional ledger of 100,000 entries, or on
a ledger named on the command line (read only; only the milliseconds are printed).

The server opens the ledger; then each request is timed from sending it to its answer: accounts, payees,
currencies, tags and links, at the end of the file.

    uv run lsp_bench.py BINARY [--ledger PATH] [--entries 100000] [--limit-ms 20]
"""

from __future__ import annotations

import argparse
import random
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from urllib.parse import quote

from lsp_diff import frame, read


def generate(path: Path, entries: int) -> None:
    rng = random.Random(1)
    roots = {"Assets": ["Bank", "Cash", "Broker"], "Expenses": ["Food", "Transport", "Home", "Health", "Fun"],
             "Income": ["Salary", "Interest"], "Liabilities": ["Card"]}
    accounts = [f"{r}:{s}:Sub{i}" for r, subs in roots.items() for s in subs for i in range(20)]
    payees = [f"Shop {i}" for i in range(3000)]
    tags = [f"tag{i}" for i in range(200)]
    lines = ['option "operating_currency" "CNY"', "2000-01-01 commodity CNY", "2000-01-01 commodity KITE"]
    lines += [f"2000-01-01 open {a}" for a in accounts]
    for n in range(entries - len(lines)):
        day = 730120 + n * 9000 // entries  # about 25 years from 2000
        d = time.strftime("%Y-%m-%d", time.gmtime((day - 719163) * 86400))
        a, b = rng.sample(accounts, 2)
        tag = f" #{rng.choice(tags)}" if rng.random() < 0.1 else ""
        link = f" ^inv-{n}" if rng.random() < 0.02 else ""
        lines.append(f'{d} * "{rng.choice(payees)}" "Item {n}"{tag}{link}\n  {a}  {rng.randint(1, 99999) / 100:.2f} CNY\n  {b}')
    path.write_text("\n".join(lines) + "\n")


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("binary")
    ap.add_argument("--ledger", type=Path)
    ap.add_argument("--entries", type=int, default=100_000)
    ap.add_argument("--rounds", type=int, default=20)
    ap.add_argument("--limit-ms", type=float, default=20.0)
    a = ap.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        ledger = a.ledger.resolve() if a.ledger else Path(tmp) / "generated.beancount"
        if not a.ledger:
            generate(ledger, a.entries)
        text = ledger.read_text()
        n_lines = text.count("\n")
        uri = "file://" + quote(str(ledger))
        p = subprocess.Popen([a.binary, "lsp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                             stderr=subprocess.DEVNULL)
        ids = iter(range(1, 1_000_000))

        def ask(method: str, params: dict) -> tuple[float, dict]:
            i = next(ids)
            p.stdin.write(frame({"jsonrpc": "2.0", "id": i, "method": method, "params": params}))
            p.stdin.flush()
            start = time.perf_counter()
            while True:
                m = read(p.stdout)
                if m.get("id") == i:
                    return (time.perf_counter() - start) * 1000, m

        def tell(method: str, params: dict) -> None:
            p.stdin.write(frame({"jsonrpc": "2.0", "method": method, "params": params}))
            p.stdin.flush()

        ask("initialize", {"capabilities": {"general": {"positionEncodings": ["utf-8"]}},
                           "initializationOptions": {"ledger": str(ledger)}})
        tell("initialized", {})
        # each context typed at the end of the file; the load it causes is answered before the request is timed
        typed = {"account": "  Ex:F", "payee": '2030-01-01 * "Sho', "currency": "  Assets:Cash  1 C",
                 "tag": '2030-01-01 * "x" #ta', "link": '2030-01-01 * "x" ^in'}
        if a.ledger:
            # names this script doesn't know: nothing typed yet, which offers the most
            typed = {"account": "  ", "payee": '2030-01-01 * "', "currency": "  Assets:Cash  1 ",
                     "tag": '2030-01-01 * "x" #', "link": '2030-01-01 * "x" ^'}
        times: dict[str, list[float]] = {k: [] for k in typed}
        tell("textDocument/didOpen", {"textDocument": {"uri": uri, "languageId": "beancount", "version": 1,
                                                       "text": text}})
        load_ms, _ = ask("textDocument/foldingRange", {"textDocument": {"uri": uri}})
        version = 1
        doc = text
        for kind, line in typed.items():
            # the line typed at the end of the file, and the pause after it (the load)
            version += 1
            end = {"line": n_lines, "character": 0}
            last = len(doc.split("\n")[-1].encode())
            tell("textDocument/didChange", {"textDocument": {"uri": uri, "version": version}, "contentChanges": [
                {"range": {"start": end, "end": {"line": n_lines, "character": last}}, "text": line}]})
            doc = text + line
            ask("textDocument/foldingRange", {"textDocument": {"uri": uri}})
            col = len(line.encode())
            for _ in range(a.rounds):
                # a keystroke (its last character deleted and typed again, as incremental changes), then the
                # completion it asks for, timed from the change
                version += 1
                start = time.perf_counter()
                before = {"line": n_lines, "character": col - 1}
                after = {"line": n_lines, "character": col}
                tell("textDocument/didChange", {"textDocument": {"uri": uri, "version": version}, "contentChanges": [
                    {"range": {"start": before, "end": after}, "text": ""},
                    {"range": {"start": before, "end": before}, "text": line[-1]}]})
                _, m = ask("textDocument/completion", {"textDocument": {"uri": uri},
                                                       "position": {"line": n_lines, "character": len(line.encode())}})
                ms = (time.perf_counter() - start) * 1000
                if not m["result"]["items"]:
                    if a.ledger:
                        break  # the ledger has none of these
                    print(f"{kind}: no items")
                    return 1
                times[kind].append(ms)
        ask("shutdown", {})
        tell("exit", {})
        p.wait(timeout=30)
    worst = 0.0
    for kind, ts in times.items():
        if not ts:
            print(f"{kind}: none in the ledger")
            continue
        worst = max(worst, max(ts))
        print(f"{kind}: median {statistics.median(ts):.1f} ms, max {max(ts):.1f} ms")
    print(f"{n_lines} lines; open and first answer {load_ms:.0f} ms; slowest completion {worst:.1f} ms "
          f"(limit {a.limit_ms:g})")
    return 0 if worst < a.limit_ms else 1


if __name__ == "__main__":
    sys.exit(main())
