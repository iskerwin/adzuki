"""Check the API (docs/api.md): over HTTP and over MCP it says what `adzuki report`, `query` and `check` say, and what it
writes is what was asked for and nothing else.

  uv run --group api api_diff.py ADZUKI [LEDGER | DIR]... [--cases N] [--seed N]

Reading: every report under a few options, and queries, on each ledger, by the command, over HTTP and through the
official MCP client. Writing: on fictional ledgers, random adds, changes and deletes over HTTP and MCP, each file then
compared with one kept here by simple means; what must be refused is, with nothing written.
"""

from __future__ import annotations

import argparse
import asyncio
import datetime
import http.client
import json
import os
import random
import subprocess
import sys
import tempfile
import zlib
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from urllib.parse import urlencode

from mcp import Client, StdioServerParameters
from mcp.client.stdio import stdio_client

TOKEN = "a-token-for-this-test-only"
TODAY = datetime.date.today().isoformat()
REPORTS: list[dict[str, str]] = [
    {"name": "trial-balance"}, {"name": "balances", "conversion": "at_value"}, {"name": "balance-sheet", "conversion": "units"},
    {"name": "income-statement", "period": "2014"}, {"name": "income-statement", "conversion": "USD", "filter": "#trip"},
    {"name": "journal", "account": "Assets"}, {"name": "net-worth", "interval": "quarter"}, {"name": "budgets"},
    {"name": "interval-totals", "accounts": "Expenses,Income", "interval": "year"}, {"name": "statistics"},
    {"name": "holdings"}, {"name": "register", "account": "Assets"}, {"name": "capital-gains"}, {"name": "cash-flow"},
    {"name": "returns"}, {"name": "balances", "account_filter": "Expenses.*"}, {"name": "balances", "period": "nonsense"},
    {"name": "holdings", "filter": "#a"},
]
QUERIES = ["SELECT account, sum(position) GROUP BY account ORDER BY account", "SELECT date, payee, number, currency, balance",
           "SELECT DISTINCT currency", "PRINT", "SELECT nothing", "SELECT sum(cost(position)), year GROUP BY year"]


class Server:
    def __init__(self, adzuki: str, ledger: str, token: str | None = TOKEN) -> None:
        env = {k: v for k, v in os.environ.items() if k != "ADZUKI_API_TOKEN"} | ({"ADZUKI_API_TOKEN": token} if token else {})
        self.p = subprocess.Popen([adzuki, "serve", "--port", "0", ledger], stdout=subprocess.PIPE, text=True, env=env)
        self.port = int(self.p.stdout.readline().rsplit(":", 1)[1].strip("/\n"))

    def ask(self, method: str, path: str, body: object = None, **headers: str) -> tuple[int, str]:
        c = http.client.HTTPConnection("127.0.0.1", self.port, timeout=60)
        c.request(method, "/api/v1/" + path, None if body is None else json.dumps(body).encode(), headers)
        r = c.getresponse()
        return r.status, r.read().decode()

    def get(self, op: str, args: dict[str, str]) -> tuple[int, str]:
        return self.ask("GET", op + ("?" + urlencode(args) if args else ""))

    def post(self, op: str, args: dict) -> tuple[int, str]:
        return self.ask("POST", op, args, Authorization=f"Bearer {TOKEN}")


def client(adzuki: str, ledger: str, *more: str) -> Client:
    # half of them as the clients from before 2026-07-28, which begin with `initialize`
    mode = "legacy" if zlib.crc32(ledger.encode()) % 2 else "auto"
    return Client(stdio_client(StdioServerParameters(command=adzuki, args=["mcp", ledger, *more])), mode=mode)


async def tool(c: Client, op: str, args: dict) -> tuple[bool, str]:
    r = await c.call_tool(op, args)
    return not r.is_error, r.content[0].text


def command(*args: str) -> tuple[bool, str]:
    r = subprocess.run(args, capture_output=True, text=True)
    return r.returncode == 0, r.stdout.rstrip("\n")


