"""`adzuki reconcile`'s ledger side is the balance Beancount 3.2.3 checks an assertion against (docs/import.md, M6c).

For each ledger, accounts under Assets and Liabilities and days are picked: each day a posting to the account is
dated (so an entry falls on the statement's last day), the day before one, and the day after one. For each pair and
currency the account has held, `adzuki reconcile LEDGER ACCOUNT --date DAY --balance "0 CUR"` prints the ledger's
balance at the end of DAY and the assertion it suggests. Then, on a copy of the ledger:

- the suggested assertion, made with the ledger's number, must pass Beancount's check (an entry on DAY is in the
  balance, one the day after isn't, subaccounts included);
- the same assertion one unit off must fail it.

    uv run reconcile_diff.py BINARY LEDGER... [--pairs N]
"""

from __future__ import annotations

import random
import re
import subprocess
import sys
import tempfile
from collections import defaultdict
from datetime import timedelta
from decimal import Decimal
from pathlib import Path


def candidates(path: str, rng: random.Random, pairs: int) -> list[tuple[str, str, str]]:
    """(account, day, currency) triples to reconcile: the account open on the day after DAY, never closed by then."""
    from beancount import loader
    from beancount.core import data

    entries, _, _ = loader.load_file(path)
    opened, closed = {}, {}
    days: dict[str, set] = defaultdict(set)
    currencies: dict[str, set] = defaultdict(set)
    for e in entries:
        if isinstance(e, data.Open):
            opened[e.account] = e.date
        elif isinstance(e, data.Close):
            closed[e.account] = e.date
        elif isinstance(e, data.Transaction):
            for p in e.postings:
                if p.account.split(":")[0] in ("Assets", "Liabilities") and p.units is not None:
                    days[p.account].add(e.date)
                    currencies[p.account].add(p.units.currency)
    out = []
    for account in sorted(days):
        for d in sorted(days[account]):
            for day in (d, d - timedelta(days=1), d + timedelta(days=1)):
                after = day + timedelta(days=1)
                if after <= opened.get(account, after) or (account in closed and after >= closed[account]):
                    continue
                for c in sorted(currencies[account]):
                    out.append((account, day.isoformat(), c))
    rng.shuffle(out)
    return out[:pairs]


def check(path: str, extra: str) -> list[str]:
    from beancount import loader

    text = Path(path).read_text() + "\n" + extra
    with tempfile.NamedTemporaryFile("w", suffix=".beancount", dir=Path(path).parent, delete=False) as f:
        f.write(text)
        name = f.name
    try:
        _, errors, _ = loader.load_file(name)
    finally:
        Path(name).unlink()
    return [e.message for e in errors if "Balance failed" in e.message]


def one(binary: str, path: str, account: str, day: str, currency: str) -> list[str]:
    run = subprocess.run(
        [binary, "reconcile", "-e", path, account, "--date", day, "--balance", f"0 {currency}"],
        capture_output=True,
        text=True,
    )
    ledger = re.search(r"^  ledger\s+(\S+) ", run.stdout, re.M)
    if run.returncode == 2 or ledger is None:
        return [f"{path} {account} {day}: no answer\n{run.stdout}{run.stderr}"]
    number = Decimal(ledger.group(1))
    problems = []
    before = check(path, "")
    after = (__import__("datetime").date.fromisoformat(day) + timedelta(days=1)).isoformat()
    good = f"{after} balance {account} {number} {currency}\n"
    if len(check(path, good)) != len(before):
        problems.append(f"{path} {account} {day}: Beancount fails the assertion with the ledger's number\n{good}")
    off = f"{after} balance {account} {number + 1} {currency}\n"
    if len(check(path, off)) == len(before):
        problems.append(f"{path} {account} {day}: Beancount passes the assertion one unit off\n{off}")
    # the suggested assertion with the statement's number agrees with ours when that number is the ledger's
    run = subprocess.run(
        [binary, "reconcile", "-e", path, account, "--date", day, "--balance", f"{number} {currency}"],
        capture_output=True,
        text=True,
    )
    if run.returncode != 0 or "agrees" not in run.stdout:
        problems.append(f"{path} {account} {day}: the ledger's own number doesn't agree\n{run.stdout}")
    return problems


def main() -> int:
    args = sys.argv[1:]
    pairs = 200
    if "--pairs" in args:
        k = args.index("--pairs")
        pairs = int(args[k + 1])
        del args[k : k + 2]
    binary, ledgers = str(Path(args[0]).resolve()), args[1:]
    rng = random.Random(1)
    problems, checked = [], 0
    for path in ledgers:
        for account, day, currency in candidates(path, rng, pairs):
            problems += one(binary, path, account, day, currency)
            checked += 1
    for p in problems[:5]:
        print(p)
    print(f"{checked} balances checked on {len(ledgers)} ledgers, {len(problems)} differ")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
