"""The checks of src/lib.rs as a Python plugin."""

import collections

from beancount.core import data
from beancount.core.number import D

__plugins__ = ["run"]

Problem = collections.namedtuple("PluginError", "source message entry")


def run(entries, options, config):
    return globals()["do_" + config](entries, options)


def do_same(entries, _):
    return entries, []


def do_add(entries, _):
    if not entries:
        return entries, []
    meta = lambda: data.new_metadata("<plugin>", 0)
    new = [data.Open(meta(), entries[0].date, a, None, None) for a in ("Assets:Checks", "Expenses:Checks")]
    txns = [e for e in entries if isinstance(e, data.Transaction)]
    for i, e in enumerate(txns):
        if i % 3:
            continue
        legs = [
            data.Posting(a, data.Amount(D(f"{sign}{i}.25"), "XCK"), None, None, None, meta())
            for a, sign in (("Expenses:Checks", ""), ("Assets:Checks", "-"))
        ]
        new.append(
            data.Transaction(
                {**meta(), "nth": D(i)}, e.date, "*", None, f'Fee "{i}" \\ 费用', frozenset(["checks"]), frozenset(), legs
            )
        )
    return entries + new, []


def do_tag(entries, _):
    tag = lambda e: e._replace(tags=(e.tags or frozenset()) | {"seen"}) if isinstance(e, data.Transaction) else e
    return [tag(e) for e in entries], []


def do_replace(entries, _):
    out = []
    for n, e in enumerate(entries):
        if isinstance(e, data.Transaction) and e.payee:
            postings = list(e.postings)
            if postings:
                p = postings[0]
                meta = p.meta if p.meta is not None else data.new_metadata(e.meta["filename"], e.meta["lineno"])
                postings[0] = p._replace(meta={**meta, "seen": True})
            upper = "".join(c.upper() if c.isascii() else c for c in e.payee)
            e = e._replace(payee=upper, tags=e.tags | {"seen"}, links=e.links | {f"n-{n}"}, postings=postings)
        out.append(e)
    return out, []


def do_remove(entries, _):
    return [e for e in entries if not isinstance(e, (data.Note, data.Event, data.Price))], []


def do_report(entries, options):
    import os

    errors = [Problem(e.meta, "a balance", e) for e in entries if isinstance(e, data.Balance)]
    wasm = os.path.join(os.path.dirname(options["filename"]), "checks.wasm")
    errors.append(Problem(data.new_metadata(wasm, 0), f"{len(entries)} entries", None))
    return entries, errors
