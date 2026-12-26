"""Compare `adzuki doctor region` with `bean-doctor region`: which transactions a region of lines holds, each
account's total over them (in units, and with --cost at cost), and the net income. Python prints totals at the
currency's usual precision, adzuki exactly; adzuki's are rounded to the decimals Python printed before comparing.

Usage: uv run doctor_region.py ADZUKI_BIN LEDGER [--cases N] [--seed S]
"""

import argparse
import random
import re
import subprocess
from decimal import Decimal

AMOUNT = re.compile(r"(-?[\d,]*\.?\d+)\s+([A-Z][A-Z0-9'._-]*)")


def amounts(text: str) -> list[tuple[Decimal, str]]:
    return sorted((Decimal(n.replace(",", "")), c) for n, c in AMOUNT.findall(text))


def python(ledger: str, region: str, cost: bool):
    args = ["uv", "run", "bean-doctor", "region", ledger, region] + (["--conversion", "cost"] if cost else [])
    out = subprocess.run(args, capture_output=True, text=True).stdout
    lines = [int(m) for m in re.findall(r"^.*:(\d+): $", out, re.M)]
    totals: dict[str, list] = {}
    path: list[str] = []
    current = None
    for line in out.split("\n"):
        m = re.match(r"^([|` ]*)(?:[|`]-- )(\S+)(.*)$", line)
        if m:
            depth = len(m.group(1)) // 4
            path = path[:depth] + [m.group(2)]
            current = ":".join(path)
            rest = m.group(3)
        elif current and re.match(r"^[| ]*\s+-?[\d,.]+\s+\S+\s*$", line):
            rest = line  # another position of the same account
        else:
            continue
        found = amounts(rest)
        if found:
            totals.setdefault(current, []).extend(found)
    m = re.search(r"^Net Income: \((.*)\)$", out, re.M)
    net = amounts(m.group(1)) if m else []
    return lines, {k: sorted(v) for k, v in totals.items()}, net


def adzuki(binary: str, ledger: str, region: str, cost: bool):
    args = [binary, "doctor", "region", ledger, region] + (["--cost"] if cost else [])
    out = subprocess.run(args, capture_output=True, text=True).stdout
    lines = [int(m) for m in re.findall(r"^.*:(\d+)$", out, re.M)]
    totals = {}
    net = []
    for line in out.split("\n"):
        m = re.match(r"^(\S+:\S+)\s{2,}(.*)$", line)
        if m and not re.match(r"^\s", line):
            totals[m.group(1)] = amounts(m.group(2))
        m = re.match(r"^Net income  (.*)$", line)
        if m:
            net = amounts(m.group(1))
    return lines, {k: v for k, v in totals.items() if v}, net


def rounded_like(ad: list, py: list) -> list:
    """`ad`'s numbers at the exponents of `py`'s, when the two pair up by currency."""
    if len(ad) != len(py) or [c for _, c in ad] != [c for _, c in py]:
        return ad
    return [(n.quantize(p), c) for (n, c), (p, _) in zip(ad, py)]


def same(p, q) -> bool:
    lines, totals, net = q
    totals = {k: rounded_like(v, p[1].get(k, [])) for k, v in totals.items()}
    return p == (lines, totals, rounded_like(net, p[2]))


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("adzuki")
    ap.add_argument("ledger")
    ap.add_argument("--cases", type=int, default=20)
    ap.add_argument("--seed", type=int, default=3)
    a = ap.parse_args()
    n = len(open(a.ledger).read().split("\n"))
    random.seed(a.seed)
    bad = 0
    for _ in range(a.cases):
        start = random.randint(1, n)
        region = f"{start}:{start + random.randint(0, 400)}"
        cost = random.random() < 0.5
        p, q = python(a.ledger, region, cost), adzuki(a.adzuki, a.ledger, region, cost)
        if not same(p, q):
            bad += 1
            print("DIFF", region, "cost" if cost else "units", "\n py", p, "\n ad", q)
    print(a.cases, "regions,", bad, "differ")


if __name__ == "__main__":
    main()
