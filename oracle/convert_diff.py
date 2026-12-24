"""`adzuki convert` against hledger, ledger and Beancount: random journals with what docs/convert.md says is read.

    uv run convert_diff.py ADZUKI [--count N] [--seed N] [--show N] [--from hledger|ledger] [JOURNAL...]

Each journal is read by its own tool and, converted, by Beancount: every transaction must move the same amounts of
the same accounts at the same worth. A journal only one side takes is a difference, unless `KNOWN` says why.
"""

import argparse
import collections
import concurrent.futures
import datetime
import json
import os
import random
import re
import subprocess
import sys
import tempfile
from decimal import Decimal as D
from pathlib import Path

from beancount import loader
from beancount.core import data

ENV = {k: v for k, v in os.environ.items() if not k.startswith("LEDGER")}
CLOSE = D("0.00001")

# refused on purpose, though the tool reads it
KNOWN = [
    "this division has no end",
    "with a lot and no price ledger gives",
    "would both be",
    "Beancount counts it differently",
    "a balance is set in a transaction with other dates",
]
# taken, though the tool refuses it: whether hledger has the lots isn't checked
TAKEN = ["no lots matching", "lots available for disposal", "Lot subaccount"]


class No(Exception):
    pass


def run(*args):
    p = subprocess.run([str(a) for a in args], capture_output=True, text=True, env=ENV)
    if p.returncode:
        raise No(p.stderr.strip() or p.stdout.strip()[-300:])
    return p.stdout


def number(q):
    return D(q["decimalMantissa"]).scaleb(-q["decimalPlaces"])


def of_hledger(path):
    """[(date, {(account, commodity): amount}, {(account, commodity): worth})], and each posting's as written."""
    out, raw = [], []
    for t in json.loads(run("hledger", "--no-conf", "-f", path, "print", "-x", "-O", "json")):
        moved, worth = collections.Counter(), collections.Counter()
        for p in t["tpostings"]:
            for a in p["pamount"]:
                q, c = number(a["aquantity"]), a["acommodity"]
                raw.append((t["tindex"], p["pdate"] or t["tdate"], p["paccount"], c, q))
                if p["preal"] != "RealPosting":
                    continue
                moved[p["paccount"], c] += q
                basis = (a.get("acostbasis") or {}).get("cbCost")
                if basis:
                    worth[p["paccount"], basis["acommodity"]] += q * number(basis["aquantity"])
                elif a["acost"]:
                    m = a["acost"]["contents"]
                    total = a["acost"]["tag"] == "TotalCost"
                    w = abs(number(m["aquantity"])) * (-1 if q < 0 else 1) if total else number(m["aquantity"]) * q
                    worth[p["paccount"], m["acommodity"]] += w
                else:
                    worth[p["paccount"], c] += q
        out.append((t["tdate"], t["tindex"], moved, worth))
    out.sort(key=lambda t: t[:2])
    return [(d, m, w) for d, _, m, w in out], raw


def of_ledger(path):
    f = r"%(xact.beg_line)\t%(xact.filename)\t%(xact.id)\t%(format_date(xact.date, '%Y-%m-%d'))\t%(account)"
    f += r"\t%(quantity(amount))\t%(commodity(amount))\t%(quantity(cost))\t%(commodity(cost))\t%(real ? 1 : 0)\n"
    empty = Path(path).parent / "no-init"
    empty.touch()
    text = run("ledger", "--args-only", "--init-file", empty, "-f", path, "reg", "--unround", "--empty", "--format", f)
    txns, raw = {}, []
    for line in text.splitlines():
        n, file, _, day, account, q, c, w, wc, real = line.split("\t")
        c, wc = c.strip('"'), wc.strip('"')
        t = txns.setdefault((file, int(n)), (day, collections.Counter(), collections.Counter()))
        raw.append((int(n), day, account, c, D(q)))
        if real == "1":
            t[1][account, c] += D(q)
            t[2][account, wc] += D(w)
    return sorted(txns.values(), key=lambda t: t[0]), raw