async def read(adzuki: str, ledger: str) -> list[str]:
    bad, s = [], Server(adzuki, ledger)
    try:
        async with client(adzuki, ledger) as c:
            names = {t.name for t in (await c.list_tools()).tools}
            if names != {"ledger", "check", "accounts", "entries", "query", "report"}:
                bad.append(f"tools without --write: {names}")
            asks = [("report", a, [adzuki, "report", a["name"], ledger, "--today", TODAY] +
                     [f"--{k.replace('_', '-')}={v}" for k, v in a.items() if k != "name"]) for a in REPORTS]
            asks += [("query", {"query": q}, [adzuki, "query", ledger, q, "--format", "json"]) for q in QUERIES]
            asks += [("check", {}, [adzuki, "check", ledger, "--format", "json"])]
            for op, args, cmd in asks:
                fine, want = command(*cmd)
                if op == "check":
                    fine, want = True, {"errors": json.loads(want)}
                elif op == "query" and args["query"] == "PRINT":
                    want = {"text": subprocess.run(cmd, capture_output=True, text=True).stdout}
                status, over = s.get(op, args)
                right, through = await tool(c, op, args)
                same = (lambda x: json.loads(x) == want) if isinstance(want, dict) else (lambda x: x == want)
                if (status == 200) != fine or (fine and not same(over)):
                    bad.append(f"HTTP {op} {args}: {status} {over[:200]} for {str(want)[:200]}")
                if len(over.encode()) > 200_000:
                    if right or "ask for less" not in through:
                        bad.append(f"MCP {op} {args}: {through[:200]} for an answer too long")
                elif right != fine or through != over:
                    bad.append(f"MCP {op} {args}: {through[:200]} for {over[:200]}")
    finally:
        s.p.terminate()
    return [f"{ledger}: {b}" for b in bad]


def included(adzuki: str) -> list[str]:
    """Adds, changes and deletes in a file the main one includes; what a text may bring with it; which entries come."""
    bad = []
    with tempfile.TemporaryDirectory() as tmp:
        top = Path(tmp).resolve()
        main, year, other = top / "main.beancount", top / "years/2021.beancount", top / "other.beancount"
        year.parent.mkdir()
        main.write_text('option "title" "Two"\ninclude "years/2021.beancount"\n2020-01-01 open Assets:Bank\n2020-01-01 open Assets:Cash\n'
                        '2020-06-01 price HOOL 5 EUR\n')
        other.write_text("2020-01-01 open Assets:Other\n")
        days = [f"2021-{m:02}-{d:02}" for m in (2, 3, 4) for d in (1, 15, 28)]
        year.write_text("\n".join(f'{d} * "{"Bank" if i % 2 else "Shop"}" "e{i}"\n  Assets:Bank  {i + 1}.00 EUR\n  Assets:Cash\n'
                                  for i, d in enumerate(days)))
        s = Server(adzuki, str(main))
        try:
            def entries(**a: object) -> dict:
                status, text = s.get("entries", a)
                if status != 200:
                    bad.append(f"entries {a}: {status} {text}")
                return json.loads(text)

            def names(r: dict) -> list[str]:
                return [e["text"].split('"')[3] for e in r["entries"] if e["type"] == "Transaction"]

            every = [f"e{i}" for i in range(9)][::-1]
            for args, want in [({"period": "2021-03"}, ["e5", "e4", "e3"]), ({"period": "2021-03", "filter": 'payee:"Shop"'}, ["e4"]),
                               ({"filter": 'payee:"Bank"'}, ["e7", "e5", "e3", "e1"]), ({"period": "2022"}, [])]:
                r = entries(**args)
                if names(r) != want or r["total"] != len(want) or len(r["entries"]) != len(want):
                    bad.append(f"entries {args}: {r}")
            for start in range(0, 14, 3):
                r = entries(limit=3, **{"from": start})
                all_ = every + ["", "", ""]
                got = [e["text"].split('"')[3] if e["type"] == "Transaction" else "" for e in r["entries"]]
                if got != all_[start:start + 3] or r["total"] != 12:
                    bad.append(f"entries from {start}: {r}")
            if names(entries(account_filter="Assets:Cash")) != every:
                bad.append("entries by account")
            before = (main.read_bytes(), year.read_bytes())
            e = entries(filter='narration:"e4"')["entries"][0]
            it = {"id": e["id"], "was": e["was"]}
            if e["file"] != "years/2021.beancount":
                bad.append(f"its file: {e}")
            text = e["text"].rstrip("\n")
            for new in ['\ufeffinclude "other.beancount"\n' + text, text + ' ; note\rinclude "other.beancount"', text + '\r2021-01-01 open Assets:X',
                        'include "other.beancount"\n' + text, text + '\n  include "other.beancount"', text + '\nplugin "beancount.plugins.auto"',
                        "\ufeff\ufeff" + 'include "other.beancount"\n' + text]:
                status, r = s.post("change", it | {"text": new})
                if status != 400 or (main.read_bytes(), year.read_bytes()) != before:
                    bad.append(f"brought with it: {status} {new!r} {r}")
            if s.post("change", it | {"text": e["text"].replace("e4", "changed")})[0] != 200:
                bad.append("a change in an included file")
            if year.read_text() != before[1].decode().replace("e4", "changed") or main.read_bytes() != before[0]:
                bad.append("more than it changed there")
            e = entries(filter='narration:"changed"')["entries"][0]
            if s.post("delete", {"id": e["id"], "was": e["was"]})[0] != 200 or "changed" in year.read_text():
                bad.append("a deletion there")
            new = {"date": "2021-03-20", "kind": "note", "account": "Assets:Bank", "comment": "put here"}
            status, r = s.post("add", new | {"file": "years/2021.beancount"})
            if status != 200 or json.loads(r)["file"] != "years/2021.beancount" or "put here" not in year.read_text():
                bad.append(f"an addition there: {status} {r}")
            if s.post("add", new | {"file": "other.beancount"})[0] != 404 or s.post("add", new | {"file": "../x"})[0] != 404:
                bad.append("a file that isn't the ledger's")
            if main.read_bytes() != before[0]:
                bad.append("the main file changed")
        finally:
            s.p.terminate()
    return [f"included files: {b}" for b in bad]


