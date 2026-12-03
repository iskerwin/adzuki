"""Random differential testing of the parser against Python Beancount.

Usage: uv run fuzz_parse.py ADZUKI_BIN [--cases N] [--seed S] [--keep DIR] [--save DIR]

Generates ledgers from every construct of the grammar, then damages them in
ways that make error recovery matter: errors a few tokens apart, errors right
after a newline, invalid tokens on indented lines, truncation at end of file.
Failing cases are written to --keep (default: a temp dir that is printed); --save writes every case Beancount
defines (for other checks to read, as the grammar's).
"""

from __future__ import annotations

import argparse
import json
import random
import subprocess
import sys
import tempfile
from pathlib import Path

from compare import compare
from diff_corpus import divides_by_zero, python_dump

R = random.Random()

ACCOUNTS = ["Assets:Cash", "Assets:Bank:Checking", "Expenses:Food", "Income:Salary", "Equity:Opening",
            "Liabilities:Card", "Assets:中国", "Assets:Bank:中国", "Foo:Bar", "Assets:2024", "Assets:A-B"]
CURRENCIES = ["USD", "CNY", "EUR", "HOOL", "A", "X", "VT.B", "A_B"]
STRINGS = ['"x"', '"Cafe"', '""', '"a"', '"é"', '"中"', '"multi\nline"', '"esc \\" q"', '"\\n"']
TAGS = ["#t", "#trip-2024", "#a", "^link", "^l-1"]
KEYS = ["key", "kk", "mm", "note-x", "a_b"]
BAD = ["Hello", "2024-13-01", "1,2", "@x", "a:", "Assets:invalid", "~~", "$", "&&", "2024-02-30", "0/0x"]


def date() -> str:
    return R.choice(["2024-01-01", "2024-01-02", "2024/01/03", "2023-12-31", "2024-01-01", "2024-02-29"])


def number() -> str:
    n = R.choice(["1", "10", "-5", "0", "1.50", "1,234.56", "100.00", "3", "-0.0", "2.5", ".5"])
    r = R.random()
    if r < 0.08:
        return f"{n} + 2"
    if r < 0.14:
        return f"({n} * 3) / 4"
    if r < 0.18:
        return f"-{n}"
    if r < 0.2:
        return f"+{n}"
    if r < 0.22:
        return f"{n} - 1 * 2"
    return n


def amount(maybe: bool = False) -> str:
    if maybe:
        return R.choice([f"{number()} {R.choice(CURRENCIES)}", number(), R.choice(CURRENCIES), ""])
    return f"{number()} {R.choice(CURRENCIES)}"


def cost() -> str:
    comps = R.choice([
        [], [amount()], [f"{number()} # {number()} {R.choice(CURRENCIES)}"], [f"# {number()} USD"],
        [amount(), date()], [amount(), '"lot"'], ["*"], [amount(), "*", "*"], [date(), date()],
        ['"a"', '"b"'], [amount(), amount()], [R.choice(CURRENCIES)], [number()],
    ])
    R.shuffle(comps)
    inner = ", ".join(comps)
    return R.choice([f"{{{inner}}}", f"{{{{{inner}}}}}"])


def meta_value() -> str:
    return R.choice([R.choice(STRINGS), R.choice(ACCOUNTS), date(), R.choice(CURRENCIES), "#tag", "TRUE",
                     "FALSE", "NULL", number(), amount(), ""])


def posting() -> list[str]:
    flag = R.choice(["", "", "! ", "* ", "# ", "P ", "? "])
    parts = [f"  {flag}{R.choice(ACCOUNTS)}"]
    if R.random() < 0.85:
        parts.append(amount(maybe=True))
        if R.random() < 0.3:
            parts.append(cost())
        if R.random() < 0.3:
            parts.append(R.choice(["@", "@@"]) + " " + amount(maybe=True))
    lines = [" ".join(p for p in parts if p)]
    for _ in range(R.choice([0, 0, 1, 2])):
        k = R.choice(KEYS)
        v = meta_value()
        lines.append(f"    {k}: {v}")
        if R.random() < 0.3:
            lines.append(f"    {k}: {R.choice([v, meta_value()])}")
    return lines


def transaction() -> list[str]:
    flag = R.choice(["*", "!", "txn", "#", "P", "&", "?", "%", "*"])
    strings = " ".join(R.choice(STRINGS) for _ in range(R.choice([0, 1, 2, 2, 3])))
    if R.random() < 0.05:
        strings += " | " + R.choice(STRINGS)
    tags = " ".join(R.choice(TAGS) for _ in range(R.choice([0, 0, 1, 2])))
    out = [" ".join(p for p in [date(), flag, strings, tags] if p)]
    for _ in range(R.choice([0, 1, 1, 2])):
        k = R.choice(KEYS)
        v = meta_value()
        out.append(f"  {k}: {v}")
        if R.random() < 0.25:
            out.append(f"  {k}: {R.choice([v, meta_value()])}")
    if R.random() < 0.15:
        out.append("  " + " ".join(R.choice(TAGS) for _ in range(2)))
    for _ in range(R.choice([0, 1, 2, 2, 3])):
        out.extend(posting())
    if R.random() < 0.08:
        out.append("  #late-tag")
    return out


def kv_lines() -> list[str]:
    return [f"  {R.choice(KEYS)}: {meta_value()}" for _ in range(R.choice([0, 0, 1, 2]))]


