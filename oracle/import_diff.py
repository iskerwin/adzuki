"""`adzuki import` equals beangulp 0.2.0's `extract` with `CSVImporter`s (docs/import.md, M6b).

Each case is made from a seed: one to three made-up statements from fictional banks, and an import configuration
both tools read: adzuki reads the TOML, and here it is turned into `beangulp.importers.csvbase.Importer` classes
(columns, dialect, encoding, skipped lines, comments, order). The statements vary the delimiter, quoting, line
endings, date format, number format (thousands, decimal comma, a currency sign), header or numbered columns, joined
and defaulted text columns, balance, currency, tag, link and flag columns, blank and comment lines, a preamble, BOMs,
GB18030 and Latin-1, rows in either order. An existing ledger holds copies of some rows: dated up to three days
either side, amounts off by up to 6%, the other leg elided or named, so duplicates are marked at the window's and the
tolerance's edges. Some cases have a bad date or number in one statement.

beangulp's printed output and exit status must equal adzuki's. With `--write --force`, the entries adzuki writes
must be the ones beangulp's output doesn't comment out.

    uv run import_diff.py BINARY [CASES]
"""

from __future__ import annotations

import csv
import datetime as dt
import io
import random
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

WORDS = ["Coffee", "Rent", "Books", "Taxi", "Lunch", "Gym", "Salary", "Refund", "Fees", "Garden", "Music", "Tools"]
PAYEES = ["Corner Cafe", "Acme Ltd", "Bluebell Books", "Northwind", "Kestrel Taxis", "", "Fernhill Market"]
ODD = ['Say "hi"', "one, two", "two\nlines", " padded ", "semi;colon", "tab\there", "pipe|bar"]
CHINESE = ["咖啡", "房租", "工资", "超市"]
LATIN = ["Café", "Crème", "Müller", "Señor"]
FORMATS = ["%Y-%m-%d", "%d/%m/%Y", "%m/%d/%y", "%d.%m.%Y", "%b %d %Y", "%Y%m%d", "%d-%b-%y"]
ACCOUNTS = ["Assets:Fict:Checking", "Liabilities:Fict:Card", "Assets:Fict:Savings"]


def toml_value(v: object) -> str:
    if isinstance(v, bool):
        return "true" if v else "false"
    if isinstance(v, int):
        return str(v)
    if isinstance(v, str):
        return '"' + v.replace("\\", "\\\\").replace('"', '\\"').replace("\t", "\\t") + '"'
    if isinstance(v, list):
        return "[" + ", ".join(toml_value(x) for x in v) + "]"
    if isinstance(v, dict):
        return "{ " + ", ".join(f"{k} = {toml_value(x)}" for k, x in v.items()) + " }"
    raise TypeError(v)


def number_text(n: float, style: str) -> str:
    s = f"{n:.2f}"
    if style == "plain":
        return s
    sign, body = ("-", s[1:]) if s.startswith("-") else ("", s)
    whole, frac = body.split(".")
    grouped = f"{int(whole):,}"
    if style == "thousands":
        return f"{sign}{grouped}.{frac}"
    if style == "comma":
        return f"{sign}{grouped.replace(',', '.')},{frac}"
    return f"{sign}£{body}"  # "sign"


SUBS = {
    "plain": [],
    "thousands": [[",", ""]],
    "comma": [["\\.", ""], [",", "."]],
    "sign": [["£", ""]],
}


