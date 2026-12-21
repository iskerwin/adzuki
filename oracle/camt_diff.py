"""`adzuki import` on camt.053 statements equals the entries docs/import.md describes, read here with Python's own XML
parser (docs/import.md, M6b; the rules are at the top of crates/adzuki-import/src/camt.rs).

No established camt.053 reader is a dependency of the oracle, so this is a second implementation of the same
description, on a different XML parser: it catches a misread element, namespace, entity or sign, not a misreading of
the standard both share. Each case is made from a seed: one fictional statement file, version 001.02 or 001.08 (the
status and party layouts differ), a default or prefixed namespace, one to three statements with an IBAN or another
account id, entries booked, pending or for information, dated by booking date, booking date-time or value date only,
credit or debit, with no, one or several transaction details, remittance lines, additional information, entities,
CDATA and Chinese text, and balances of every type. Some cases break an amount, a currency, an indicator or the XML:
then both must refuse the file.

    uv run camt_diff.py BINARY [CASES]
"""

from __future__ import annotations

import random
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from decimal import Decimal
from pathlib import Path

NAMES = ["Corner Cafe", "Acme GmbH", "Bluebell Books", "Northwind AG", "Fernhill Markt", "北京主人公司", "A & B <Ltd>"]
TEXTS = ["Rechnung 42", "Miete Januar", "Gehalt", "工资", "Say \"hi\"", "a < b & c", "  padded  "]
CURRENCIES = ["EUR", "CHF", "USD", "CNY"]


def esc(s: str) -> str:
    return s.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")