def directive() -> list[str]:
    d, acc = date(), R.choice(ACCOUNTS)
    kind = R.randrange(22)
    if kind < 6:
        return transaction()
    simple = {
        6: f"{d} open {acc} {', '.join(R.sample(CURRENCIES, R.choice([0, 1, 2])))} {R.choice(['', '', '\"FIFO\"', '\"STRICT\"', '\"BOGUS\"', '\"\"'])}",
        7: f"{d} close {acc}",
        8: f"{d} commodity {R.choice(CURRENCIES)}",
        9: f"{d} pad {acc} {R.choice(ACCOUNTS)}",
        10: f"{d} balance {acc} {amount() if R.random() < 0.7 else number() + ' ~ ' + amount()}",
        11: f"{d} price {R.choice(CURRENCIES)} {amount()}",
        12: f"{d} event {R.choice(STRINGS)} {R.choice(STRINGS)}",
        13: f"{d} query \"q\" \"SELECT 1\"",
        14: f"{d} note {acc} {R.choice(STRINGS)} {R.choice(['', '#t', '^l #t'])}",
        15: f"{d} document {acc} {R.choice(['\"doc.pdf\"', '\"/abs/x.pdf\"', '\"../up.pdf\"'])} {R.choice(['', '#t'])}",
        16: f"{d} custom \"budget\" {' '.join(R.choice([R.choice(STRINGS), date(), 'TRUE', amount(), number(), acc]) for _ in range(R.choice([0, 1, 3])))}",
    }
    if kind in simple:
        return [simple[kind]] + kv_lines()
    return [R.choice([
        f"pushtag {R.choice(TAGS[:3])}", f"poptag {R.choice(TAGS[:3])}",
        f"pushmeta {R.choice(KEYS)}: {meta_value()}", f"popmeta {R.choice(KEYS)}:",
        f'option "{R.choice(["title", "operating_currency", "name_assets", "booking_method", "bogus", "plugin", "long_string_maxlines", "inferred_tolerance_multiplier", "tolerance_multiplier", "display_precision", "infer_tolerance_from_cost", "allow_pipe_separator", "render_commas", "account_rounding", "plugin_processing_mode"])}" "{R.choice(["USD", "Activa", "x", "FIFO", "TRUE", "0.6", "USD:0.01", "abc", "raw", "Rounding", "1"])}"',
        f'plugin "beancount.plugins.auto" {R.choice(["", "\"cfg\""])}',
        f'include "{R.choice(["missing.bean", "*.nothing"])}"',
        "; a comment", "* Org heading", "", "  ", "  ; indented comment",
    ])]


def damage(lines: list[str]) -> list[str]:
    out = list(lines)
    for _ in range(R.choice([0, 1, 1, 2, 3])):
        if not out:
            break
        i = R.randrange(len(out))
        r = R.random()
        if r < 0.2:
            toks = out[i].split(" ")
            if len(toks) > 1:
                del toks[R.randrange(len(toks))]
                out[i] = " ".join(toks)
        elif r < 0.4:
            toks = out[i].split(" ")
            toks.insert(R.randrange(len(toks) + 1), R.choice(BAD + ["USD", "1", "{", "}", "@", ",", "#", "*"]))
            out[i] = " ".join(toks)
        elif r < 0.5:
            out.insert(i, "  " + R.choice(BAD))
        elif r < 0.6:
            out.insert(i, R.choice(BAD))
        elif r < 0.7:
            out[i] = "  " + out[i]
        elif r < 0.8:
            out[i] = out[i].lstrip()
        elif r < 0.9:
            out.insert(i, out[i])
        else:
            # A cluster: three short errors on consecutive lines.
            out[i:i] = [R.choice(BAD), "  " + R.choice(BAD), R.choice(["", "1", "USD"])]
    return out


def ledger() -> str:
    lines: list[str] = []
    for _ in range(R.randint(1, 12)):
        block = directive()
        lines.extend(damage(block) if R.random() < 0.5 else block)
    text = "\n".join(lines) + R.choice(["\n", "\n", "", "\n\n"])
    if R.random() < 0.15:
        cut = R.randrange(len(text) + 1)
        text = text[:cut]
    return text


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
    keep = a.keep or Path(tempfile.mkdtemp(prefix="adzuki-fuzz-"))
    keep.mkdir(parents=True, exist_ok=True)
    fails = undefined = 0
    with tempfile.TemporaryDirectory() as tmp:
        src, exp, act = Path(tmp) / "case.bean", Path(tmp) / "exp.json", Path(tmp) / "act.json"
        for n in range(a.cases):
            src.write_text(ledger())
            if python_dump(src, "parse", exp) is not None:
                undefined += 1
                continue
            if a.save:
                a.save.mkdir(parents=True, exist_ok=True)
                (a.save / f"case-{seed}-{n}.bean").write_text(src.read_text())
            act.unlink(missing_ok=True)  # dump never replaces a file
            r = subprocess.run([str(a.adzuki), "dump", str(src), "--stage", "parse", "-o", str(act)], capture_output=True, text=True)
            actual = None if r.returncode else json.loads(act.read_text())
            out = [f"adzuki failed: {r.stderr.strip()[:500]}"] if actual is None else compare(
                json.loads(exp.read_text()), actual)
            if out and actual is not None and divides_by_zero(actual):
                undefined += 1
                continue
            if out:
                fails += 1
                case = keep / f"case-{seed}-{n}.bean"
                case.write_text(src.read_text())
                print(f"DIFF {case}")
                for line in out[:4]:
                    print(f"  {line}")
    print(f"seed {seed}: {a.cases - fails - undefined} match, {fails} differ, {undefined} undefined; cases in {keep}")
    return 1 if fails else 0


if __name__ == "__main__":
    sys.exit(main())