def statement(rng: random.Random, k: int, account: str, descending: bool | None):
    """A statement's importer (a dict for TOML), file name, bytes and rows (date, amount, payee)."""
    encoding = rng.choice(["utf8", "utf8", "utf-8-sig", "gb18030", "latin-1"])
    delimiter = rng.choice([",", ",", ";", "\t", "|"])
    quote = rng.choice(['"', '"', "'"])
    header = rng.random() < 0.8
    fmt = rng.choice(FORMATS)
    style = rng.choice(list(SUBS))
    words = WORDS + (CHINESE if encoding == "gb18030" else LATIN if encoding == "latin-1" else []) + ODD
    names = ["Date", "Payee", "Description", "Memo", "Amount"]
    extra = [c for c in ["Balance", "Currency", "Tag", "Link", "Flag"] if rng.random() < 0.3]
    cols = names + extra
    rng.shuffle(cols)
    n = rng.randint(1, 14)
    start = dt.date(2024, 1, 1) + dt.timedelta(days=rng.randint(0, 40))
    days = sorted(start + dt.timedelta(days=rng.randint(0, 20)) for _ in range(n))
    if descending:
        days.reverse()
    elif descending is None:
        rng.shuffle(days)
    rows, data = [], []
    for day in days:
        amount = rng.choice([0.0, round(rng.uniform(-3000, 3000), 2), round(rng.uniform(-50, 50), 2)])
        payee = rng.choice(PAYEES)
        cell = {
            "Date": day.strftime(fmt),
            "Payee": payee,
            "Description": rng.choice(words),
            "Memo": rng.choice(["", "", rng.choice(words)]),
            "Amount": number_text(amount, style),
            "Balance": number_text(round(rng.uniform(-9000, 9000), 2), style),
            "Currency": rng.choice(["EUR", "EUR", "GBP"]),
            "Tag": rng.choice(["", "trip", "home"]),
            "Link": rng.choice(["", "ref-1", "ref-2"]),
            "Flag": rng.choice(["*", "*", "!"]),
        }
        if "Currency" not in cols:
            cell["Currency"] = "EUR"
        rows.append([cell[c] for c in cols])
        data.append((day, f"{amount:.2f}", cell["Currency"]))
    bad = rng.random() < 0.06
    if bad and rows:
        rows[rng.randrange(len(rows))][cols.index(rng.choice(["Date", "Amount"]))] = "n/a"

    out = io.StringIO()
    w = csv.writer(
        out,
        delimiter=delimiter,
        quotechar=quote,
        quoting=rng.choice([csv.QUOTE_MINIMAL, csv.QUOTE_MINIMAL, csv.QUOTE_ALL]),
        lineterminator=rng.choice(["\n", "\r\n"]),
    )
    if header:
        w.writerow([f" {c} " if rng.random() < 0.2 else c for c in cols])
    for r in rows:
        w.writerow(r)
    lines = out.getvalue().splitlines(keepends=True)
    comments = rng.choice(["#", "#", ""])
    body = []
    for i, line in enumerate(lines):
        body.append(line)
        if i and rng.random() < 0.08:
            body.append("\n")
        if comments and i and rng.random() < 0.08:
            body.append("# a note\n")
    skip = rng.choice([0, 0, 2])
    text = "".join(["Fictional Bank statement\n", "Account 0000\n"][:skip] + body)
    raw = text.encode("utf-8" if encoding.startswith("utf") else encoding)
    if encoding == "utf-8-sig":
        raw = b"\xef\xbb\xbf" + raw

    def col(name: str):
        return name if header and rng.random() < 0.8 else cols.index(name)

    columns: dict[str, object] = {
        "date": {"column": col("Date"), "format": fmt},
        "amount": {"column": col("Amount"), "subs": SUBS[style]},
    }
    if rng.random() < 0.5:
        columns["narration"] = {"columns": [col("Description"), col("Memo")], "sep": rng.choice([" ", " | "])}
    else:
        columns["narration"] = col("Description")
    if rng.random() < 0.7:
        columns["payee"] = {"column": col("Payee"), "default": "Unknown"} if rng.random() < 0.4 else col("Payee")
    for name in extra:
        key = name.lower()
        if key == "balance":
            columns[key] = {"column": col(name), "subs": SUBS[style]}
        else:
            columns[key] = col(name)
    importer = {
        "name": f"fict{k}",
        "files": f"stmt{k}-*.csv",
        "account": account,
        "currency": "EUR",
        "encoding": encoding,
        "skip_lines": skip,
        "header": header,
        "delimiter": delimiter,
        "quote": quote,
        "comments": comments,
    }
    if descending is not None and rng.random() < 0.5:
        importer["order"] = "descending" if descending else "ascending"
    importer["columns"] = columns
    return importer, f"stmt{k}-{rng.randint(100, 999)}.csv", raw, data, bad


