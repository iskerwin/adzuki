"""`adzuki import` equals beangulp 0.2.0's `extract` with `CSVImporter`s (docs/import.md, M6b).

Each case is made from a seed: one to three made-up statements from fictional banks, and an import configuration
both tools read: adzuki reads the TOML, and here it is turned into `beangulp.importers.csvbase.Importer` classes
(columns, dialect, encoding, skipped lines, comments, order). The statements vary the delimiter, quoting, line
endings, date format, number format (thousands, decimal comma, a currency sign), header or numbered columns, joined
and defaulted text columns, balance, currency, tag, link and flag columns, blank and comment lines, a preamble, BOMs,
GB18030 and Latin-1, rows in either order. An existing ledger holds copies of some rows: dated up to three days
either side, amounts off by up to 6%, the other leg elided or named, so duplicates are marked at the window's and the
tolerance's edges. Some cases have a bad date or number in one statement.

Half the cases add rules (`[[rule]]`): beangulp has none, so here they are a beangulp hook written from their
description in `crates/adzuki-import/src/rules.rs`, run where beangulp runs hooks, after duplicates are marked.

beangulp's printed output and exit status must equal adzuki's. With `--write --force`, the entries adzuki writes
must be the ones beangulp's output doesn't comment out. Rava's import page (docs/rava.md), given the same statements on
a copy of the ledger, must write the same bytes.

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
    extra = [c for c in ["Balance", "Currency", "Tag", "Link", "Flag", "Account"] if rng.random() < 0.3]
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
        # multiples of 0.21 can be divided by 1.05 exactly, for the tolerance's edge both ways
        amount = rng.choice(
            [0.0, round(rng.uniform(-3000, 3000), 2), round(rng.uniform(-50, 50), 2), rng.randint(-300, 300) * 0.21]
        )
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
            "Account": rng.choice(ACCOUNTS),
        }
        if "Currency" not in cols:
            cell["Currency"] = "EUR"
        rows.append([cell[c] for c in cols])
        data.append((day, f"{amount:.2f}", cell["Currency"], cell["Account"] if "Account" in cols else account))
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
    """A ledger with copies of some statement rows, near the window's and the tolerance's edges: amounts exactly 5%
    off either way (computed in decimal, so the ratio is exactly 1.05 or its inverse), and 4% and 6% off."""
    from decimal import Decimal
    out = ['option "operating_currency" "EUR"\n']
    for a in ACCOUNTS + ["Expenses:Misc", "Income:Misc"]:
        out.append(f"2023-12-01 open {a}\n")
    # for Rava's import page
    out += [f'2023-12-01 custom "fava-option" "{k}" "{v}"\n' for k, v in (("import-config", "import.toml"), ("import-dirs", "."))]
    for day, amount, ccy, account in data:
        if rng.random() > 0.5:
            continue
        shifted = day + dt.timedelta(days=rng.choice([-3, -2, -1, 0, 0, 1, 2, 3]))
        amt = Decimal(amount)
        factor = rng.choice(["1", "1", "1.04", "1.06", "0.96", "-1", "1.05", "1/1.05"])
        if factor == "1/1.05" and (amt / Decimal("1.05")) * Decimal("1.05") == amt:
            n = amt / Decimal("1.05")
        elif factor in ("1.05", "1/1.05"):
            n = amt * Decimal("1.05")
        else:
            n = (amt * Decimal(factor)).quantize(Decimal("0.01"))
        other = rng.choice(["Expenses:Misc", "Income:Misc"])
        if rng.random() < 0.3:
            # the statement's leg elided: booking fills it in, and beangulp leaves a filled-in posting out
            out.append(f'{shifted} * "Copy"\n  {other}  {-n} {ccy}\n  {account}\n')
        else:
            out.append(f'{shifted} * "Copy"\n  {account}  {n} {ccy}\n  {other}\n')
        # what --write must leave as it is: blank lines, comments, unusual spacing
        out.append(rng.choice(["", "\n", "\n\n", "; kept as written\n", "\n;   odd   spacing\n\n"]))
    return "".join(out)


RULE_ACCOUNTS = ["Expenses:Fict:Food", "Expenses:Fict:Travel", "Income:Fict:Pay", "Expenses:Fict:Other"]
# patterns Rust's regex and Python's re read alike
PATTERNS = ["(?i)coffee", "^Rent", "Taxi|Lunch", "s$", "工资", "Café", "o", "(?i)^[a-m]", "Acme|North", "^$"]


def rules(seed: int, importers: list[str]) -> str:
    """Half the cases: one to five rules, some for one importer, the last sometimes a fallback. A generator of its
    own, so the statements stay those of the seed before rules existed."""
    rng = random.Random(seed * 7919 + 1)
    if rng.random() < 0.5:
        return ""
    out = []
    for n in range(rng.randint(1, 5)):
        rule: dict[str, object] = {}
        if rng.random() < 0.3:
            rule["importer"] = rng.choice(importers)
        when: dict[str, object] = {}
        fallback = n > 0 and rng.random() < 0.2
        if not fallback:
            if rng.random() < 0.6:
                when["narration"] = rng.choice(PATTERNS)
            if rng.random() < 0.3:
                when["payee"] = rng.choice(PATTERNS)
            if rng.random() < 0.2:
                when["account"] = rng.choice(ACCOUNTS)
            if rng.random() < 0.1:
                when["currency"] = rng.choice(["EUR", "USD"])
            for bound in ("min", "max"):
                if rng.random() < 0.3:
                    when[bound] = rng.choice(["-50", "0", "0.00", "12.6", "-1000.5", "250"])
        se: dict[str, object] = {}
        while not se:
            if rng.random() < 0.7:
                se["account"] = rng.choice(RULE_ACCOUNTS)
            if rng.random() < 0.3:
                se["payee"] = rng.choice(["Fict Payee", 'Say "hi"', "超市"])
            if rng.random() < 0.2:
                se["narration"] = rng.choice(["Ruled", "规则"])
            if rng.random() < 0.2:
                se["flag"] = rng.choice(["!", "*"])
            if rng.random() < 0.3:
                se["tags"] = rng.sample(["ruled", "fict", "x-1"], rng.randint(1, 2))
            if rng.random() < 0.2:
                se["links"] = ["ruled-link"]
        text = "[[rule]]\n" + "".join(f"{k} = {toml_value(v)}\n" for k, v in rule.items())
        if when:
            text += f"when = {toml_value(when)}\n"
        text += f"set = {toml_value(se)}\n"
        out.append(text)
        if fallback:
            break
    return "\n".join(out)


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
        data += rows
        bad |= b
    config = "".join(
        "[[importer]]\n"
        + "".join(f"{k} = {toml_value(v)}\n" for k, v in imp.items() if k != "columns")
        + "[importer.columns]\n"
        + "".join(f"{k} = {toml_value(v)}\n" for k, v in imp["columns"].items())
        + "\n"
        for imp in importers
    )
    config += rules(seed, [imp["name"] for imp in importers])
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

    loaded = tomllib.loads(Path(config).read_text())
    importers = []
    for c in loaded["importer"]:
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
    beangulp.Ingest(importers, hooks=[rules_hook(loaded.get("rule", []))]).cli.main(args=args, prog_name="beangulp")


def rules_hook(rules: list[dict]):
    """The rules as a beangulp hook, from their description: the first rule whose `when` holds (narration and payee
    searched as regular expressions, a missing payee as ""; account and currency equal to the first posting's; min and
    max bounding its number, both included) applies its `set` (payee, narration, flag replaced; tags and links added;
    `account` appended as a posting with no amount); a rule's `importer` limits it to that importer's entries."""
    import re
    from decimal import Decimal

    from beancount.core import data

    def holds(rule, importer, e) -> bool:
        if not isinstance(e, data.Transaction):
            return False
        w = rule.get("when", {})
        if "importer" in rule and rule["importer"] != importer.name:
            return False
        if "narration" in w and not re.search(w["narration"], e.narration):
            return False
        if "payee" in w and not re.search(w["payee"], e.payee or ""):
            return False
        p = e.postings[0]
        if "account" in w and w["account"] != p.account:
            return False
        if "currency" in w and w["currency"] != p.units.currency:
            return False
        if "min" in w and p.units.number < Decimal(w["min"]):
            return False
        if "max" in w and p.units.number > Decimal(w["max"]):
            return False
        return True

    def apply(rule, e):
        s = rule["set"]
        e = e._replace(
            payee=s.get("payee", e.payee),
            narration=s.get("narration", e.narration),
            flag=s.get("flag", e.flag),
            tags=frozenset(e.tags | set(s.get("tags", []))),
            links=frozenset(e.links | set(s.get("links", []))),
        )
        if "account" in s:
            e = e._replace(postings=[*e.postings, data.Posting(s["account"], None, None, None, None, None)])
        return e

    def hook(extracted, existing):
        out = []
        for filename, entries, account, importer in extracted:
            ruled = []
            for e in entries:
                rule = next((r for r in rules if holds(r, importer, e)), None)
                ruled.append(apply(rule, e) if rule else e)
            out.append((filename, ruled, account, importer))
        return out

    return hook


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


def one(binary: str, seed: int, base: Path) -> tuple[int, list[str], int, int, int]:
    # a third of the cases under a symbolic link to the folder (click resolves it; adzuki must too)
    root = base / ("link" if seed % 3 == 2 else "real") / f"case{seed}"
    files, bad = make(seed, base / "real" / f"case{seed}")
    config, ledger = str(root / "import.toml"), str(root / "main.bean")
    use_ledger = seed % 4 != 0
    tail = ["-e", ledger] if use_ledger else []
    args = [str(root)] if seed % 5 == 3 else [str(root / Path(f).name) for f in files]
    # some cases name a statement or a ledger that isn't there: usage, nothing printed
    missing = seed % 17 == 5 or (use_ledger and seed % 17 == 11)
    if seed % 17 == 5:
        args.append(str(root / "stmt9-000.csv"))
    elif missing:
        tail = ["-e", str(root / "missing.bean")]
    bean = subprocess.run(
        [sys.executable, __file__, "--run-bean", config, "extract", *tail, *args], capture_output=True, text=True
    )
    ours = subprocess.run([binary, "import", "-c", config, *tail, *args], capture_output=True, text=True)
    problems = []
    same_exit = bean.returncode == ours.returncode if missing else (bean.returncode == 0) == (ours.returncode == 0)
    if bean.stdout != ours.stdout or not same_exit:
        problems.append(
            f"case {seed}: output differs (exit {bean.returncode} vs {ours.returncode})\n"
            f"--- beangulp\n{bean.stdout}{bean.stderr[-2000:]}\n--- adzuki\n{ours.stdout}{ours.stderr}"
        )
    if missing and bean.returncode != 2:
        problems.append(f"case {seed}: beangulp exited {bean.returncode} on a missing path")
    written = 0
    if use_ledger and not missing and not problems:
        # half the cases write into the main file itself, half into a new file the main file then includes
        target = root / ("main.bean" if seed % 2 else "imported.bean")
        before_files = {p: p.read_text() for p in (root / "main.bean", target) if p.exists()}
        before = entries_text(path=ledger)
        reviewed = by_rava(binary, root, args, seed) if target.name == "main.bean" else None
        w = subprocess.run(
            [binary, "import", "-c", config, "-e", ledger, "--write", target.name, "--force", *args],
            capture_output=True,
            text=True,
        )
        # a statement that couldn't be read stops the writing; so does having nothing to write
        accepted = "".join(line for line in bean.stdout.splitlines(keepends=True) if not line.startswith(";"))
        want = entries_text(accepted) if bean.returncode == 0 else []
        after = entries_text(path=ledger)
        if sorted(after) != sorted(before + want):
            problems.append(f"case {seed}: the ledger after --write isn't the old one plus\n{''.join(want)}\n{w.stderr}")
        for p, text in before_files.items():
            if not only_inserted(text, p.read_text()):
                problems.append(f"case {seed}: --write changed bytes of {p.name}, not only inserted")
        if not want and (not target.exists() and target.name == "main.bean" or target.exists() != (target in before_files)):
            problems.append(f"case {seed}: --write with nothing to write made {target.name}")
        if not want and (root / "main.bean").read_text() != before_files[root / "main.bean"]:
            problems.append(f"case {seed}: --write with nothing to write changed main.bean")
        if reviewed is not None and reviewed != (root / "main.bean").read_bytes():
            problems.append(f"case {seed}: Rava's import page and --write leave different ledgers\n{reviewed.decode()}")
        written = len(want)
    ruled = sum(bean.stdout.count(f"  {a}\n") for a in RULE_ACCOUNTS)
    return int(bad), problems, written, bean.stdout.count("; duplicate of "), ruled


def by_rava(binary: str, root: Path, args: list[str], seed: int) -> bytes:
    """The main file after the entries Rava proposes, the duplicates left out, are sent as its page sends them."""
    import html
    import json
    import re
    import shutil
    import urllib.error
    import urllib.parse
    import urllib.request

    copy = root.parent.resolve() / f"rava{seed}"
    shutil.copytree(root, copy)
    main = copy / "main.bean"
    server = subprocess.Popen([binary, "serve", str(main), "--port", "0"], stdout=subprocess.PIPE, text=True)
    try:
        base = server.stdout.readline().strip().rstrip("/")
        at = urllib.request.build_opener(urllib.request.ProxyHandler({}))
        files = sorted(copy.rglob("*.csv")) if args == [str(root)] else [copy / Path(a).name for a in args]
        page = at.open(f"{base}/import/?" + urllib.parse.urlencode([("file", str(f)) for f in files])).read().decode()
        entries = [
            html.unescape(re.search(r"<textarea[^>]*>(.*?)</textarea>", b, re.S)[1])
            for b in re.findall(r'<tbody class="".*?</tbody>', page, re.S)
        ]
        if entries:
            body = json.dumps({"entries": entries, "file": str(main), "force": True}).encode()
            token = re.search(r'data-token="(\w+)"', page)[1]
            headers = {"X-Rava-Token": token, "Origin": base}
            try:
                at.open(urllib.request.Request(f"{base}/edit/import", body, headers))
            except urllib.error.HTTPError as e:
                return f"{e.code}: {e.read().decode()}".encode()
        return main.read_bytes()
    finally:
        server.kill()
        server.wait()
        shutil.rmtree(copy)


def codec(binary: str, base: Path, encoding: str) -> list[str]:
    """Every code of a Chinese codec: one statement holding each code Python decodes (all two-byte codes, the
    four-byte ones for the Basic Multilingual Plane, a sample above it), and a statement for each two-byte code it
    refuses and for samples of the four-byte and single bytes it refuses."""
    root = base / f"codec-{encoding}"
    root.mkdir()
    (root / "import.toml").write_text(
        f'[[importer]]\nname = "gb"\nfiles = "gb-*.csv"\naccount = "Assets:Fict:Checking"\ncurrency = "EUR"\n'
        f'encoding = "{encoding}"\n[importer.columns]\ndate = {{ column = "D" }}\namount = {{ column = "A" }}\n'
        f'narration = "N"\n'
    )
    two = [bytes([a, b]) for a in range(0x81, 0xFF) for b in range(0x40, 0xFF) if b != 0x7F]
    def four(n: int) -> bytes:
        return bytes([0x81 + n // 12600, 0x30 + n // 1260 % 10, 0x81 + n // 10 % 126, 0x30 + n % 10])
    rng = random.Random(1)
    # the BMP's four-byte range, and around the supplementary range's ends and the gaps
    picks = list(range(0, 39420 + 5)) + [189000 + i for i in range(-3, 3)] + [1237575 + i for i in range(-3, 3)]
    picks += [rng.randrange(189000, 1237576) for _ in range(20000)] + [rng.randrange(39420, 189000) for _ in range(40)]
    picks += [1587599]
    codes = two + [four(n) for n in picks] + [b"\x80", b"\xff", b"\x81", b"\x81\x7f", b"\x81\x30\x81", b"\x81\x30"]
    good, bad = [], []
    for c in codes:
        try:
            c.decode(encoding)
            good.append(c)
        except UnicodeDecodeError:
            bad.append(c)
    head = b"D,A,N\n"
    rows = [b"2024-01-01,1.00," + b"".join(good[i : i + 300]) + b"\n" for i in range(0, len(good), 300)]
    (root / "gb-all.csv").write_bytes(head + b"".join(rows))
    for c in bad:
        (root / f"gb-x{c.hex()}.csv").write_bytes(head + b"2024-01-01,1.00,a" + c + b"\n")
    args = ["-c", str(root / "import.toml"), str(root)]
    bean = subprocess.run([sys.executable, __file__, "--run-bean", *args[1:2], "extract", *args[2:]], capture_output=True)
    ours = subprocess.run([binary, "import", *args], capture_output=True)
    if bean.stdout != ours.stdout or bean.returncode != ours.returncode:
        a, b = bean.stdout.decode(), ours.stdout.decode()
        at = next((i for i, (x, y) in enumerate(zip(a, b)) if x != y), min(len(a), len(b)))
        return [f"codec {encoding}: output differs at {at}: {a[at - 80 : at + 80]!r} vs {b[at - 80 : at + 80]!r} "
                f"(exit {bean.returncode} vs {ours.returncode}; {len(good)} codes decoded, {len(bad)} refused)"]
    return []


def nothing(binary: str, base: Path) -> list[str]:
    """A statement the ledger already holds, every row: beangulp proposes only duplicates, so `--write` must leave
    the main file as it is and make no new file."""
    root = base / "nothing"
    root.mkdir()
    (root / "import.toml").write_text(
        '[[importer]]\nname = "n"\nfiles = "n-*.csv"\naccount = "Assets:Fict:Checking"\ncurrency = "EUR"\n'
        '[importer.columns]\ndate = { column = "D" }\namount = { column = "A" }\nnarration = "N"\n'
    )
    rows = [("2024-01-02", "-12.60", "Fict cafe"), ("2024-01-05", "1000.00", "Fict pay"), ("2024-01-09", "-4.20", "x")]
    (root / "n-1.csv").write_text("D,A,N\n" + "".join(f"{d},{a},{n}\n" for d, a, n in rows))
    ledger = "2024-01-01 open Assets:Fict:Checking EUR\n2024-01-01 open Expenses:Fict EUR\n\n" + "".join(
        f'{d} * "{n}"\n  Assets:Fict:Checking  {a} EUR\n  Expenses:Fict\n\n' for d, a, n in rows
    )
    (root / "main.bean").write_text(ledger)
    args = ["-c", str(root / "import.toml"), "-e", str(root / "main.bean"), str(root / "n-1.csv")]
    bean = subprocess.run([sys.executable, __file__, "--run-bean", args[1], "extract", *args[2:]], capture_output=True,
                          text=True)
    problems = []
    if bean.returncode != 0 or bean.stdout.count("; duplicate of ") != len(rows):
        problems.append(f"nothing: beangulp didn't mark every row a duplicate\n{bean.stdout}{bean.stderr}")
    for target in ("imported.bean", "main.bean"):
        w = subprocess.run([binary, "import", *args, "--write", target, "--force"], capture_output=True, text=True)
        if w.returncode != 0 or (root / "main.bean").read_text() != ledger or (root / "imported.bean").exists():
            problems.append(f"nothing: --write {target} with only duplicates changed the ledger (exit {w.returncode})"
                            f"\n{w.stderr}")
    return problems


def main() -> int:
    if len(sys.argv) > 2 and sys.argv[1] == "--run-bean":
        run_bean(sys.argv[2], sys.argv[3:])
        return 0
    binary = str(Path(sys.argv[1]).resolve())
    cases = int(sys.argv[2]) if len(sys.argv) > 2 else 300
    with tempfile.TemporaryDirectory() as tmp:
        base = Path(tmp).resolve()
        (base / "real").mkdir()
        (base / "link").symlink_to(base / "real")
        with ThreadPoolExecutor(8) as pool:
            results = list(pool.map(lambda s: one(binary, s, base), range(cases)))
            codecs = list(pool.map(lambda e: codec(binary, base, e), ["gbk", "gb18030"]))
        codecs.append(nothing(binary, base))
    problems = [p for _, ps, _, _, _ in results for p in ps] + [p for ps in codecs for p in ps]
    for p in problems[:5]:
        print(p)
    bad = sum(r[0] for r in results)
    written = sum(r[2] for r in results)
    dups = sum(r[3] for r in results)
    ruled = sum(r[4] for r in results)
    print(
        f"{cases} cases, {len(problems)} differ; {bad} with a bad row, {dups} duplicates marked, {ruled} other postings"
        f" from rules; --write wrote {written} entries"
    )
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
