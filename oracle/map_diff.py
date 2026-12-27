"""Check that a CSV statement or a workbook no importer takes is read as it was made: what Rava guesses of its layout and columns, the
importer it writes, and the entries that makes.

  uv run map_diff.py ADZUKI [CASES] [--seed N]

Each case is one fictional statement: its entries are made first, then written down in a random layout (encoding,
delimiter, lines above the names and below the rows, days, signs, separators). The page's guesses are taken as they
are, but for a day that could be read two ways. Of a workbook, some cells hold numbers and days, some their text; the entries on the review page, read by Beancount, are those made.
"""

from __future__ import annotations

import argparse
import csv
import datetime
import html
import io
import random
import re
import sys
import tempfile
import urllib.parse
from concurrent.futures import ThreadPoolExecutor
from decimal import Decimal
from pathlib import Path

import openpyxl
from beancount.core import data
from beancount.parser import parser

from shared_diff import Rava

DAYS = ["%Y-%m-%d", "%Y/%m/%d", "%Y%m%d", "%Y年%m月%d日", "%d/%m/%Y", "%m/%d/%Y", "%d.%m.%Y", "%d %b %Y", "%d-%m-%Y", "%d/%m/%y"]
TIMES = ["", "", " %H:%M:%S", " %H:%M"]
WORDS = {
    "zh": {"date": ["交易时间", "日期", "记账日期"], "payee": ["交易对方", "商户名称", "对方户名"], "text": ["商品说明", "摘要", "备注"], "amount": ["金额", "交易金额(元)", "金额（人民币）"], "out": ["支出", "支出金额", "借方发生额"], "in": ["收入", "收入金额", "贷方发生额"], "way": ["收/支", "收支类型"], "balance": ["余额", "账户余额"], "currency": ["币种"], "other": ["交易单号", "交易状态", "对方账号"]},
    "en": {"date": ["Date", "Transaction Date"], "payee": ["Payee", "Merchant", "Counterparty name"], "text": ["Description", "Memo", "Details"], "amount": ["Amount", "Amount (EUR)"], "out": ["Paid out", "Debit", "Withdrawal"], "in": ["Paid in", "Credit", "Deposit"], "way": ["Type", "Debit/Credit"], "balance": ["Balance"], "currency": ["Currency"], "other": ["Reference no.", "Status", "Account number"]},
}
WAYS = {"zh": [("支出", "收入", "不计收支"), ("支", "收", "/"), ("转出", "转入", "其他")], "en": [("Debit", "Credit", "Pending"), ("DR", "CR", "--"), ("out", "in", "n/a")]}
PAYEES = {"zh": ["小馆", "地铁, 二号线", '书店"旧"', "房东", "公司"], "en": ["Corner Shop", "Metro, Line 2", 'The "Old" Books', "Landlord", "ACME"]}
TEXTS = {"zh": ["午饭", "车票", "十二月", "工资 12/2026", "转账", "收益发放", "支付宝提现"], "en": ["lunch", "ticket", "December", "salary 12/2026", "transfer", "credit card fee", "deposit slip"]}


def number(rng: random.Random, n: Decimal, style: str, sign: str) -> str:
    comma, space, mark = style
    text = f"{abs(n):,.2f}" if space != "0" else f"{abs(n):.2f}"
    if comma == ",":
        text = text.replace(",", "_").replace(".", ",").replace("_", ".")
    if n < 0:
        text = {"-": f"-{text}", "(": f"({text})", "t": f"{text}-", "u": f"−{text}"}[sign]
    return {"0": text, "¥": f"¥{text}", "c": f"{text} CNY"}[mark]


