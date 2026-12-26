"""Check `adzuki documents` on fictional receipts whose entries are known.

  uv run documents_match.py ADZUKI [CASES] [--seed N]

For each: a ledger of transactions, many of one shop, and receipts of some of them, in several layouts and ways to
write days and amounts, as PDF files or as pictures of them (read with tesseract). Some entries have
the bank's words for the shop, or are days later; some are for what an item on another's receipt cost. Each receipt's
own entry is the one found, one linked in the ledger is told as such, and a receipt of nothing in the ledger finds nothing. Words are
searched. The ledger's folder is left as it was: the texts are in the cache folder alone. Needs poppler and tesseract.
"""

from __future__ import annotations

import argparse
import datetime
import json
import os
import random
import stat
import subprocess
import sys
import tempfile
from collections import Counter
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

SHOPS = ["Blue Door Cafe", "Harbor Books", "Northwind Rail", "Fernhill Power", "Green Market", "Oak Pharmacy",
         "Lantern Hotel", "City Bikes"]
ITEMS = ["Coffee", "Paper", "Ticket", "Service", "Apples", "Vitamin C", "Room", "Rental"]


def pdf(lines: list[str]) -> bytes:
    """A page with these lines, in Helvetica."""
    esc = lambda s: s.replace("\\", "\\\\").replace("(", "\\(").replace(")", "\\)")
    body = "BT /F1 14 Tf 60 760 Td 24 TL " + " ".join(f"({esc(x)}) Tj T*" for x in lines) + " ET"
    objects = ["<</Type/Catalog/Pages 2 0 R>>", "<</Type/Pages/Kids[3 0 R]/Count 1>>",
               "<</Type/Page/Parent 2 0 R/MediaBox[0 0 595 842]/Contents 4 0 R/Resources<</Font<</F1 5 0 R>>>>>>",
               f"<</Length {len(body)}>>stream\n{body}\nendstream", "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>"]
    out, at = "%PDF-1.4\n", []
    for i, o in enumerate(objects, 1):
        at.append(len(out))
        out += f"{i} 0 obj\n{o}\nendobj\n"
    table = "".join(f"{x:010} 00000 n \n" for x in at)
    return (out + f"xref\n0 6\n0000000000 65535 f \n{table}trailer<</Size 6/Root 1 0 R>>\nstartxref\n{len(out)}\n%%EOF").encode()


def receipt(rng: random.Random, shop: str, day: datetime.date, cents: int, item: int = 0) -> list[str]:
    n = f"{cents / 100:,.2f}"
    when = rng.choice([day.isoformat(), day.strftime("%Y/%m/%d"), day.strftime("%B ") + f"{day.day}, {day.year}",
                       day.strftime("%d %b %Y"), day.strftime("%d.%m.%Y"), day.strftime("%m/%d/%Y")])
    a = item or rng.randrange(1, cents)
    items = [f"{rng.choice(ITEMS)}    {x / 100:,.2f}" for x in (a, cents - a)]
    rate = rng.choice([6, 13, 20])
    return [shop if rng.random() < 0.8 else shop.upper(), f"Receipt no. {rng.randrange(10**6, 10**7)}",
            f"Date: {when} {rng.randrange(8, 22)}:{rng.randrange(10, 60)}", *items,
            f"VAT {rate}.00% included", rng.choice([f"Total    {n} USD", f"TOTAL DUE: ${n}", f"Amount paid    {n}"]),
            f"Card ending {rng.randrange(1000, 9999)}", "Thank you for your visit"]