def make(seed: int, root: Path) -> tuple[Path, Path, str]:
    rng = random.Random(seed)
    v8 = rng.random() < 0.5
    ns = f"urn:iso:std:iso:20022:tech:xsd:camt.053.001.{'08' if v8 else '02'}"
    prefix = "c:" if rng.random() < 0.3 else ""
    broken = rng.choice(["amount", "currency", "indicator", "xml"]) if rng.random() < 0.08 else ""
    broke = False
    # a break goes only where the rules read: a booked entry or a closing balance
    allow = False
    accounts: dict[str, str] = {}

    def el(tag: str, inner: str = "", attrs: str = "") -> str:
        return f"<{prefix}{tag}{attrs}>{inner}</{prefix}{tag}>"

    def text(s: str) -> str:
        return f"<![CDATA[{s}]]>" if rng.random() < 0.15 else esc(s)

    def amount(ccy: str) -> str:
        nonlocal broke, allow
        n = rng.choice([f"{rng.uniform(0, 5000):.2f}", str(rng.randint(0, 900)), "0.00", f"{rng.uniform(0, 9):.3f}"])
        if broken == "amount" and allow and not broke:
            n, broke = "12,50", True
        if broken == "currency" and allow and not broke:
            broke = True
            return el("Amt", n)
        return el("Amt", n, f' Ccy="{ccy}"')

    def indicator() -> str:
        nonlocal broke
        if broken == "indicator" and allow and not broke:
            broke = True
            return el("CdtDbtInd", "DEBIT")
        return el("CdtDbtInd", rng.choice(["CRDT", "DBIT"]))

    def day() -> str:
        return f"2024-{rng.randint(1, 3):02}-{rng.randint(1, 28):02}"

    def when() -> str:
        if rng.random() < 0.3:
            return el("DtTm", day() + rng.choice(["T10:15:00", "T23:59:59+01:00", "T00:00:00.000Z"]))
        return el("Dt", day())

    def party(role: str) -> str:
        name = el("Nm", text(rng.choice(NAMES)))
        return el(role, el("Pty", name) if v8 else name)

    stmts = []
    for k in range(rng.randint(1, 3)):
        ccy = rng.choice(CURRENCIES)
        if rng.random() < 0.7:
            ident = f"DE{rng.randint(10, 99)}{rng.randint(10**17, 10**18 - 1)}"
            acct_id = el("IBAN", ident)
        else:
            ident = f"ACC-{seed}-{k}"
            acct_id = el("Othr", el("Id", ident))
        if rng.random() < 0.6:
            accounts[ident] = f"Assets:Fict:Bank{k}"
        acct = el("Acct", el("Id", acct_id) + (el("Ccy", ccy) if rng.random() < 0.5 else ""))
        bals = ""
        for tp in rng.sample(["OPBD", "CLBD", "CLAV", "ITBD"], rng.randint(1, 4)):
            allow = tp == "CLBD"
            bals += el(
                "Bal",
                el("Tp", el("CdOrPrtry", el("Cd", tp))) + amount(ccy) + indicator() + el("Dt", when()),
            )
        ntries = ""
        for _ in range(rng.randint(0, 8)):
            status = rng.choice(["BOOK", "BOOK", "BOOK", "PDNG", "INFO"])
            allow = status == "BOOK"
            inner = amount(ccy) + indicator()
            inner += el("Sts", el("Cd", status) if v8 else status)
            dates = rng.random()
            if dates < 0.8:
                inner += el("BookgDt", when())
            if dates > 0.5:
                inner += el("ValDt", when())
            inner += el("BkTxCd", "")
            details = rng.choice([0, 1, 1, 1, 2, 3])
            txs = ""
            for _ in range(details):
                tx = el("Refs", el("EndToEndId", "NOTPROVIDED"))
                if rng.random() < 0.8:
                    tx += el("RltdPties", party("Dbtr") + party("Cdtr"))
                if rng.random() < 0.7:
                    tx += el("RmtInf", "".join(el("Ustrd", text(rng.choice(TEXTS))) for _ in range(rng.randint(1, 3))))
                if rng.random() < 0.3:
                    tx += el("AddtlTxInf", text(rng.choice(TEXTS)))
                txs += el("TxDtls", tx)
            if details:
                inner += el("NtryDtls", txs)
            if rng.random() < 0.4:
                inner += el("AddtlNtryInf", text(rng.choice(TEXTS)))
            ntries += el("Ntry", inner)
        stmts.append(el("Stmt", el("Id", f"S{k}") + el("CreDtTm", "2024-04-01T08:00:00") + acct + bals + ntries))
    body = el("BkToCstmrStmt", el("GrpHdr", el("MsgId", f"M{seed}") + el("CreDtTm", "2024-04-01T08:00:00")) + "".join(stmts))
    xmlns = f' xmlns:c="{ns}"' if prefix else f' xmlns="{ns}"'
    doc = f'<?xml version="1.0" encoding="UTF-8"?>\n<{prefix}Document{xmlns}>{body}</{prefix}Document>\n'
    if rng.random() < 0.5:
        doc = doc.replace("><", ">\n  <")
    if broken == "xml":
        doc = doc.replace("</", "<", 1)
    if broken in ("amount", "currency", "indicator") and not broke:
        broken = ""
    root.mkdir(parents=True)
    path = root / f"camt{seed}.xml"
    path.write_text(doc, encoding="utf-8")
    config = root / "import.toml"
    table = "{ " + ", ".join(f'"{k}" = "{v}"' for k, v in accounts.items()) + " }"
    config.write_text(
        f'[[importer]]\nname = "fict"\nformat = "camt053"\nfiles = "*.xml"\naccount = "Assets:Fict:Other"\n'
        f"accounts = {table}\n"
    )
    return path, config, broken