def workbook(rng: random.Random, above: list[str], names: list[str] | None, rows: list[dict], keys: list[str], days: list, shown: str | None, plain: list[dict], below: str | None) -> bytes:
    """The statement on one sheet of a workbook, perhaps after a cover and a hidden one."""
    book = openpyxl.Workbook()
    book.active.title = "Cover"
    book.active.append(["Made on", "Pages", 2])
    old = book.create_sheet("Old")
    old.append(["2020-01-01", "not this one", 5])
    old.sheet_state = "hidden"
    at = book.create_sheet("明细") if rng.random() < 0.5 else book.active
    if at is book.active:
        at.delete_rows(1)
    row, left = 1, rng.choice([0, 0, 2])

    def put(cells: list) -> None:
        nonlocal row
        for i, c in enumerate(cells):
            if c not in ("", None):
                at.cell(row, left + i + 1, c)
        row += 1

    for line in above:
        put([line])
    if names:
        put([n.replace("(", "\n(") for n in names])
    book.epoch = rng.choice([openpyxl.utils.datetime.WINDOWS_EPOCH, openpyxl.utils.datetime.CALENDAR_MAC_1904])
    numbers = rng.random() < 0.7
    for r, day, p in zip(rows, days, plain):
        cells = {**r, **{k: float(v) * (1 + rng.choice([0, 2**-52])) for k, v in p.items()}} if numbers else r
        put([day if k == "date" and shown else cells.get(k, "") for k in keys])
        if shown:
            at.cell(row - 1, left + keys.index("date") + 1).number_format = shown
        if rng.random() < 0.05:
            row += 1
    if below:
        put([below])
    out = io.BytesIO()
    book.save(out)
    return out.getvalue()


# how a workbook shows a day, and how it is then read
SHOWN = [("yyyy-mm-dd", "%Y-%m-%d"), ("m/d/yy", "%Y-%m-%d"), ('yyyy"年"m"月"d"日"', "%Y-%m-%d"), ("[$-409]d-mmm-yy;@", "%Y-%m-%d"), ("yyyy/m/d h:mm", "%Y-%m-%d %H:%M:%S"), ("yyyy-mm-dd hh:mm:ss", "%Y-%m-%d %H:%M:%S")]