def run(args: tuple[str, int]) -> list[str]:
    adzuki, seed = args
    rng, bad = random.Random(seed), []
    with tempfile.TemporaryDirectory() as tmp:
        top = Path(tmp).resolve() / "books"
        papers = top / "documents/Assets/Bank"
        papers.mkdir(parents=True)
        lines = ['option "documents" "documents"', "2020-01-01 open Assets:Bank", "2020-01-01 open Expenses:All"]
        want: dict[str, tuple[str, list[int]]] = {}
        words: dict[str, str] = {}
        used = set()
        amounts: dict[str, int] = {}
        times: Counter[int] = Counter()

        def put(name: str, text: list[str]) -> None:
            data = pdf(text)
            if rng.random() < 0.3:
                name += ".png"
                subprocess.run(["pdftoppm", "-r", "150", "-png", "-singlefile", "-", str(papers / name)[:-4]], input=data,
                               check=True)
            else:
                name += ".pdf"
                (papers / name).write_bytes(data)
            words[name] = text[0]

        def names() -> set[str]:
            return {p.name for p in papers.iterdir()}

        def fresh() -> int:
            while (c := rng.randrange(300, 300000)) in used or c % 100 == 0:
                pass
            used.add(c)
            return c

        for i in range(rng.randrange(15, 40)):
            shop = rng.choice(SHOPS)
            day = datetime.date(2026, 1, 1) + datetime.timedelta(days=rng.randrange(300))
            # some of the same amount, far apart in time: a subscription
            cents = rng.choice(sorted(used)) if used and rng.random() < 0.1 else fresh()
            kind = rng.choice(["none", "none", "alone", "linked"])
            meta = ""
            booked, payee, item = day, shop, 0
            if kind != "none":
                before = names()
                # the file's day is when it was put there, not the receipt's
                filed = day + datetime.timedelta(days=rng.choice([0, 0, 1, 30]))
                if cents > 1000 and rng.random() < 0.3:
                    # an entry of the same day for what one of the items cost, elsewhere
                    while (item := rng.randrange(100, cents - 100)) in used:
                        pass
                    used.add(item)
                    other = rng.choice([s for s in SHOPS if s != shop])
                    lines.append(f'{day} * "{other}" "card"\n  Assets:Bank  -{item / 100:.2f} USD\n  Expenses:All')
                put(f"{filed} r{i}", receipt(rng, shop, day, cents, item))
                name = (names() - before).pop()
                booked = day + datetime.timedelta(days=rng.choice([0, 0, 0, 1, 2]))
                if rng.random() < 0.3:
                    # the bank's words, days later
                    payee, booked = "POS debit", day + datetime.timedelta(days=rng.randrange(9))
                if kind == "linked":
                    meta = f'  document: "{name}"\n'
            lines.append(f'{booked} * "{payee}" "card"\n{meta}  Assets:Bank  -{cents / 100:.2f} USD\n  Expenses:All')
            times[cents] += 1
            if kind != "none":
                amounts[name] = cents
                want[name] = ("linked" if meta else "fits", [len("\n".join(lines[:-1]).splitlines()) + 1])
        for i in range(3):
            before = names()
            day = datetime.date(2026, 1, 1) + datetime.timedelta(days=rng.randrange(300))
            put(f"{day} x{i}", receipt(rng, rng.choice(SHOPS), day, fresh()))
            want[(names() - before).pop()] = ("none", [])
        main = top / "main.bean"
        main.write_text("\n".join(lines) + "\n")

        def files() -> dict[str, bytes]:
            return {str(p): p.read_bytes() for p in top.rglob("*") if p.is_file()}

        was = files()
        env = {**os.environ, "ADZUKI_CACHE": str(Path(tmp) / "cache")}

        def ask(*a: str) -> list[dict]:
            r = subprocess.run([adzuki, "documents", *a, "--json"], capture_output=True, text=True, env=env)
            if r.returncode or r.stderr:
                bad.append(f"seed {seed}: {a}: {r.returncode} {r.stderr}")
                return []
            return json.loads(r.stdout)

        have = {Path(x["file"]).name: (x["state"], [int(e.rsplit(":", 1)[1]) for e in x["entries"]])
                for x in ask("match", str(main))}
        for name, w in want.items():
            got = have.get(name)
            # of two entries for one amount, both may fit
            twice = got and times[amounts.get(name, 0)] > 1 and got[0] == w[0] and set(w[1]) < set(got[1])
            if got != w and not twice:
                bad.append(f"seed {seed}: {name}: {have.get(name)} for {w}")
        shop = rng.choice(SHOPS)
        found = {Path(x["file"]).name for x in ask("search", str(main), shop.lower())}
        if found != {n for n, x in words.items() if x.lower() == shop.lower()}:
            bad.append(f"seed {seed}: search {shop}: {found}")
        if files() != was:
            bad.append(f"seed {seed}: the ledger's folder changed")
        kept = list((Path(tmp) / "cache/text").iterdir())
        if len(kept) != len(words) or any(stat.S_IMODE(p.stat().st_mode) != 0o600 for p in kept):
            bad.append(f"seed {seed}: {len(kept)} texts kept of {len(words)}")
    return bad


def main() -> int:
    p = argparse.ArgumentParser()
    p.add_argument("adzuki")
    p.add_argument("cases", nargs="?", type=int, default=40)
    p.add_argument("--seed", type=int, default=1)
    a = p.parse_args()
    adzuki = str(Path(a.adzuki).resolve())
    with ProcessPoolExecutor() as pool:
        bad = [b for b in pool.map(run, [(adzuki, a.seed * 100_000 + i) for i in range(a.cases)]) if b]
    for b in bad[:10]:
        print("\n".join(b[:4]))
    print(f"{a.cases} ledgers with receipts, {len(bad)} differ")
    return bool(bad)


if __name__ == "__main__":
    sys.exit(main())