def expected(path: Path, config: Path) -> list[tuple] | None:
    """The entries the rules describe, read with xml.etree; None where a rule refuses the file."""
    import datetime as dt
    import tomllib
    import xml.etree.ElementTree as ET

    imp = tomllib.loads(config.read_text())["importer"][0]
    try:
        root = ET.parse(path).getroot()
    except ET.ParseError:
        return None

    def local(e) -> str:
        return e.tag.rsplit("}", 1)[-1]

    def kid(e, name):
        return next((c for c in e if local(c) == name), None) if e is not None else None

    def kids(e, name):
        return [c for c in e if local(c) == name] if e is not None else []

    def path_(e, *names):
        for n in names:
            e = kid(e, n)
        return e

    def txt(e, *names):
        e = path_(e, *names)
        return e.text.strip() if e is not None and e.text is not None else None

    def date_of(e):
        s = txt(e, "Dt") or txt(e, "DtTm")
        return dt.date.fromisoformat(s[:10]) if s else None

    def signed(e):
        amt = kid(e, "Amt")
        n = Decimal(amt.text.strip())
        ind = txt(e, "CdtDbtInd")
        if ind not in ("CRDT", "DBIT") or "Ccy" not in amt.attrib:
            raise ValueError
        # the number as written, signed; a zero debit stays 0
        return str(-n if ind == "DBIT" and n else n), amt.attrib["Ccy"]

    out = []
    try:
        for stmt in kids(kid(root, "BkToCstmrStmt"), "Stmt"):
            ident = txt(stmt, "Acct", "Id", "IBAN") or txt(stmt, "Acct", "Id", "Othr", "Id")
            account = imp["accounts"].get(ident, imp["account"])
            for n in kids(stmt, "Ntry"):
                if (txt(n, "Sts", "Cd") or txt(n, "Sts")) != "BOOK":
                    continue
                number, ccy = signed(n)
                day = date_of(kid(n, "BookgDt")) or date_of(kid(n, "ValDt"))
                txs = [t for d in kids(n, "NtryDtls") for t in kids(d, "TxDtls")]
                addtl = txt(n, "AddtlNtryInf")
                if len(txs) == 1:
                    role = "Cdtr" if txt(n, "CdtDbtInd") == "DBIT" else "Dbtr"
                    p = path_(txs[0], "RltdPties", role)
                    payee = txt(p, "Nm") or txt(p, "Pty", "Nm")
                    ustrd = [u.text.strip() for u in kids(kid(txs[0], "RmtInf"), "Ustrd")]
                    narration = " ".join(ustrd) if ustrd else (addtl or txt(txs[0], "AddtlTxInf") or "")
                else:
                    payee, narration = None, addtl or ""
                out.append(("txn", day.isoformat(), payee, narration, account, number, ccy))
            for b in kids(stmt, "Bal"):
                if txt(b, "Tp", "CdOrPrtry", "Cd") != "CLBD":
                    continue
                number, ccy = signed(b)
                day = date_of(kid(b, "Dt")) + dt.timedelta(days=1)
                out.append(("balance", day.isoformat(), account, number, ccy))
    except (ValueError, ArithmeticError):
        return None
    return sorted(out, key=repr)


def ours(binary: str, path: Path, config: Path) -> tuple[int, list[tuple], str]:
    from beancount.parser import parser

    run = subprocess.run([binary, "import", "-c", str(config), str(path)], capture_output=True, text=True)
    entries, errors, _ = parser.parse_string(run.stdout)
    out = []
    for e in entries:
        kind = type(e).__name__
        if kind == "Transaction":
            p = e.postings[0]
            out.append(("txn", e.date.isoformat(), e.payee, e.narration, p.account, str(p.units.number), p.units.currency))
        elif kind == "Balance":
            out.append(("balance", e.date.isoformat(), e.account, str(e.amount.number), e.amount.currency))
    return run.returncode, sorted(out, key=repr), run.stderr + "".join(str(x) for x in errors)


def one(binary: str, seed: int, base: Path) -> tuple[list[str], int, bool]:
    path, config, broken = make(seed, base / f"case{seed}")
    want = expected(path, config)
    code, got, err = ours(binary, path, config)
    problems = []
    if want is None or broken:
        if want is not None:
            problems.append(f"case {seed}: the rules read a file broken by {broken}")
        if code == 0:
            problems.append(f"case {seed}: adzuki read a file the rules refuse ({broken or 'not broken here'})")
    elif code != 0 or got != want:
        problems.append(f"case {seed}: entries differ (exit {code})\n--- rules\n{want}\n--- adzuki\n{got}\n{err}")
    return problems, sum(1 for e in got if e[0] == "txn"), bool(broken)


def main() -> int:
    binary = str(Path(sys.argv[1]).resolve())
    cases = int(sys.argv[2]) if len(sys.argv) > 2 else 300
    with tempfile.TemporaryDirectory() as tmp:
        with ThreadPoolExecutor(8) as pool:
            results = list(pool.map(lambda s: one(binary, s, Path(tmp)), range(cases)))
    problems = [p for ps, _, _ in results for p in ps]
    for p in problems[:5]:
        print(p)
    txns = sum(r[1] for r in results)
    broken = sum(r[2] for r in results)
    print(f"{cases} cases, {len(problems)} differ; {txns} transactions read, {broken} broken files refused by both")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