def of_beancount(path):
    entries, errors, _ = loader.load_file(str(path))
    if errors:
        raise AssertionError("Beancount has errors: " + "; ".join(e.message for e in errors[:3]))
    was = {e.account: e.meta.get("was", e.account) for e in entries if isinstance(e, data.Open)}
    names = {e.currency: e.meta.get("was", e.currency) for e in entries if isinstance(e, data.Commodity)}
    out = []
    for t in entries:
        if not isinstance(t, data.Transaction):
            continue
        moved, worth = collections.Counter(), collections.Counter()
        for p in t.postings:
            if p.account.startswith("Equity:Rounding"):
                if abs(p.units.number) > D("0.5") * len(t.postings):
                    raise AssertionError(f"{t.date}: {p.units} rounded away")
                continue
            account, c = was[p.account], names[p.units.currency]
            moved[account, c] += p.units.number
            by = p.cost or p.price
            if by:
                worth[account, names[by.currency]] += p.units.number * by.number
            else:
                worth[account, c] += p.units.number
        out.append((t.date.isoformat(), moved, worth))
    return out


def same(a, b):
    return all(abs(a.get(k, 0) - b.get(k, 0)) <= CLOSE for k in {*a, *b})


ARGS = ["--account", "me=Assets:Me", "--account", "budget=Equity:Budget", "--commodity", "¥=CNY"]


def compare(adzuki, path, dialect, args=ARGS):
    """None if both read the same, else what differs; a refusal both make is None too."""
    to = Path(f"{path}.beancount")
    to.unlink(missing_ok=True)
    try:
        want = (of_hledger if dialect == "hledger" else of_ledger)(path)[0]
    except No as e:
        want, why = None, str(e)
    try:
        run(adzuki, "convert", path, "--from", dialect, "--to", to, *args)
    except No as e:
        if to.exists():
            return "left a file though it refused", "refused"
        if want is None:
            return None, "refused by both"
        if any(k in str(e) for k in KNOWN):
            return None, "refused on purpose"
        return f"only adzuki refuses: {e}", "refused"
    if want is None:
        if any(k in why for k in TAKEN):
            return None, "taken with lots its tool doesn't find"
        return f"only {dialect} refuses: {why[-600:]}", "taken"
    try:
        have = of_beancount(to)
    except AssertionError as e:
        return str(e), "taken"
    # a transaction without postings isn't in ledger's register
    bare = lambda all: [t for t in all if dialect == "hledger" or any(t[1].values())]  # noqa: E731
    want, have = bare(want), bare(have)
    if len(want) != len(have):
        return f"{len(want)} transactions, now {len(have)}", "taken"
    for a, b in zip(want, have):
        if a[0] != b[0] or not same(a[1], b[1]):
            return f"it moves\n  {a[0]} {dict(a[1])}\nnow\n  {b[0]} {dict(b[1])}", "taken"
        if not same(a[2], b[2]):
            return f"it is worth\n  {a[0]} {dict(a[2])}\nnow\n  {b[0]} {dict(b[2])}", "taken"
    return None, "same"


# ---- journals

NAMES = [
    "assets:cash", "assets:bank one", "assets:bank-one", "Assets:Cash", "assets:cash:wallet", "assets:银行",
    "liabilities:card", "expenses:food", "expenses:food:out", "expenses:Food", "income:salary", "equity:opening",
    "me:pocket", "expenses:a_b (c)", "expenses:2024", "assets:broker",
]  # fmt: skip


