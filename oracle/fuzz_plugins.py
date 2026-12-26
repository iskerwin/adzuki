"""Random differential testing of Beancount's plugins against Python.

Usage: uv run fuzz_plugins.py ADZUKI_BIN [--cases N] [--seed S] [--keep DIR] [--save DIR]

--keep keeps the cases that differ; --save writes every case Beancount defines (for other checks to read, as
report_diff.py does).

fuzz_full's ledgers with one to four of Beancount's plugins (with and
without configurations, right and wrong), plus what each plugin looks at:
`closing:` postings, commodity attributes, `NONE` booking with reductions,
priced conversions, duplicate entries and prices, sales with gains, postings
on parent accounts, closes of accounts with balances.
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

import fuzz_full
from compare import compare
from diff_corpus import python_dump

R = fuzz_full.R
PLUGINS = {
    "auto": [None],
    "auto_accounts": [None, None, "x"],
    "check_average_cost": [None, "0.05", "0.5", "1", "'x'"],
    "check_closing": [None],
    "check_commodity": [None, "{'Assets:.*': 'HOOL'}"],
    "check_drained": [None],
    "close_tree": [None],
    "coherent_cost": [None],
    "commodity_attr": ["{'name': None}", "{'kind': ['stock', 'cash']}", "{'name': None, 'kind': ('cash',)}", "[]", None],
    "currency_accounts": ["", "Equity:Trading", "bad", None],
    "implicit_prices": [None],
    "leafonly": [None],
    "noduplicates": [None],
    "nounused": [None],
    "onecommodity": [None, "Assets:.*", "Assets:Cash"],
    "pedantic": [None],
    "sellgains": [None],
    "unique_prices": [None],
}


class PluginGen(fuzz_full.FullGen):
    def header(self) -> None:
        super().header()
        plugins = []
        chosen = R.sample(sorted(PLUGINS), R.randint(1, 4))
        for name in chosen:
            config = R.choice(PLUGINS[name])
            config = "" if config is None else f' "{config}"'
            plugins.append(f'plugin "beancount.plugins.{name}"{config}')
        self.lines[:0] = plugins
        for c in ["HOOL", "USD", "EUR"]:
            if R.random() < 0.4:
                attrs = R.choice(["", '\n  name: "x"', '\n  kind: "stock"', '\n  kind: "cash"\n  name: "y"'])
                self.lines.append(f"2023-11-03 commodity {c}{attrs}")
        if "check_average_cost" in chosen or R.random() < 0.3:
            self.lines.append('2023-12-01 open Assets:Avg "NONE"')
        if R.random() < 0.2:
            self.lines.append("2023-12-01 open Assets:Quiet\n  onecommodity: FALSE")

    def special(self) -> None:
        r = R.random()
        d = self.date()
        if r < 0.15:
            self.lines += [f'{d} * "close it"', f"  Assets:Cash  {R.choice(['-10', '5'])} USD",
                           f"    closing: {R.choice(['TRUE', 'FALSE', '1'])}", "  Income:PnL", ""]
        elif r < 0.3:
            n = R.choice(["2", "1", "3"])
            c = R.choice(["10", "11", "10.5", "20"])
            sold = R.choice(["10", "11", "15", "20"])
            self.lines += [f'{d} * "avg"', f"  Assets:Avg  {n} HOOL {{{c} USD}}", "  Assets:Cash", "",
                           f'{d} * "avg sell"', f"  Assets:Avg  -1 HOOL {{{sold} USD}}", "  Assets:Cash", ""]
        elif r < 0.45:
            self.lines += [f'{d} * "fx"', f"  Assets:Cash  {R.choice(['10', '-7.5'])} EUR @ {R.choice(['1.1', '1.25'])} USD",
                           f"  Assets:Other  {R.choice(['-11', '9.375', '-12'])} USD", ""]
        elif r < 0.55:
            line = [f'{d} * "dup"', "  Assets:Cash  1 USD", "  Income:PnL", ""]
            self.lines += line + line
        elif r < 0.65:
            self.lines += [f"{d} price HOOL {R.choice(['10', '10.0', '11'])} USD", f"{d} price HOOL {R.choice(['10', '12'])} USD", ""]
        elif r < 0.8:
            self.lines += [f'{d} * "sell"', f"  Assets:Broker  -1 HOOL {{{R.choice(['10', '12.5'])} USD}} @ {R.choice(['15', '20'])} USD",
                           f"  Assets:Cash  {R.choice(['15', '20', '14.99'])} USD", "  Income:PnL", ""]
        elif r < 0.85:
            self.lines += [f'{d} * "parent"', "  Assets:Cash  2 USD", "  Income:PnL", ""]
        elif r < 0.9:
            self.lines += [f'{d} * "no cost"', "  Assets:Other  1 HOOL", "  Assets:Cash  -1 HOOL", ""]
        else:
            self.lines += [f"{d} close {R.choice(['Assets:Cash', 'Assets', 'Assets:Broker', 'Assets:Other'])}", ""]

    def ledger(self) -> str:
        self.header()
        for _ in range(R.randint(3, 18)):
            r = R.random()
            if r < 0.15:
                self.buy()
            elif r < 0.25:
                self.sell()
            elif r < 0.35:
                self.plain()
            elif r < 0.45:
                self.balance()
            elif r < 0.52:
                self.pad()
            elif r < 0.6:
                self.misc()
            else:
                self.special()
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
    keep = a.keep or Path(tempfile.mkdtemp(prefix="adzuki-fuzz-plugins-"))
    keep.mkdir(parents=True, exist_ok=True)
    fails = undefined = 0
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp) / "case"
        exp, act = Path(tmp) / "exp.json", Path(tmp) / "act.json"
        for n in range(a.cases):
            shutil.rmtree(work, ignore_errors=True)
            work.mkdir()
            gen = PluginGen()
            src = work / "case.bean"
            src.write_text(gen.ledger())
            for d in gen.docs:
                (work / "docs" / d).parent.mkdir(parents=True, exist_ok=True)
                (work / "docs" / d).write_text("")
            if python_dump(src, "full", exp) is not None:
                undefined += 1
                continue
            if a.save:
                shutil.copytree(work, a.save / f"plugins-{seed}-{n}", dirs_exist_ok=True)
            act.unlink(missing_ok=True)  # dump never replaces a file
            r = subprocess.run([str(a.adzuki), "dump", str(src), "--stage", "full", "-o", str(act)],
                               capture_output=True, text=True)
            out = [f"adzuki failed: {r.stderr.strip()[:500]}"] if r.returncode else compare(
                json.loads(exp.read_text()), json.loads(act.read_text()))
            if out:
                fails += 1
                case = keep / f"plugins-{seed}-{n}"
                shutil.rmtree(case, ignore_errors=True)
                shutil.copytree(work, case)
                print(f"DIFF {case}/case.bean")
                for line in out[:5]:
                    print(f"  {line}")
    print(f"seed {seed}: {a.cases - fails - undefined} match, {fails} differ, {undefined} undefined; cases in {keep}")
    return 1 if fails else 0


if __name__ == "__main__":
    sys.exit(main())