def existing(rng: random.Random, data: list[tuple[dt.date, str, str, str]]) -> str:
    """A ledger with copies of some statement rows, near the window's and the tolerance's edges."""
    out = ['option "operating_currency" "EUR"\n']
    for a in ACCOUNTS + ["Expenses:Misc", "Income:Misc"]:
        out.append(f"2023-12-01 open {a}\n")
    for day, amount, ccy, account in data:
        if rng.random() > 0.5:
            continue
        shifted = day + dt.timedelta(days=rng.choice([-3, -2, -1, 0, 0, 1, 2, 3]))
        factor = rng.choice(["1", "1", "1.04", "1.06", "0.96", "-1"])
        n = (float(amount) * float(factor)) if amount != "0.00" else 0.0
        other = rng.choice(["Expenses:Misc", "Income:Misc"])
        if rng.random() < 0.3:
            # the statement's leg elided: booking fills it in, and beangulp leaves a filled-in posting out
            out.append(f'{shifted} * "Copy"\n  {other}  {-n:.2f} {ccy}\n  {account}\n')
        else:
            out.append(f'{shifted} * "Copy"\n  {account}  {n:.2f} {ccy}\n  {other}\n')
        # what --write must leave as it is: blank lines, comments, unusual spacing
        out.append(rng.choice(["", "\n", "\n\n", "; kept as written\n", "\n;   odd   spacing\n\n"]))
    return "".join(out)


def make(seed: int, root: Path):
    rng = random.Random(seed)
    root.mkdir(parents=True)
    importers, files, data, bad = [], [], [], False
    # one direction per importer's account, as beangulp keeps the first file's inferred order on the importer
    for k in range(rng.randint(1, 3)):
        account = rng.choice(ACCOUNTS)
        imp, name, raw, rows, b = statement(rng, k, account, rng.choice([False, True, None]))
        importers.append(imp)
        (root / name).write_bytes(raw)
        files.append(str(root / name))
        data += [(d, a, c, account) for d, a, c in rows]
        bad |= b
    config = "".join(
        "[[importer]]\n"
        + "".join(f"{k} = {toml_value(v)}\n" for k, v in imp.items() if k != "columns")
        + "[importer.columns]\n"
        + "".join(f"{k} = {toml_value(v)}\n" for k, v in imp["columns"].items())
        + "\n"
        for imp in importers
    )
    (root / "import.toml").write_text(config)
    (root / "main.bean").write_text(existing(rng, data))
    return files, bad


def run_bean(config: str, args: list[str]) -> None:
    """beangulp's CLI with `CSVImporter`s built from the TOML."""
    import fnmatch
    import tomllib

    import beangulp
    from beangulp.importers import csvbase

    def text(spec):
        if isinstance(spec, (int, str)):
            return csvbase.Column(spec)
        if "columns" in spec:
            return csvbase.Columns(*spec["columns"], sep=spec.get("sep", " "))
        return csvbase.Column(spec["column"], default=spec.get("default"))

    importers = []
    for c in tomllib.loads(Path(config).read_text())["importer"]:
        cols = c["columns"]
        dialect = type("D", (csv.excel,), {"delimiter": c.get("delimiter", ","), "quotechar": c.get("quote", '"')})
        attrs = {
            "encoding": c.get("encoding", "utf8"),
            "skiplines": c.get("skip_lines", 0),
            "names": c.get("header", True),
            "dialect": dialect,
            "comments": c.get("comments", "#"),
            "order": {None: None, "ascending": csvbase.Order.ASCENDING, "descending": csvbase.Order.DESCENDING}[
                c.get("order")
            ],
            "date": csvbase.Date(cols["date"]["column"], cols["date"].get("format", "%Y-%m-%d")),
            "amount": csvbase.Amount(cols["amount"]["column"], subs=dict(cols["amount"].get("subs", []))),
            "narration": text(cols["narration"]),
            "identify": (lambda pat: lambda self, path: fnmatch.fnmatchcase(Path(path).name, pat))(c["files"]),
            "name": property((lambda n: lambda self: n)(c["name"])),
        }
        if "balance" in cols:
            attrs["balance"] = csvbase.Amount(cols["balance"]["column"], subs=dict(cols["balance"].get("subs", [])))
        for key in ["payee", "account", "currency", "flag", "tag", "link"]:
            if key in cols:
                attrs[key] = text(cols[key])
        cls = csvbase.CSVMeta("Fict", (csvbase.Importer,), attrs)
        importers.append(cls(c["account"], c["currency"], c.get("flag", "*")))
    beangulp.Ingest(importers).cli.main(args=args, prog_name="beangulp")