class Journal:
    def __init__(self, r, dialect):
        self.r, self.dialect = r, dialect
        self.hl = dialect == "hledger"
        self.day = datetime.date(2025, 1, 1)
        self.lines = []
        self.posted = []  # (line of a posting whose amount is written, transaction's line)
        self.lots = []
        self.marks = {"$": "."}

    def add(self, *lines):
        self.lines += lines

    def number(self, places=2, top=2000):
        r = self.r
        q = D(r.randrange(1, top * 10**places)).scaleb(-places)
        return q

    def written(self, q, c):
        """An amount as one might write it, that means q to the dialect."""
        r = self.r
        s = f"{abs(q):f}"
        whole, _, frac = s.partition(".")
        if r.random() < 0.3 and len(whole) > 3:
            grouped = re.sub(r"(?<=\d)(?=(\d{3})+$)", ",", whole)
            if self.marks.get(c) == ",":
                whole, dot = grouped.replace(",", "."), ","
                s = whole + (dot + frac if frac else "")
                if not self.hl and not frac:
                    s = f"{abs(q):f}"
            elif frac or not self.hl or self.marks.get(c) == ".":
                s = grouped + ("." + frac if frac else "")
            elif self.hl:
                s = whole[:-3] + " " + whole[-3:]
        elif self.marks.get(c) == ",":
            s = whole + ("," + frac if frac else "")
        sign = "-" if q < 0 else ""
        quoted = f'"{c}"' if re.search(r"[\d ]", c) else c
        if c in "$€£¥":
            return r.choice([f"{sign}{c}{s}", f"{c}{sign}{s}"])
        return r.choice([f"{sign}{s} {quoted}"] * 3 + [f"{quoted} {sign}{s}"])

    def note(self):
        r = self.r
        if self.hl:
            return r.choice(["see it", "trip:", "who: Ann, trip: 北京", "https://a.example/b", "旅行: x", "a:b, plain", 'say:"x\\y"'])
        return r.choice(["see it", ":trip:", "who: Ann B", ":a:b: more", "旅行: x", "Payee: Someone", 'say: "x\\y"'])

    def posting(self, account, amount=None, extra="", virtual="", check=False):
        r = self.r
        a = {"": account, "(": f"({account})", "[": f"[{account}]"}[virtual]
        flag = r.choice(["* ", "! "]) if r.random() < 0.08 else ""
        s = " " * r.choice([1, 2, 4]) + flag + a
        if amount is not None or extra:
            s += " " * r.randint(2, 9) + (amount or "") + extra
        if amount is not None and check:
            self.posted.append(len(self.lines))
        if r.random() < 0.1:
            s += "  ; " + self.note()
        self.add(s)
        if r.random() < 0.05:
            self.add("    ; " + self.note())

    def head(self):
        r = self.r
        self.day += datetime.timedelta(r.randint(0, 4))
        d = self.day - datetime.timedelta(r.randint(0, 40) if r.random() < 0.15 else 0)
        s = d.strftime(r.choice(["%Y-%m-%d", "%Y/%m/%d"])) if r.random() < 0.8 else f"{d.year}/{d.month}/{d.day}"
        if r.random() < 0.05:
            s += "=" + (d + datetime.timedelta(2)).strftime("%Y/%m/%d")
        s += r.choice(["", " *", " *", " !"])
        if r.random() < 0.15:
            s += f" (c{r.randint(1, 99)})"
        s += " " + r.choice(["lunch", "Shop | bread", '"quoted" x', "买菜", "KENTUCKY", "a\\b"])
        if r.random() < 0.15:
            s += "  ; " + self.note()
        self.add(s)
        if r.random() < 0.1:
            self.add("  ; " + self.note())

    def transaction(self):
        r = self.r
        a, b, c = r.sample(NAMES, 3)
        kind = r.choices(
            ["plain", "three", "elided", "price", "exchange", "lot", "set", "several", "expression", "off", "bad"],
            [6, 4, 6, 6, 3, 4, 3, 2, 2, 2, 0.05],
        )[0]
        self.head()
        cur = r.choice(["$", "$", "EUR", "¥", "h2 o"])
        q = self.number(0 if cur == "h2 o" else 2) * r.choice([1, 1, -1])
        w = self.written
        if kind == "plain":
            self.posting(a, w(q, cur), check=True)
            self.posting(b, w(-q, cur), check=True)
        elif kind == "bad":
            self.posting(a, w(q, cur))
            self.posting(b, w(-q + 1, cur))
        elif kind == "three":
            p = self.number(0 if cur == "h2 o" else 2)
            self.posting(a, w(q, cur), check=True)
            self.posting(b, w(p, cur), check=True)
            self.posting(c, w(-q - p, cur), check=True)
        elif kind == "elided":
            self.posting(a, w(q, cur), check=True)
            if r.random() < 0.5:
                self.posting(c)
                self.posting(b, w(self.number(), "EUR"), check=True)
            else:
                self.posting(b)
        elif kind in ("price", "off"):
            n, p = self.number(r.choice([0, 1])), self.number(r.choice([1, 2, 4]), 50)
            stock = r.choice(["ABC", "GBP"])
            total = r.random() < 0.3
            worth = p if total else n * p
            n *= r.choice([1, 1, -1])
            sign = 1 if n > 0 else -1
            at = f" {r.choice(['@@', '(@@)'] if total else ['@', '(@)'])} {w(p, '$')}"
            self.posting(a, w(n, stock) + at)
            if kind == "off":
                # what is left is rounded away
                self.posting(b, w(-sign * worth.quantize(D("0.01")), "$"))
            else:
                self.posting(b)
        elif kind == "exchange":
            n = self.number(0, 90) * r.choice([1, -1])
            if r.random() < 0.4:
                m = self.number(0, 90) * (1 if n > 0 else -1)
                self.posting(a, w(m, "GBP"))
            self.posting(b, w(n, "GBP"), check=True)
            self.posting(c, w(self.number() * (-1 if n > 0 else 1), "$"))
        elif kind == "lot":
            if self.lots and r.random() < 0.5:
                day, n, p = self.lots.pop(0)
                got = self.number(2, 100)
                k = r.randint(1, int(n))
                worth = k * got
                when = f" [{day}]" if r.random() < 0.5 else ""
                self.posting("assets:broker", f"-{k} XYZ {{${p}}}{when} @ ${got}")
                self.posting(b, w(worth, "$"))
                self.posting("income:gain", w(k * p - worth, "$") if r.random() < 0.7 and worth != k * p else None)
            else:
                n, p = self.number(0, 90), self.number(2, 100)
                day = re.match(r"\d+.\d+.\d+", self.lines[-1 - (self.lines[-1].startswith(" "))]).group().replace("/", "-")
                day = datetime.date(*map(int, day.split("-")))
                # one lot a day, or the tool asks which
                if any(x[0] >= day for x in self.lots):
                    self.posting(a, "$1")
                    self.posting(b)
                    return
                self.lots.append((day, n, p))
                self.posting("assets:broker", f"{n} XYZ {{${p}}} @ ${p}")
                self.posting(b)
        elif kind == "set":
            self.posting(a, None, f"= {w(self.number(), cur) if cur != 'h2 o' else w(D(4), cur)}")
            self.posting(b)
        elif kind == "several":
            self.posting(a, w(q, cur), check=True)
            self.posting(b, w(-q, cur), check=True)
            self.posting(c, w(D(5), "EUR"), virtual="(")
            if r.random() < 0.5:
                self.posting("budget:x", w(D(7), "EUR"), virtual="[")
                self.posting("budget:y", w(D(-7), "EUR"), virtual="[")
        elif kind == "expression":
            p = self.number()
            self.posting(a, f"(${p} + $1.50 * 2)")
            if r.random() < 0.5:
                self.posting(c, f"($10.00 * {r.choice(['0.15', '0.125', '3'])})")
            self.posting(b)
        if self.hl and r.random() < 0.05:
            self.lines[-1] += f"  ; date:{(self.day + datetime.timedelta(3)).isoformat()}"
            self.dated = True

    def directives(self):
        r = self.r
        if r.random() < 0.3:
            self.marks["EUR"] = ","
            self.add("commodity 1.000,00 EUR" if self.hl else "commodity EUR\n  format 1.000,00 EUR")
        if self.hl or r.random() < 0.5:
            self.add("commodity $1,000.00" if self.hl else "commodity $\n  format $1,000.00")
        if r.random() < 0.3:
            self.add("account assets:cash  ; 现金" + (", type:A" if self.hl else ""))
        if r.random() < 0.2:
            self.add("alias pocket=assets:cash")
            self.add("2025-01-01 aliased", "  pocket:left  $3", "  pocket  $-3")
        if r.random() < 0.2:
            self.add("apply account me", "2025-01-01 applied", "  one  $3", "  two", "end apply account")
        if r.random() < 0.2:
            self.add("Y2025", "2/3 no year", "  assets:cash  $3", "  equity:opening")
        if r.random() < 0.2:
            self.add("comment", "2025-01-01 not me", "  x  1", "end comment")
        if r.random() < 0.2:
            self.add("~ monthly", "  expenses:food  $5", "  assets:cash", "")
        if r.random() < 0.2:
            self.add("P 2025-01-05 ABC $12.34", "P 2025/1/6 GBP $1.5")
        if self.hl:
            if r.random() < 0.1:
                self.add(r"alias /^expenses:(.*)$/=expenses:x:\1")
            if r.random() < 0.15:
                self.add("D $1,000.00", "2025-01-02 bare", "  assets:cash  1,000", "  equity:opening")
            if r.random() < 0.2:
                self.add("= expenses:food", "  (budget:food)  *-1", "")
        else:
            if r.random() < 0.3:
                self.add(r.choice(["= food", "= /^expenses:(food|a)/", "= cash expenses"]))
                self.add("  (budget:food)  -1")
                if r.random() < 0.5:
                    self.add("  liabilities:tax  0.1", "  expenses:tax  -0.1")
                self.add("")
            if r.random() < 0.2:
                self.add("payee Fried", "  alias ^KENT")
            if r.random() < 0.2:
                self.add("bucket assets:cash", "2025-01-02 one", "  expenses:food  $4")
            if r.random() < 0.15:
                self.add("apply tag trip", "2025-01-02 tagged", "  expenses:food  $4", "  assets:cash", "end apply tag")

    def make(self, folder):
        self.dated = False
        self.directives()
        for _ in range(self.r.randint(3, 25)):
            if self.r.random() < 0.1:
                self.add(self.r.choice(["; a note", "# another", "* heading"]))
            self.transaction()
            if self.r.random() < 0.8:
                self.add("")
        path = Path(folder) / "main.journal"
        text = "\n".join(self.lines) + "\n"
        path.write_text(text)
        return path

    def asserted(self, path):
        """The journal again with balances its tool says are so, and now and then one that isn't."""
        try:
            raw = (of_hledger if self.hl else of_ledger)(path)[1]
        except No:
            return
        # the balance after each posting written, found through a mark on its line
        lines = list(self.lines)
        r = self.r
        for n in r.sample(self.posted, min(len(self.posted), r.randint(0, 4))):
            line, _, note = lines[n].partition("  ;")
            probe = list(lines)
            probe[n] = f"{line} = {'$0.0000001'}" + (f"  ;{note}" if note else "")
            path.write_text("\n".join(probe) + "\n")
            c = re.search(r"\$|¥|EUR|GBP|h2 o", line.split("  ", 1)[-1]).group()
            quoted = f'"{c}"' if c == "h2 o" else c
            probe[n] = f"{line} = 0.0000001 {quoted}" + (f"  ;{note}" if note else "")
            path.write_text("\n".join(probe) + "\n")
            try:
                (of_hledger if self.hl else of_ledger)(path)
                continue
            except No as e:
                m = re.search(r"calculated balance is:\s+(.*)" if self.hl else r"expected to see (.*)\)", str(e))
            if not m:
                continue
            is_ = m.group(1).strip()
            if r.random() < 0.03:
                is_ = f"0.77 {quoted}"
            lines[n] = f"{line} = {is_}" + (f"  ;{note}" if note else "")
        path.write_text("\n".join(lines) + "\n")
        return raw