def make(rng: random.Random, xlsx: bool = False) -> dict:
    lang = rng.choice(["zh", "en"])
    w = {k: rng.choice(v) for k, v in WORDS[lang].items()}
    n = rng.randrange(1, 25)
    day = datetime.datetime(2026, rng.randrange(1, 12), rng.randrange(1, 28), 9, 5, 7)
    kind = rng.choice(["signed", "sides", "way"])
    ways = rng.choice(WAYS[lang])
    # a word for the way alone tells the column only when both or one of them is there
    entries, rows, days, plain = [], [], [], []
    fmt = rng.choice(DAYS) + rng.choice(TIMES)
    has = {k: rng.random() < 0.7 for k in ("payee", "balance", "other", "currency")}
    style = (rng.choice([".", ".", ","]), rng.choice("0,"), rng.choice("00¥c"))
    sign = rng.choice("-(tu") if style[2] == "0" else "-"
    balance = Decimal(5000)
    tail = rng.choice(["", "\t"])
    for i in range(n):
        day += datetime.timedelta(days=rng.randrange(0, 9), minutes=rng.randrange(60))
        amount = Decimal(rng.randrange(1, 900000)) / 100 * rng.choice([-1, -1, 1])
        if kind == "signed" and i == 0:
            amount = -abs(amount)
        neither = kind == "way" and i > 0 and rng.random() < 0.15
        balance += 0 if neither else amount
        payee, text = rng.choice(PAYEES[lang]), rng.choice(TEXTS[lang])
        cells = {"date": day.strftime(fmt), "text": text}
        exact = {}
        if has["payee"]:
            cells["payee"] = payee
        if kind == "signed":
            cells["amount"] = number(rng, amount, style, sign)
            exact["amount"] = amount
        elif kind == "way":
            cells["amount"] = number(rng, abs(amount), style, sign)
            exact["amount"] = abs(amount)
            cells["way"] = ways[2] if neither else ways[0] if amount < 0 else ways[1]
        else:
            empty = "" if i % 2 or style[0] == "," else "0.00"
            one = number(rng, abs(amount), style, sign)
            cells["out"], cells["in"] = (one, empty) if amount < 0 else (empty, one)
            exact["out" if amount < 0 else "in"] = abs(amount)
            if empty:
                exact["in" if amount < 0 else "out"] = 0
        if has["balance"]:
            cells["balance"] = number(rng, balance, style, sign)
            exact["balance"] = balance
        if has["currency"]:
            cells["currency"] = "EUR"
        if has["other"]:
            # as some write it, so that a spreadsheet takes it for text
            cells["other"] = f"20261{rng.randrange(10**15):015d}{tail}"
        rows.append(cells)
        days.append(day)
        plain.append(exact)
        if not neither:
            entries.append((day.date(), payee if has["payee"] else None, text, amount, "EUR" if has["currency"] else "CNY"))
    keys = list(rows[0])
    rng.shuffle(keys)
    delimiter = rng.choice([",", ",", ";", "\t"])
    out = io.StringIO()
    end = rng.choice(["\n", "\r\n"])
    above = rng.choice([[], [], ["Statement", "Account: 6222 **** 1234", ""], ["# 账单 明细" if lang == "zh" else "# Export", "-" * 20]])
    out.write("".join(line + end for line in above))
    names = rng.random() < 0.9
    c = csv.writer(out, delimiter=delimiter, lineterminator=end)
    if names:
        c.writerow([w[k] for k in keys])
    c.writerows([r[k] for k in keys] for r in rows)
    below = rng.choice(["合计" if lang == "zh" else "Total", "-----"]) if rng.random() < 0.4 else None
    if below:
        out.write(below + delimiter * (len(keys) - 1) + end)
    if xlsx:
        shown, read = rng.choice(SHOWN) if rng.random() < 0.7 else (None, fmt)
        body = workbook(rng, above, [w[k] for k in keys] if names else None, rows, keys, days, shown, plain, below)
        return {"body": body, "entries": entries, "keys": keys, "date": read, "names": names, "kind": kind, "ways": ways, "text": out.getvalue(), "xlsx": True}
    encoding = rng.choice(["utf-8", "utf-8-sig", "gb18030"] if style[2] != "¥" and sign != "u" else ["utf-8", "utf-8-sig"])
    return {"body": out.getvalue().encode(encoding), "entries": entries, "keys": keys, "date": fmt, "names": names, "kind": kind, "ways": ways, "text": out.getvalue(), "xlsx": False}


ROLES = {"date": "date", "payee": "payee", "text": "narration", "amount": "amount", "way": "direction", "balance": "balance", "currency": "currency", "other": "", "out": "out", "in": "in"}


def case(asked: tuple[str, int]) -> list[str]:
    adzuki, seed = asked
    rng = random.Random(seed)
    s = make(rng, xlsx=seed % 2 == 1)
    with tempfile.TemporaryDirectory() as tmp:
        at = Path(tmp).resolve()
        first = rng.choice(['2026-01-01 custom "fava-option" "import-config" "import.toml"\n', ""])
        (at / "main.beancount").write_text(f'option "operating_currency" "CNY"\n{first}2026-01-01 custom "fava-option" "import-dirs" "in"\n2025-01-01 open Assets:Bank\n')
        old = '# mine\n[[importer]]\nname = "x"\nfiles = "other*.csv"\naccount = "Assets:Bank"\ncurrency = "CNY"\n[importer.columns]\ndate = { column = 0 }\namount = { column = 1 }\nnarration = 2\n\n[transfers]\ndays = 3 # kept\n'
        if first and rng.random() < 0.5:
            (at / "import.toml").write_text(old)
        else:
            old = ""
        (at / "in").mkdir()
        file = at / "in" / ("bank 2026-12" + (".xlsx" if s["xlsx"] else ".csv"))
        (at / "in" / "~$bank 2026-12.xlsx").write_bytes(b"open")
        file.write_bytes(s["body"])
        r = Rava(adzuki, at / "main.beancount")
        try:
            wrong = check(r, at, file, s, old)
        finally:
            r.p.kill()
            r.p.wait()
    return [f"seed {seed} ({s['kind']}, {s['date']}): {w}\n{s['text'][:700]}" for w in wrong]


