"""Random differential testing of booking against Python Beancount.

Usage: uv run fuzz_book.py ADZUKI_BIN [--cases N] [--seed S] [--keep DIR]

Generates mostly valid ledgers that buy and sell lots of two commodities
and leave numbers out for interpolation: exact, ambiguous, partial and
impossible reductions, every booking method (HIFO ties included), cost and
price forms (missing totals, zero units, negative costs), several groups
per transaction, auto-postings across currency groups, and the tolerance
options. Compared at the `book` stage.
"""

from __future__ import annotations

import argparse
import datetime
import json
import random
import subprocess
import sys
import tempfile
from pathlib import Path

from compare import compare
from diff_corpus import python_dump

R = random.Random()
METHODS = ["STRICT", "STRICT_WITH_SIZE", "FIFO", "LIFO", "HIFO", "HIFO", "NONE", "AVERAGE"]


def num(*choices: str) -> str:
    return R.choice(choices)


class Gen:
    def __init__(self) -> None:
        self.day = datetime.date(2024, 1, 1)
        self.lots: list[tuple[str, str, str, str | None, str]] = []  # number, cost, date, label, commodity
        self.lines: list[str] = []

    def date(self) -> str:
        if R.random() < 0.7:
            self.day += datetime.timedelta(days=R.randint(0, 3))
        return self.day.isoformat()

    def header(self) -> None:
        opts = []
        if R.random() < 0.4:
            opts.append(f'option "booking_method" "{R.choice(METHODS)}"')
        if R.random() < 0.3:
            opts.append(f'option "inferred_tolerance_default" "{R.choice(["*:0.01", "USD:0.005", "*:0.5", "HOOL:0.1", "*:0.000001"])}"')
        if R.random() < 0.3:
            opts.append('option "infer_tolerance_from_cost" "TRUE"')
        if R.random() < 0.2:
            opts.append('option "use_precise_interpolation" "TRUE"')
        if R.random() < 0.2:
            opts.append(f'option "tolerance_multiplier" "{R.choice(["0.6", "1", "0.25"])}"')
        self.lines += opts
        method = R.choice(['', '', f'"{R.choice(METHODS)}"'])
        self.lines += [
            f"2023-12-01 open Assets:Broker {method}",
            f"2023-12-01 open Assets:Other {R.choice(['', '\"FIFO\"', '\"STRICT\"'])}",
            "2023-12-01 open Assets:Cash",
            "2023-12-01 open Income:PnL",
            "2023-12-01 open Expenses:Fees",
            "",
        ]

    def cost_buy(self, units: str, com: str) -> tuple[str, str]:
        c = num("10", "10.00", "10.0", "12.5", "9.999", "100", "0.333", "7", "0", "-5")
        cur = R.choice(["USD", "USD", "EUR"])
        dt = R.choice(["", "", f", {self.day.isoformat()}", ", 2023-06-01"])
        label = R.choice(["", "", "", ', "lotA"', ', "lotB"'])
        form = R.random()
        if form < 0.5:
            spec = f"{{{c} {cur}{dt}{label}}}"
        elif form < 0.65:
            spec = f"{{{{{num('100', '125.50', '33.33')} {cur}{dt}}}}}"
        elif form < 0.75:
            spec = f"{{{c} # {num('1', '2.50')} {cur}}}"
        elif form < 0.8:
            spec = f"{{{c} # {cur}}}"
        elif form < 0.84:
            spec = f"{{{cur}{dt}}}"
        elif form < 0.88:
            spec = f"{{{c}}}"
        elif form < 0.9:
            spec = "{}"
        else:
            spec = f"{{# {num('50', '10.00')} {cur}}}"
        if spec.startswith("{") and " " in spec:
            self.lots.append((units, c, dt.strip(", ") or self.day.isoformat(), label.strip(', "') or None, com))
        return spec, cur

    def buy(self) -> None:
        out = [f'{self.date()} * "buy"']
        cur = "USD"
        incomplete = False
        for _ in range(R.choice([1, 1, 1, 2, 3])):
            units = num("1", "2", "5", "10", "3.5", "0.25", "100", "0")
            com = R.choice(["HOOL", "HOOL", "AAPL"])
            spec, cur = self.cost_buy(units, com)
            acct = R.choice(["Assets:Broker", "Assets:Broker", "Assets:Other"])
            u = "" if R.random() < 0.08 else units
            # A missing price at cost always ends in a Python crash: keep it rare.
            price = R.choice(["", "", "", "", f" @ {num('11', '12.00')} {cur}"] * 4 + [f" @ {cur}"])
            out.append(f"  {acct}  {u} {com} {spec}{price}".replace("   ", "  "))
            # A number left out here: the cash leg mostly gives all of its own.
            incomplete |= not u or price == f" @ {cur}" or not any(ch.isdigit() for ch in spec.split(",")[0])
        r = R.random()
        if incomplete and R.random() < 0.85:
            r = 0.75
        if r < 0.5:
            out.append("  Assets:Cash")
        elif r < 0.7:
            out.append(f"  Assets:Cash  -{num('10', '100.00', '25', '1000')} {cur}")
            out.append("  Expenses:Fees")
        elif r < 0.85:
            out.append(f"  Assets:Cash  -{num('10', '100.00', '25')} {cur}")
        else:
            out.append(f"  Assets:Cash  {cur}")
        self.lines += out + [""]

    def reduction(self) -> str:
        if self.lots and R.random() < 0.8:
            n, c, dt, label, com = R.choice(self.lots)
            n = R.choice([n, n, "1", "2", "0.5", "50", n + "0"])
        else:
            n, c, dt, label, com = num("1", "2", "3"), "10", self.day.isoformat(), None, R.choice(["HOOL", "AAPL"])
        r = R.random()
        if r < 0.35:
            spec = "{}"
        elif r < 0.55:
            spec = f"{{{c} USD}}"
        elif r < 0.65:
            spec = f"{{{dt}}}"
        elif r < 0.72 and label:
            spec = f'{{"{label}"}}'
        elif r < 0.8:
            spec = f"{{{c} USD, {dt}}}"
        elif r < 0.85:
            spec = "{USD}"
        elif r < 0.9:
            spec = f"{{{{{num('20', '30.00')} USD}}}}"
        else:
            spec = f"{{{num('11', '99')} USD}}"
        price = R.choice(["", f" @ {num('15', '15.00', '8')} USD", f" @@ {num('30', '45.5')} USD"])
        acct = R.choice(["Assets:Broker", "Assets:Broker", "Assets:Other"])
        return f"  {acct}  -{n} {com} {spec}{price}"

    def sell(self) -> None:
        out = [f'{self.date()} * "sell"'] + [self.reduction() for _ in range(R.choice([1, 1, 1, 2]))]
        r = R.random()
        if r < 0.5:
            out += [f"  Assets:Cash  {num('20', '30.00', '15')} USD", "  Income:PnL"]
        elif r < 0.8:
            out += ["  Assets:Cash"]
        else:
            out += ["  Assets:Cash  USD", "  Income:PnL  -5 USD"]
        self.lines += out + [""]

    def plain(self) -> None:
        a = num("1.234", "10.5", "100", "0.01", "3", "-2.50", "1.005")
        r = R.random()
        if r < 0.4:
            out = [f"  Assets:Cash  {a} USD", "  Expenses:Fees"]
        elif r < 0.6:
            out = [f"  Assets:Cash  {a} EUR @ {num('1.1', '1.10', '0.9')} USD", "  Expenses:Fees"]
        elif r < 0.7:
            out = [f"  Assets:Cash  {a} EUR @@ {num('11', '11.00')} USD", f"  Expenses:Fees  -{num('11', '11.00', '11.001')} USD"]
        elif r < 0.8:
            out = [f"  Assets:Cash  {a} EUR @ USD", f"  Expenses:Fees  -{num('11', '11.00')} USD"]
        elif r < 0.9:
            # Two currency groups, one auto-posting filling both.
            out = [f"  Assets:Cash  {a} USD", f"  Assets:Cash  {num('5', '5.5')} EUR", "  Expenses:Fees"]
        else:
            out = [f"  Assets:Cash  {a}", f"  Expenses:Fees  -{a} USD"]
        if R.random() < 0.1:
            out.append("  Income:PnL")
        self.lines += [f'{self.date()} * "x"'] + out + [""]

    def ledger(self) -> str:
        self.header()
        for _ in range(R.randint(2, 14)):
            r = R.random()
            if r < 0.4:
                self.buy()
            elif r < 0.75:
                self.sell()
            else:
                self.plain()
        return "\n".join(self.lines) + "\n"


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("adzuki", type=Path)
    ap.add_argument("--cases", type=int, default=500)
    ap.add_argument("--seed", type=int, default=None)
    ap.add_argument("--keep", type=Path)
    a = ap.parse_args()
    seed = a.seed if a.seed is not None else random.randrange(1 << 30)
    R.seed(seed)
    keep = a.keep or Path(tempfile.mkdtemp(prefix="adzuki-fuzz-book-"))
    keep.mkdir(parents=True, exist_ok=True)
    fails = undefined = 0
    with tempfile.TemporaryDirectory() as tmp:
        src, exp, act = Path(tmp) / "case.bean", Path(tmp) / "exp.json", Path(tmp) / "act.json"
        for n in range(a.cases):
            src.write_text(Gen().ledger())
            if python_dump(src, "book", exp) is not None:
                undefined += 1
                continue
            act.unlink(missing_ok=True)  # dump never replaces a file
            r = subprocess.run([str(a.adzuki), "dump", str(src), "--stage", "book", "-o", str(act)],
                               capture_output=True, text=True)
            out = [f"adzuki failed: {r.stderr.strip()[:500]}"] if r.returncode else compare(
                json.loads(exp.read_text()), json.loads(act.read_text()))
            if out:
                fails += 1
                case = keep / f"book-{seed}-{n}.bean"
                case.write_text(src.read_text())
                print(f"DIFF {case}")
                for line in out[:4]:
                    print(f"  {line}")
    print(f"seed {seed}: {a.cases - fails - undefined} match, {fails} differ, {undefined} undefined; cases in {keep}")
    return 1 if fails else 0


if __name__ == "__main__":
    sys.exit(main())