ACCOUNTS = ["Assets:Bank", "Assets:Cash", "Expenses:Food", "Expenses:Rent", "Income:Pay"]


async def write(adzuki: str, seed: int) -> list[str]:
    bad: list[str] = []
    try:
        await writes(adzuki, seed, bad)
    except Exception as e:  # what went wrong before says why
        bad.append(f"broke off: {e!r}")
    return [f"seed {seed}: {b}" for b in bad]


async def writes(adzuki: str, seed: int, bad: list[str]) -> None:
    rng = random.Random(seed)
    with tempfile.TemporaryDirectory() as tmp:
        main = Path(tmp).resolve() / "main.beancount"
        head = 'option "title" "Write"\n; a comment that stays\n' + "".join(f"2020-01-01 open {a}\n" for a in ACCOUNTS)
        main.write_text(head)
        s = Server(adzuki, str(main))
        # what each entry says, by what the test knows it by
        want: dict[str, tuple[str, list[tuple[str, str]]]] = {}
        try:
            async with client(adzuki, str(main), "--write") as c:
                async def ask(op: str, args: dict) -> tuple[bool, dict]:
                    if rng.random() < 0.5:
                        status, text = s.post(op, args)
                        return status == 200, json.loads(text)
                    fine, text = await tool(c, op, args)
                    return fine, json.loads(text)

                async def find(name: str) -> dict:
                    args = {"filter": f'narration:"^{name}$"'}
                    # the ids are each server's own
                    return (json.loads(s.get("entries", args)[1]), json.loads((await tool(c, "entries", args))[1]))

                for i in range(25):
                    before = main.read_bytes()
                    what = rng.choice(["add", "add", "change", "delete", "wrong"])
                    if what == "add" or not want:
                        name, day = f"n{i}", datetime.date(2021, 1, 1) + datetime.timedelta(days=rng.randrange(400))
                        a, b = rng.sample(ACCOUNTS, 2)
                        n = f"{rng.randrange(1, 10**6) / 100:.2f} EUR"
                        args = {"date": str(day), "narration": name, "payee": 'The "Shop"',
                                "postings": [{"account": a, "amount": n}, {"account": b}]}
                        fine, r = await ask("add", args | {"look": True})
                        if not fine or r["written"] or main.read_bytes() != before:
                            bad.append(f"look: {r}")
                        fine, r = await ask("add", args)
                        if not fine or not r["written"] or r["text"] not in main.read_text():
                            bad.append(f"add: {r}")
                        want[name] = (str(day), sorted([(a, n), (b, "")]))
                    elif what == "wrong":
                        name = rng.choice(list(want))
                        http_, mcp_ = await find(name)
                        e, f = http_["entries"][0], mcp_["entries"][0]
                        tries = [
                            (422, "add", {"date": "2021-05-05", "narration": "x", "postings": [{"account": "Assets:Nowhere", "amount": "1 EUR"}, {"account": "Assets:Bank"}]}),
                            (400, "add", {"date": "2021-05-05", "naration": "x"}), (400, "add", {"date": "2021-13-05"}), (400, "add", {}),
                            (400, "add", {"date": "2021-05-05", "narration": 'x"\n2021-01-01 open Assets:Evil'}),
                            (404, "add", {"date": "2021-05-05", "kind": "note", "account": "Assets:Bank", "comment": "x", "file": "/etc/hosts"}),
                            (409, "change", {"was": "0" * 16, "text": e["text"]}), (409, "delete", {"was": "0" * 16}),
                            (400, "change", {"text": 'include "/etc/hosts"'}), (400, "change", {"text": e["text"] + '\noption "title" "x"\n'}),
                            (400, "change", {"text": e["text"] + "\n" + e["text"]}), (400, "change", {"text": ""}),
                        ]
                        expected, op, args = rng.choice(tries)
                        if op != "add":
                            args = {"id": e["id"], "was": e["was"]} | args
                        status, text = s.post(op, args)
                        if status != expected:
                            bad.append(f"not refused: {op} {args}: {status} {text}")
                        if op != "add":
                            args = args | {"id": f["id"]}
                        if (await tool(c, op, args))[0]:
                            bad.append(f"MCP, not refused: {op} {args}")
                        if main.read_bytes() != before:
                            bad.append(f"written all the same: {op} {args}")
                    else:
                        name = rng.choice(list(want))
                        over_http = rng.random() < 0.5
                        found = (await find(name))[0 if over_http else 1]
                        if found["total"] != 1:
                            bad.append(f"{name}: found {found['total']}")
                            continue
                        e = found["entries"][0]
                        args = {"id": e["id"], "was": e["was"]}
                        lines = before.decode()
                        if e["text"].rstrip("\n") not in lines:
                            bad.append(f"{name}: its text isn't the file's")
                        if what == "change":
                            new = e["text"].replace("The \\\"Shop\\\"", f"Shop {i}").replace(' * "', ' ! "', 1)
                            args["text"] = new
                            after = lines.replace(e["text"].rstrip("\n"), new.rstrip("\n"))
                        if over_http:
                            status, text = s.post(what, args)
                            fine = status == 200
                        else:
                            fine, text = await tool(c, what, args)
                        if not fine or not json.loads(text)["written"]:
                            bad.append(f"{what}: {text}")
                        if what == "change" and main.read_text() != after:
                            bad.append(f"{name}: more than the entry changed")
                        if what == "delete":
                            del want[name]
                    text = main.read_text()
                    if not text.startswith(head):
                        bad.append(f"the head changed after {what}")
                    if text.count('"n') != len(want) or any(f'"{n}"' not in text for n in want):
                        bad.append(f"entries after {what}")
                    if not command(adzuki, "check", str(main))[0]:
                        bad.append(f"errors after {what}")
                # who may write
                add = {"date": "2021-05-05", "kind": "note", "account": "Assets:Bank", "comment": "x"}
                before = main.read_bytes()
                auth = {"Authorization": f"Bearer {TOKEN}"}
                refused = [s.ask("POST", "add", add), s.ask("POST", "add", add, Authorization="Bearer nonsense-of-that-size"),
                           s.ask("POST", "add", add, Origin="http://example.com", **auth), s.ask("GET", "ledger", Origin="http://example.com"),
                           s.ask("GET", "ledger", Host="example.com")]
                if any(status != 403 for status, _ in refused) or s.ask("GET", "add")[0] != 405 or s.ask("GET", "ledger?x=1")[0] != 400:
                    bad.append(f"let in: {refused}")
                closed = Server(adzuki, str(main), None)
                if closed.post("add", add)[0] != 403:
                    bad.append("written without a token set")
                closed.p.terminate()
                async with client(adzuki, str(main)) as reader:
                    try:
                        if (await tool(reader, "add", add))[0]:
                            bad.append("written without --write")
                    except Exception:
                        pass
                if main.read_bytes() != before:
                    bad.append("written by who may not")
        finally:
            s.p.terminate()


def main() -> int:
    p = argparse.ArgumentParser()
    p.add_argument("adzuki")
    p.add_argument("ledgers", nargs="*")
    p.add_argument("--cases", type=int, default=20)
    p.add_argument("--seed", type=int, default=1)
    a = p.parse_args()
    adzuki = str(Path(a.adzuki).resolve())
    files = [f for x in map(os.path.expanduser, a.ledgers) for f in (sorted(Path(x).rglob("*.beancount")) if Path(x).is_dir() else [Path(x)])]
    with ThreadPoolExecutor(6) as pool:
        done = [pool.submit(asyncio.run, read(adzuki, str(f.resolve()))) for f in files]
        done += [pool.submit(asyncio.run, write(adzuki, a.seed * 1000 + i)) for i in range(a.cases)]
        done.append(pool.submit(included, adzuki))
        bad = [b for b in (d.result() for d in done) if b]
    for b in bad[:12]:
        print("\n".join(x[:500] for x in b[:4]))
    print(f"{len(files)} ledgers read, {a.cases} written to, {len(bad)} differ")
    return bool(bad)


if __name__ == "__main__":
    sys.exit(main())
