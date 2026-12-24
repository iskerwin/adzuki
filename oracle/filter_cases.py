"""Random account and advanced filters about a ledger, for rava_diff.py and report_diff.py."""

from __future__ import annotations

import random
import re
from decimal import Decimal


def filters(rng: random.Random, entries) -> tuple[str, str]:
    """An account filter and an advanced one, about what the ledger holds."""
    from beancount.core import data

    txns = [e for e in entries if isinstance(e, data.Transaction)]
    accounts = sorted({p.account for t in txns for p in t.postings}) or ["Assets:Bank"]
    account = rng.choice(accounts)
    part = rng.choice(account.split(":"))
    by_account = rng.choice(["", "", "", account, part, part.lower(), account.rsplit(":", 1)[0], f"^{part}", f"{part}$",
                             f"{part}|{rng.choice(accounts)}", account, part, f"{part}.*", "Nowhere"])
    if rng.random() < 0.03:
        by_account = rng.choice(["[A", "(", "(?=A)("])

    def quoted(s: str) -> str:
        return '"' + s.replace('"', "") + '"'

    def atom(posting: bool, depth: int) -> str:
        t = rng.choice(txns) if txns else None
        op = rng.choice(["<", "<=", "=", ">=", ">"])
        units = [p.units for p in t.postings if p.units is not None and isinstance(p.units.number, Decimal)] if t else []
        number = format(abs(rng.choice(units).number), "f") if units else "10"
        on_posting = [f"account:{quoted(part)}", f"{op}{number}", f"units {op} {number}", f"units:{quoted(part)}",
                      f"price {op} {number}", "flag:\"!\"", "price:\"[0-9]\""]
        if depth and rng.random() < 0.3:
            return f"({expression(posting, depth - 1)})"
        if posting:
            return rng.choice(on_posting)
        words = [w for w in re.findall(r"\w+", (t.narration or "") + " " + (t.payee or ""))] if t else []
        out = [f"{op}{number}", f"amount{op}{number}", f"account:{part}", "flag:\"[*]\"", "payee:\".\"",
               f"date:{quoted(str(t.date)[:7])}" if t else "date:\"20\"", "comment:\"a\"", "nokey:\"a\"",
               f"any({expression(True, 0)})", f"all({expression(True, 0)})", quoted(rng.choice(words)) if words else "x"]
        if words and not words[0][0].isdigit():
            out.append(rng.choice(words))
        for e in rng.sample(list(entries), min(20, len(entries))):
            out += [f"#{x}" for x in getattr(e, "tags", None) or []][:2]
            out += [f"^{x}" for x in getattr(e, "links", None) or []][:2]
            for k, v in (e.meta or {}).items():
                # an attribute of a tuple Fava reads by its repr is deviation 32
                if len(k) > 1 and k not in ("filename", "__tolerances__", "count", "index", "meta", "values", "postings", "tags", "links"):
                    out.append(f"{k}:{quoted(str(v))}" if rng.random() < 0.7 else f"{k} {op} {number}")
        return rng.choice(out)

    def expression(posting: bool, depth: int) -> str:
        parts = [("-" if rng.random() < 0.2 else "") + atom(posting, depth) for _ in range(rng.choice([1, 1, 2, 3]))]
        s = parts[0]
        for p in parts[1:]:
            s += rng.choice([" ", " ", ", "]) + p
        return s

    advanced = expression(False, 1) if rng.random() < 0.6 else ""
    if rng.random() < 0.08:  # broken
        i = rng.randrange(len(advanced) + 1)
        advanced = advanced[:i] + rng.choice(["(", ")", ",", ":", "\"", "#", "any(", "- "]) + advanced[i:]
    return by_account, advanced
