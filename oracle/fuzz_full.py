"""Random differential testing of the whole load against Python Beancount.

Usage: uv run fuzz_full.py ADZUKI_BIN [--cases N] [--seed S] [--keep DIR] [--save DIR]

--keep keeps the cases that differ; --save writes every case Beancount defines (for other checks to read, as
report_diff.py does).

Extends fuzz_book's ledgers with what runs after booking: pad (on parents
too), passing and failing balance assertions (with `~` tolerances, on
parents), close and later use, duplicate open, close, commodity and
balance, notes, documents (declared, and found under a `documents`
directory written next to the ledger), currency constraints, prices, and
`check_commodity` with and without a configuration. Compared at the `full`
stage.
"""

from __future__ import annotations

import argparse
import json
import random
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

import fuzz_book
from compare import compare
from diff_corpus import python_dump

R = fuzz_book.R
ACCOUNTS = ["Assets:Cash", "Assets:Broker", "Assets:Other", "Expenses:Fees", "Income:PnL"]
SUBS = ["Assets:Cash:Wallet", "Assets:Cash:Bank"]
CURS = ["USD", "EUR", "HOOL", "AAPL", "GBP"]


class FullGen(fuzz_book.Gen):
    def __init__(self) -> None:
        super().__init__()
        self.docs: list[str] = []  # files to create under docs/

    def header(self) -> None:
        super().header()
        extra = [f"2023-12-01 open {a}" for a in SUBS]
        if R.random() < 0.3:
            extra.append(f"2023-12-01 open Assets:Limited {R.choice(['USD', 'USD,EUR', 'EUR'])}")
        if R.random() < 0.15:
            extra.append(f"2023-12-02 open {R.choice(ACCOUNTS + SUBS)}")  # duplicate
        for c in CURS:
            if R.random() < 0.6:
                extra.append(f"2023-11-01 commodity {c}")
        if R.random() < 0.1:
            extra.append("2023-11-02 commodity USD")
        r = R.random()
        if r < 0.3:
            extra.insert(0, 'plugin "beancount.plugins.check_commodity"')
        elif r < 0.4:
            cfg = R.choice(["{'Assets:.*': 'HOOL|AAPL'}", "{'Income:.*': '.*'}", "'x'", "{'(': 'USD'}", "{}",
                            "{'Assets:.*': 1}"])
            extra.insert(0, f'plugin "beancount.plugins.check_commodity" "{cfg}"')
        if R.random() < 0.05:
            extra.insert(0, 'option "plugin_processing_mode" "raw"')
        if R.random() < 0.25:
            extra.insert(0, 'option "documents" "docs"')
            for _ in range(R.randint(1, 4)):
                acct = R.choice(["Assets/Cash", "Assets/Broker", "Assets/Cash/Wallet", "Assets/Nope", "Expenses/Fees"])
                name = R.choice(["2024-01-03.stmt.pdf", "2024-02-30.bad.pdf", "notes.txt", "2024-01-05-x.csv"])
                self.docs.append(f"{acct}/{name}")
        self.lines += extra

    def balance(self) -> None:
        acct = R.choice(ACCOUNTS + SUBS + ["Assets:Limited", "Assets:Unknown"])
        cur = R.choice(["USD", "USD", "EUR", "HOOL"])
        n = R.choice(["0", "0.00", "10", "-25", "100.00", "1.005", "-10.50", "3"])
        tol = R.choice(["", "", "", " ~ 0.01", " ~ 5"])
        self.lines += [f"{self.date()} balance {acct}  {n}{tol} {cur}", ""]
        if R.random() < 0.08:
            self.lines += [f"{self.day.isoformat()} balance {acct}  {R.choice([n, '7'])} {cur}", ""]

    def pad(self) -> None:
        acct = R.choice(["Assets:Cash", "Assets:Cash", "Assets:Cash:Wallet", "Assets:Other", "Assets:Broker"])
        src = R.choice(["Income:PnL", "Expenses:Fees", "Assets:Other"])
        self.lines += [f"{self.date()} pad {acct} {src}", ""]
        if R.random() < 0.8:
            self.balance_on(acct)

    def balance_on(self, acct: str) -> None:
        cur = R.choice(["USD", "USD", "EUR"])
        n = R.choice(["0", "100", "-12.50", "1.005", "20"])
        if acct == "Assets:Broker" and R.random() < 0.5:
            cur = "HOOL"
        self.lines += [f"{self.date()} balance {R.choice([acct, acct, 'Assets:Cash'])}  {n} {cur}", ""]

    def misc(self) -> None:
        r = R.random()
        acct = R.choice(ACCOUNTS + SUBS)
        if r < 0.25:
            self.lines += [f"{self.date()} close {acct}", ""]
        elif r < 0.4:
            self.lines += [f'{self.date()} note {acct} "hello"', ""]
        elif r < 0.55:
            f = R.choice(["/nonexistent/x.pdf", "docs/Assets/Cash/2024-01-03.stmt.pdf", "case.bean"])
            self.lines += [f'{self.date()} document {acct} "{f}"', ""]
        elif r < 0.75:
            self.lines += [f"{self.date()} price {R.choice(CURS)} {R.choice(['1.5', '0', '20'])} {R.choice(['USD', 'EUR', 'JPY'])}", ""]
        elif r < 0.85:
            self.lines += [f'{self.date()} * "lim"', f"  Assets:Limited  {R.choice(['5 USD', '5 EUR', '5 GBP'])}", "  Expenses:Fees", ""]
        else:
            self.lines += [f'{self.date()} * "sub"', f"  {R.choice(SUBS)}  {R.choice(['10 USD', '-2.50 USD', '3 EUR'])}",
                           f"  {R.choice(['Income:PnL', 'Assets:Cash'])}", ""]

    def ledger(self) -> str:
        self.header()
        for _ in range(R.randint(3, 18)):
            r = R.random()
            if r < 0.25:
                self.buy()
            elif r < 0.4:
                self.sell()
            elif r < 0.55:
                self.plain()
            elif r < 0.7:
                self.balance()
            elif r < 0.82:
                self.pad()
            else:
                self.misc()
        return "\n".join(self.lines) + "\n"


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("adzuki", type=Path)
    ap.add_argument("--cases", type=int, default=500)
    ap.add_argument("--seed", type=int, default=None)
    ap.add_argument("--keep", type=Path)
    ap.add_argument("--save", type=Path, help="write every defined case here")
    a = ap.parse_args()
    seed = a.seed if a.seed is not None else random.randrange(1 << 30)
    R.seed(seed)
    keep = a.keep or Path(tempfile.mkdtemp(prefix="adzuki-fuzz-full-"))
    keep.mkdir(parents=True, exist_ok=True)
    fails = undefined = 0
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp) / "case"
        exp, act = Path(tmp) / "exp.json", Path(tmp) / "act.json"
        for n in range(a.cases):
            shutil.rmtree(work, ignore_errors=True)
            work.mkdir()
            gen = FullGen()
            text = gen.ledger()
            src = work / "case.bean"
            src.write_text(text)
            for d in gen.docs:
                (work / "docs" / d).parent.mkdir(parents=True, exist_ok=True)
                (work / "docs" / d).write_text("")
            if python_dump(src, "full", exp) is not None:
                undefined += 1
                continue
            if a.save:
                shutil.copytree(work, a.save / f"full-{seed}-{n}", dirs_exist_ok=True)
            act.unlink(missing_ok=True)  # dump never replaces a file
            r = subprocess.run([str(a.adzuki), "dump", str(src), "--stage", "full", "-o", str(act)],
                               capture_output=True, text=True)
            out = [f"adzuki failed: {r.stderr.strip()[:500]}"] if r.returncode else compare(
                json.loads(exp.read_text()), json.loads(act.read_text()))
            if out:
                fails += 1
                case = keep / f"full-{seed}-{n}"
                shutil.rmtree(case, ignore_errors=True)
                shutil.copytree(work, case)
                print(f"DIFF {case}/case.bean")
                for line in out[:5]:
                    print(f"  {line}")
    print(f"seed {seed}: {a.cases - fails - undefined} match, {fails} differ, {undefined} undefined; cases in {keep}")
    return 1 if fails else 0


if __name__ == "__main__":
    sys.exit(main())
