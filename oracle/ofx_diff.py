"""`adzuki import` on OFX statements equals what ofxtools 0.9.5 reads from them (docs/import.md, M6b).

Each case is made from a seed: one fictional OFX file, OFX 1 (SGML: a header naming CHARSET 1252, ISO-8859-1 or
NONE, end tags after values present or left out, on one line or indented) or OFX 2 (XML, with or without the XML
declaration, comments), holding one to three bank or card statements. Their transactions vary the date-time's form
(a date, a time, milliseconds, a zone), the amount's (sign, no decimals, a decimal comma), the payee (NAME, the PAYEE
aggregate, none), the memo (none, entities, accented or Chinese text as the charset allows, CDATA in OFX 2), a
CURRENCY or ORIGCURRENCY aggregate; an importer's `accounts` names some statements' account numbers. Some cases break
one value (a date, an amount) or leave out OFX 2's XML declaration: then both must refuse the file.

What ofxtools reads becomes the entries docs/import.md describes (the date as `DTPOSTED` was written, the payee, the
memo, the amount in the transaction's currency or the statement's, the ledger balance the day after `DTASOF`), and
must equal the entries adzuki prints, compared after Beancount parses both.

    uv run ofx_diff.py BINARY [CASES]
"""

from __future__ import annotations

import random
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

NAMES = ["Corner Cafe", "Acme Ltd", "Bluebell Books", "Northwind", "Kestrel Taxis", "Fernhill Market"]
MEMOS = ["Coffee", "Rent", "Books & more", "a < b", "Taxi > bus", 'Say "hi"', "it's", "Lunch  twice"]
ACCENTED = ["Café", "Crème brûlée", "Müller", "Señor"]
CP1252 = ["5 € fee", "“quoted”", "Œuvre"]
CHINESE = ["咖啡", "房租", "工资"]
CURRENCIES = ["USD", "EUR", "GBP", "CNY"]


def amount(rng: random.Random) -> tuple[str, bool]:
    """An amount's text, and whether it uses a decimal comma."""
    n = rng.choice([round(rng.uniform(-3000, 3000), 2), round(rng.uniform(-50, 50), 2), 0.0, rng.randint(-99, 99)])
    form = rng.random()
    if isinstance(n, int):
        return (f"+{n}" if n > 0 and form < 0.3 else str(n)), False
    text = f"{n:.2f}"
    if form < 0.15:
        return text.replace(".", ","), True
    if form < 0.25 and n > 0:
        return "+" + text, False
    return text, False


def when(rng: random.Random, day: str) -> str:
    form = rng.random()
    if form < 0.3:
        return day
    if form < 0.5:
        return day + f"{rng.randint(0, 23):02}{rng.randint(0, 59):02}{rng.randint(0, 59):02}"
    if form < 0.7:
        return day + f"{rng.randint(0, 23):02}0000.000"
    zone = rng.choice(["[-5:EST]", "[+8:CST]", "[0:GMT]", "[+13]", "[-11]"])
    return day + f"{rng.randint(0, 23):02}{rng.randint(0, 59):02}00.000{zone}"


def escape(s: str) -> str:
    return s.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")