def entries_text(text: str | None = None, path: str | None = None) -> list[str]:
    """The transactions and balances of a Beancount text or ledger file, as Beancount's printer writes them."""
    from beancount import loader
    from beancount.parser import printer

    entries, _, _ = loader.load_string(text) if path is None else loader.load_file(path)
    # a balance's diff depends on the ledger it's loaded with
    return [
        printer.format_entry(e._replace(diff_amount=None) if type(e).__name__ == "Balance" else e)
        for e in entries
        if type(e).__name__ in ("Transaction", "Balance")
    ]


def only_inserted(old: str, new: str) -> bool:
    """`new` is `old` with lines inserted: every old line kept, in order."""
    import difflib

    ops = difflib.SequenceMatcher(None, old.splitlines(True), new.splitlines(True), autojunk=False).get_opcodes()
    return all(tag in ("equal", "insert") for tag, *_ in ops)


def one(binary: str, seed: int, base: Path) -> tuple[int, list[str], int, int]:
    root = base / f"case{seed}"
    files, bad = make(seed, root)
    config, ledger = str(root / "import.toml"), str(root / "main.bean")
    use_ledger = seed % 4 != 0
    tail = ["-e", ledger] if use_ledger else []
    bean = subprocess.run(
        [sys.executable, __file__, "--run-bean", config, "extract", *tail, *files], capture_output=True, text=True
    )
    ours = subprocess.run([binary, "import", "-c", config, *tail, *files], capture_output=True, text=True)
    problems = []
    if bean.stdout != ours.stdout or (bean.returncode == 0) != (ours.returncode == 0):
        problems.append(
            f"case {seed}: output differs (exit {bean.returncode} vs {ours.returncode})\n"
            f"--- beangulp\n{bean.stdout}{bean.stderr[-2000:]}\n--- adzuki\n{ours.stdout}{ours.stderr}"
        )
    written = 0
    if use_ledger and not problems:
        # half the cases write into the main file itself, half into a new file the main file then includes
        target = root / ("main.bean" if seed % 2 else "imported.bean")
        before_files = {p: p.read_text() for p in (root / "main.bean", target) if p.exists()}
        before = entries_text(path=ledger)
        w = subprocess.run(
            [binary, "import", "-c", config, "-e", ledger, "--write", target.name, "--force", *files],
            capture_output=True,
            text=True,
        )
        want = entries_text("".join(line for line in bean.stdout.splitlines(keepends=True) if not line.startswith(";")))
        after = entries_text(path=ledger)
        if sorted(after) != sorted(before + want):
            problems.append(f"case {seed}: the ledger after --write isn't the old one plus\n{''.join(want)}\n{w.stderr}")
        for p, text in before_files.items():
            if not only_inserted(text, p.read_text()):
                problems.append(f"case {seed}: --write changed bytes of {p.name}, not only inserted")
        written = len(want)
    return int(bad), problems, written, bean.stdout.count("; duplicate of ")


def main() -> int:
    if len(sys.argv) > 2 and sys.argv[1] == "--run-bean":
        run_bean(sys.argv[2], sys.argv[3:])
        return 0
    binary = str(Path(sys.argv[1]).resolve())
    cases = int(sys.argv[2]) if len(sys.argv) > 2 else 300
    with tempfile.TemporaryDirectory() as tmp:
        base = Path(tmp).resolve()
        with ThreadPoolExecutor(8) as pool:
            results = list(pool.map(lambda s: one(binary, s, base), range(cases)))
    problems = [p for _, ps, _, _ in results for p in ps]
    for p in problems[:5]:
        print(p)
    bad = sum(r[0] for r in results)
    written = sum(r[2] for r in results)
    dups = sum(r[3] for r in results)
    print(f"{cases} cases, {len(problems)} differ; {bad} with a bad row, {dups} duplicates marked; --write wrote {written} entries")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