def check(r: Rava, at: Path, file: Path, s: dict, old: str) -> list[str]:
    q = {"map": str(file), "account": "Assets:Bank"}
    page = r.get("/import/?" + urllib.parse.urlencode(q))
    form = page.split('class="card whole mapping"')[1].split("</form>")[0]
    selects = re.findall(r'<select name="(\w+)"[^>]*>(.*?)</select>', form, re.S)
    if not selects:
        return ["not read: " + html.unescape(re.sub("<[^>]*>", " ", form))[-200:].strip()]
    fields = dict(re.findall(r'<input[^>]*name="(\w+)"[^>]*? value="([^"]*)"', form))
    fields = {k: html.unescape(v) for k, v in fields.items()}
    for name, options in selects:
        chosen = re.search(r'<option(?: value="([^"]*)")? selected>([^<]*)', options)
        fields[name] = html.unescape((chosen[1] if chosen[1] is not None else chosen[2]) if chosen else re.search(r"<option[^>]*>([^<]*)", options)[1])
        if name == "c0" and not chosen:
            fields[name] = ""
        if name == "date":
            if f'value="{s["date"]}"' not in options:
                return [f"no {s['date']} among {options}"]
            fields[name] = s["date"]
    if s["names"] and fields["date"] != s["date"]:
        return [f"days read as {fields['date']}"]
    for i, k in enumerate(s["keys"]):
        want = ROLES[k]
        if not s["names"]:
            # without names only the choices made count
            fields[f"c{i}"] = want
        elif fields[f"c{i}"] != want:
            return [f"column {i} ({k}) taken for {fields[f'c{i}']!r}"]
    if not s["names"] and s["kind"] == "way":
        page = r.get("/import/?" + urllib.parse.urlencode(fields))
        fields["ways"] = re.search(r'name="ways" value="(\d+)"', page)[1]
        for name, options in re.findall(r'<select name="(w\d+)"[^>]*>(.*?)</select>', page, re.S):
            fields[name] = re.search(r'value="(\w+)" selected', options)[1]
    fields["account"] = "Assets:Bank"
    was = re.search(r'data-was="(\w*)"', page)[1]
    status, done = r.post("/edit/importer", {"query": urllib.parse.urlencode(fields), "was": was})
    if status != 200:
        return [f"not saved: {status} {done}"]
    toml = (at / "import.toml").read_text()
    if not toml.startswith(old.strip()):
        return ["what was in import.toml changed"]
    if r.post("/edit/importer", {"query": urllib.parse.urlencode(fields), "was": was})[0] != 409:
        return ["written over what changed"]
    page = r.get("/import/?" + urllib.parse.urlencode({"file": str(file)}))
    texts = [html.unescape(t) for t in re.findall(r"<textarea[^>]*>(.*?)</textarea>", page, re.S)]
    read, errors, _ = parser.parse_string("\n".join(texts))
    got = sorted((e.date, e.payee, e.narration, e.postings[0].units.number, e.postings[0].units.currency) for e in read if isinstance(e, data.Transaction))
    if errors or got != sorted(s["entries"]):
        lost = [e for e in s["entries"] if e not in got]
        return [f"{errors[:1]} {len(got)} entries for {len(s['entries'])}; missing {lost[:2]}, got {got[:2]}\n{toml}"]
    return []


def main() -> int:
    a = argparse.ArgumentParser()
    a.add_argument("adzuki")
    a.add_argument("cases", nargs="?", type=int, default=200)
    a.add_argument("--seed", type=int, default=0)
    o = a.parse_args()
    adzuki = str(Path(o.adzuki).resolve())
    with ThreadPoolExecutor(6) as pool:
        wrong = [w for all in pool.map(case, [(adzuki, o.seed + i) for i in range(o.cases)]) for w in all]
    print(*wrong[:4], sep="\n\n")
    print(f"{o.cases} statements, {len(wrong)} wrong")
    return bool(wrong)


if __name__ == "__main__":
    sys.exit(main())