def make(seed: int, root: Path) -> tuple[Path, Path, str]:
    """The OFX file, the import configuration, and what is broken in the file ("" if nothing)."""
    rng = random.Random(seed)
    v2 = rng.random() < 0.35
    charset = "NONE" if v2 else rng.choice(["1252", "ISO-8859-1", "NONE"])
    codec = {"1252": "cp1252", "ISO-8859-1": "latin-1", "NONE": "utf-8"}[charset]
    texts = MEMOS + (ACCENTED if charset != "NONE" or rng.random() < 0.5 else []) + (CHINESE if codec == "utf-8" else [])
    texts += CP1252 if codec in ("cp1252", "utf-8") else []
    close_values = v2 or rng.random() < 0.5
    newline = "\n" if v2 or rng.random() < 0.6 else ""
    indent = "  " if newline and rng.random() < 0.5 else ""
    broken = rng.choice(["date", "amount", "no XML declaration"]) if rng.random() < 0.08 else ""
    if broken == "no XML declaration" and not v2:
        broken = ""

    out: list[str] = []
    depth = 0

    def value(tag: str, text: str) -> None:
        out.append(f"{indent * depth}<{tag}>{text}" + (f"</{tag}>" if close_values else "") + newline)

    def open_(tag: str) -> None:
        nonlocal depth
        out.append(f"{indent * depth}<{tag}>{newline}")
        depth += 1

    def close(tag: str) -> None:
        nonlocal depth
        depth -= 1
        out.append(f"{indent * depth}</{tag}>{newline}")

    open_("OFX")
    if v2 and rng.random() < 0.3:
        out.append("<!-- a fictional statement -->\n")
    open_("SIGNONMSGSRSV1")
    open_("SONRS")
    open_("STATUS")
    value("CODE", "0")
    value("SEVERITY", "INFO")
    close("STATUS")
    value("DTSERVER", "20240301120000")
    value("LANGUAGE", "ENG")
    close("SONRS")
    close("SIGNONMSGSRSV1")
    accounts: dict[str, str] = {}
    statements = rng.randint(1, 3)
    kinds = [rng.random() < 0.6 for _ in range(statements)]
    broke = False
    for card in (False, True):
        mine = [k for k in range(statements) if kinds[k] != card]
        if not mine:
            continue
        open_("CREDITCARDMSGSRSV1" if card else "BANKMSGSRSV1")
        for k in mine:
            open_("CCSTMTTRNRS" if card else "STMTTRNRS")
            value("TRNUID", str(k + 1))
            open_("STATUS")
            value("CODE", "0")
            value("SEVERITY", "INFO")
            close("STATUS")
            open_("CCSTMTRS" if card else "STMTRS")
            curdef = rng.choice(CURRENCIES)
            value("CURDEF", curdef)
            acctid = f"{rng.randint(1000, 9999)}-{k}"
            if rng.random() < 0.6:
                accounts[acctid] = f"{'Liabilities:Fict:Card' if card else 'Assets:Fict:Bank'}{k}"
            open_("CCACCTFROM" if card else "BANKACCTFROM")
            if not card:
                value("BANKID", "123456789")
            value("ACCTID", acctid)
            if not card:
                value("ACCTTYPE", rng.choice(["CHECKING", "SAVINGS"]))
            close("CCACCTFROM" if card else "BANKACCTFROM")
            n = rng.randint(0, 8)
            if n or rng.random() < 0.5:
                open_("BANKTRANLIST")
                value("DTSTART", "20240101")
                value("DTEND", "20240229")
                for t in range(n):
                    open_("STMTTRN")
                    value("TRNTYPE", rng.choice(["DEBIT", "CREDIT", "POS", "ATM", "FEE", "OTHER"]))
                    day = f"2024{rng.randint(1, 2):02}{rng.randint(1, 28):02}"
                    if broken == "date" and not broke:
                        day, broke = "20240231", True
                    value("DTPOSTED", when(rng, day))
                    text, _ = amount(rng)
                    if broken == "amount" and not broke:
                        text, broke = "ten", True
                    value("TRNAMT", text)
                    value("FITID", f"F{seed}-{k}-{t}")
                    who = rng.random()
                    if who < 0.6:
                        value("NAME", escape(rng.choice(NAMES + [x for x in texts if len(x) <= 32]))[:32])
                    elif who < 0.75:
                        open_("PAYEE")
                        value("NAME", escape(rng.choice(NAMES)))
                        value("ADDR1", "1 Fiction Street")
                        value("CITY", "Nowhere")
                        value("STATE", "NA")
                        value("POSTALCODE", "00000")
                        value("PHONE", "555-0100")
                        close("PAYEE")
                    if rng.random() < 0.7:
                        memo = rng.choice(texts)
                        if v2 and rng.random() < 0.2:
                            value("MEMO", f"<![CDATA[{memo}]]>")
                        else:
                            value("MEMO", escape(memo))
                    cur = rng.random()
                    if cur < 0.15:
                        open_("CURRENCY" if cur < 0.08 else "ORIGCURRENCY")
                        value("CURRATE", "1.25")
                        value("CURSYM", rng.choice(CURRENCIES))
                        close("CURRENCY" if cur < 0.08 else "ORIGCURRENCY")
                    close("STMTTRN")
                close("BANKTRANLIST")
            open_("LEDGERBAL")
            value("BALAMT", amount(rng)[0])
            value("DTASOF", when(rng, f"2024{rng.randint(1, 2):02}{rng.randint(1, 28):02}"))
            close("LEDGERBAL")
            close("CCSTMTRS" if card else "STMTRS")
            close("CCSTMTTRNRS" if card else "STMTTRNRS")
        close("CREDITCARDMSGSRSV1" if card else "BANKMSGSRSV1")
    close("OFX")
    body = "".join(out)
    if (broken == "date" or broken == "amount") and not broke:
        broken = ""
    if v2:
        # OFX 2 opens with the XML declaration; ofxtools refuses a file without it, and so does adzuki
        head = "" if broken == "no XML declaration" else '<?xml version="1.0" encoding="UTF-8" standalone="no"?>\n'
        head += '<?OFX OFXHEADER="200" VERSION="220" SECURITY="NONE" OLDFILEUID="NONE" NEWFILEUID="NONE"?>\n'
    else:
        head = (
            "OFXHEADER:100\r\nDATA:OFXSGML\r\nVERSION:102\r\nSECURITY:NONE\r\n"
            f"ENCODING:{'UTF-8' if charset == 'NONE' else 'USASCII'}\r\nCHARSET:{charset}\r\n"
            "COMPRESSION:NONE\r\nOLDFILEUID:NONE\r\nNEWFILEUID:NONE\r\n\r\n"
        )
    root.mkdir(parents=True)
    path = root / f"stmt{seed}.ofx"
    path.write_bytes((head + body).encode(codec))
    config = root / "import.toml"
    table = "{ " + ", ".join(f'"{k}" = "{v}"' for k, v in accounts.items()) + " }"
    config.write_text(
        f'[[importer]]\nname = "fict"\nformat = "ofx"\nfiles = "*.ofx"\naccount = "Assets:Fict:Other"\n'
        f"accounts = {table}\n"
    )
    return path, config, broken