def one(job):
    adzuki, seed, dialect = job
    with tempfile.TemporaryDirectory(prefix="convert") as folder:
        r = random.Random(f"{dialect}{seed}")
        j = Journal(r, dialect)
        path = j.make(folder)
        j.asserted(path)
        what, how = compare(adzuki, path, dialect)
        return seed, dialect, what, how, path.read_text()


def main():
    a = argparse.ArgumentParser()
    a.add_argument("adzuki")
    a.add_argument("journals", nargs="*")
    a.add_argument("--count", type=int, default=150)
    a.add_argument("--seed", type=int, default=0)
    a.add_argument("--show", type=int, default=5)
    a.add_argument("--from", dest="dialect", choices=["hledger", "ledger"])
    a = a.parse_args()
    a.adzuki = Path(a.adzuki).resolve()
    dialects = [a.dialect] if a.dialect else ["hledger", "ledger"]
    for d in dialects:
        print(run(d, "--version").splitlines()[0])
    if a.journals:
        bad = 0
        for p in a.journals:
            for d in dialects:
                with tempfile.TemporaryDirectory(prefix="convert") as folder:
                    copy = Path(folder) / Path(p).name
                    copy.write_text(Path(p).read_text())
                    what, how = compare(a.adzuki, copy, d, [])
                    print(f"{p} as {d}: {what or how}")
                    bad += what is not None
        sys.exit(bool(bad))
    jobs = [(a.adzuki, s, d) for s in range(a.seed, a.seed + a.count) for d in dialects]
    tally, bad = collections.Counter(), 0
    with concurrent.futures.ProcessPoolExecutor(max(1, (os.cpu_count() or 2) - 2)) as pool:
        for seed, dialect, what, how, text in pool.map(one, jobs, chunksize=4):
            tally[dialect, how if what is None else "differs"] += 1
            if what is not None:
                bad += 1
                if bad <= a.show:
                    print(f"---- {dialect} seed {seed}\n{text}\n==== {what}\n")
    print(", ".join(f"{d} {how}: {n}" for (d, how), n in sorted(tally.items())))
    sys.exit(bool(bad))


if __name__ == "__main__":
    main()