def expected(path: Path, config: Path) -> list[tuple] | None:
    """The entries docs/import.md describes, from what ofxtools reads; None if ofxtools refuses the file."""
    import tomllib
    from datetime import timedelta

    from ofxtools.Parser import OFXTree

    accounts = tomllib.loads(config.read_text())["importer"][0]
    tree = OFXTree()
    try:
        tree.parse(str(path))
        ofx = tree.convert()
    except Exception:
        return None
    # the date as written: the raw DTPOSTED of each STMTTRN, in document order
    raw = [el.findtext("DTPOSTED") for el in tree.getroot().iter("STMTTRN")]
    out = []
    i = 0
    for s in ofx.statements:
        account = accounts["accounts"].get(s.account.acctid, accounts["account"])
        for t in s.transactions or []:
            written = raw[i]
            i += 1
            date = f"{written[:4]}-{written[4:6]}-{written[6:8]}"
            payee = t.name if t.name is not None else (t.payee.name if t.payee is not None else None)
            currency = t.currency.cursym if t.currency is not None else s.curdef
            out.append(("txn", date, payee, t.memo or "", account, str(t.trnamt), currency))
        b = s.ledgerbal
        out.append(("balance", None, account, str(b.balamt), s.curdef, b.dtasof))
    # each balance's written date: the raw DTASOF in document order
    asofs = [el.text for el in tree.getroot().iter("DTASOF")]
    j = 0
    for k, e in enumerate(out):
        if e[0] == "balance":
            w = asofs[j]
            j += 1
            from datetime import date as Date

            day = Date(int(w[:4]), int(w[4:6]), int(w[6:8])) + timedelta(days=1)
            out[k] = ("balance", day.isoformat(), e[2], e[3], e[4])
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
            problems.append(f"case {seed}: ofxtools read a file broken by {broken}")
        if code == 0:
            problems.append(f"case {seed}: adzuki read a file ofxtools refuses ({broken or 'not broken here'})")
    elif code != 0 or got != want:
        problems.append(f"case {seed}: entries differ (exit {code})\n--- ofxtools\n{want}\n--- adzuki\n{got}\n{err}")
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
