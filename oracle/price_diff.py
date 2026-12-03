"""`adzuki price --update` equals `bean-price --update` 2.1.0 (docs/import.md, M6a).

Both run against one local mock of Yahoo Finance's chart API, serving made-up daily closes for fictional tickers
(with holidays, empty closes, whole numbers, markets in three timezones, a ticker that answers nothing and one that
doesn't exist); nothing reaches Yahoo. bean-price runs as itself, its HTTP session pointed at the mock. For each
ledger, timezone, update rate, and with and without `--inactive` (plus compress, clobber, swap-inverted and a
weekend last day): the jobs (`--dry-run`) and the printed prices must be equal. adzuki must ask for each ticker at
most once per run, and a second run inside the cache's expiry must ask only for tickers that failed on some day.
`--write` with the real ledger's rule must equal bean-price's output put through that rule (written here from its
description) and merged into a file.

    uv run price_diff.py BINARY LEDGER_OR_DIR...
"""

from __future__ import annotations

import argparse
import datetime as dt
import hashlib
import json
import os
import re
import subprocess
import sys
import tempfile
import threading
from collections import Counter
from decimal import ROUND_HALF_UP, Decimal
from concurrent.futures import ThreadPoolExecutor
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, urlsplit

LAST = "2024-03-15"
TIMEZONES = ["UTC", "America/New_York", "Asia/Shanghai", "Pacific/Kiritimati"]
RATES = ["daily", "weekday", "weekly"]

# ticker: (UTC hour and minute of its daily bars, gmtoffset, exchange timezone, currency, closed days, base price)
NEW_YORK = ((14, 30), -18000, "America/New_York", "USD", {"2024-01-15", "2024-02-19"})
SHANGHAI = ((1, 30), 28800, "Asia/Shanghai", "CNY", {f"2024-02-{d:02}" for d in range(9, 17)})
LONDON = ((0, 0), 0, "Europe/London", None, set())
TICKERS = {
    "KITE": (*NEW_YORK, 150),
    "GONE": (*NEW_YORK, 1),
    "IDLE": (*NEW_YORK, 42),
    "CASHY": (*NEW_YORK, 1),
    "LATE": (*NEW_YORK, 9),
    "ZEN.SS": (*SHANGHAI, 12),
    "USDEUR=X": (*LONDON[:3], "EUR", LONDON[4], 7),
    "GBPUSD=X": (*LONDON[:3], "USD", LONDON[4], 0),
    "GBPEUR=X": (*LONDON[:3], "EUR", LONDON[4], 0),
    "USDJPY=X": (*LONDON[:3], "JPY", LONDON[4], 147),
}
FIRST_BAR = dt.date(2023, 11, 1)


def close(ticker: str, day: dt.date) -> str | None:
    """A close, as the JSON text Yahoo would send: long binary-looking decimals, sometimes whole, sometimes null."""
    n = (day - FIRST_BAR).days
    h = int(hashlib.sha256(f"{ticker}{day}".encode()).hexdigest(), 16)
    if h % 11 == 0:
        return None
    base = TICKERS[ticker][-1]
    if h % 13 == 0:
        return str(base + n % 7)
    frac = f"{h % 10**16:016d}"
    if base == 0:
        return f"0.1{frac[:12]}"
    return f"{base + n % 5}.{frac[:14]}"


def chart(ticker: str, period1: int, period2: int) -> tuple[int, dict]:
    if ticker == "EMPTY":
        meta = {"currency": "USD", "gmtoffset": 0, "exchangeTimezoneName": "Europe/London"}
        return 200, {"chart": {"result": [{"meta": meta, "indicators": {"quote": [{}]}}], "error": None}}
    if ticker not in TICKERS:
        error = {"code": "Not Found", "description": "No data found, symbol may be delisted"}
        return 404, {"chart": {"result": None, "error": error}}
    (hour, minute), offset, zone, currency, closed, _ = TICKERS[ticker]
    times, closes = [], []
    day = FIRST_BAR
    while day < dt.date(2024, 7, 1):
        t = int(dt.datetime(day.year, day.month, day.day, hour, minute, tzinfo=dt.UTC).timestamp())
        if day.weekday() < 5 and str(day) not in closed and period1 <= t < period2:
            times.append(t)
            c = close(ticker, day)
            # a number in the JSON, written exactly (see `Mock`)
            closes.append(None if c is None else f"#{c}")
        day += dt.timedelta(days=1)
    meta = {"currency": currency, "gmtoffset": offset, "exchangeTimezoneName": zone}
    result = {"meta": meta, "indicators": {"quote": [{"close": closes}]}}
    if times:
        result["timestamp"] = times
    return 200, {"chart": {"result": [result], "error": None}}


# chart requests by run (the first path segment) and ticker
requests: Counter[tuple[str, str]] = Counter()
lock = threading.Lock()


class Server(ThreadingHTTPServer):
    request_queue_size = 1024
    daemon_threads = True


class Mock(BaseHTTPRequestHandler):
    def do_GET(self) -> None:  # noqa: N802 (http.server's name)
        url = urlsplit(self.path)
        run, _, path = url.path.lstrip("/").partition("/")
        status, body = 200, b""
        if path.startswith("v8/finance/chart/"):
            ticker = path.removeprefix("v8/finance/chart/")
            q = parse_qs(url.query)
            with lock:
                requests[(run, ticker)] += 1
            status, doc = chart(ticker, int(q["period1"][0]), int(q["period2"][0]))
            body = re.sub(r'"#([0-9.]+)"', r"\1", json.dumps(doc)).encode()
        elif path == "v1/test/getcrumb":
            body = b"crumb"
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args) -> None:
        pass


def run_bean(base: str, args: list[str]) -> None:
    """bean-price itself, every request it makes sent to the mock at `base`."""
    from curl_cffi import requests as cr

    from beanprice import price

    original = cr.Session.request

    def request(self, method, url, *a, **k):
        for real in ("https://query1.finance.yahoo.com", "https://fc.yahoo.com"):
            url = url.replace(real, base)
        return original(self, method, url, *a, **k)

    cr.Session.request = request
    sys.argv = ["bean-price", *args]
    price.main()


def by_rule(line: str) -> tuple[tuple[str, str], str]:
    """A printed `price` line as `--places 2 --places-below 10=4 --column 59` writes it: the printed number rounded
    half up to 4 decimals below 10, else 2, ending in column 59."""
    date, _, commodity, number, quote = line.split()
    n = Decimal(number)
    places = 4 if abs(n) < 10 else 2
    text = f"{n.quantize(Decimal(1).scaleb(-places), rounding=ROUND_HALF_UP):.{places}f}"
    left = f"{date} price {commodity}"
    return (date, commodity), left + " " * max(1, 59 - len(left) - len(text)) + text + " " + quote + "\n"


def ledgers(paths: list[str]) -> list[Path]:
    out = []
    for p in map(Path, paths):
        out += sorted(p.rglob("*.beancount")) if p.is_dir() else [p]
    return out


def main() -> int:
    if len(sys.argv) > 2 and sys.argv[1] == "--run-bean":
        run_bean(sys.argv[2], sys.argv[3:])
        return 0
    ap = argparse.ArgumentParser()
    ap.add_argument("binary")
    ap.add_argument("paths", nargs="+")
    a = ap.parse_args()
    server = Server(("127.0.0.1", 0), Mock)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    mock = f"http://127.0.0.1:{server.server_port}"
    tmp = Path(tempfile.mkdtemp(prefix="price-diff-"))

    cases = []
    for ledger in ledgers(a.paths):
        for tz in TIMEZONES:
            for rate in RATES:
                for inactive in ([], ["--inactive"]):
                    cases.append((ledger, tz, ["--update-rate", rate, *inactive]))
        cases.append((ledger, "UTC", ["--update-compress", "5"]))
        cases.append((ledger, "UTC", ["--clobber"]))
        cases.append((ledger, "UTC", ["--swap-inverted"]))
        cases.append((ledger, "Asia/Shanghai", ["--update-rate", "daily", "--date", "2024-03-17"]))

    def one(i: int, case: tuple[Path, str, list[str]]) -> list[str]:
        ledger, tz, extra = case
        opts = ["--update", *(["--date", LAST] if "--date" not in extra else []), *extra]
        env = {**os.environ, "TZ": tz, "NO_PROXY": "127.0.0.1", "no_proxy": "127.0.0.1"}
        name = f"{ledger.name} TZ={tz} {' '.join(extra)}"
        failures = []
        outs = {}
        for dry in ([], ["--dry-run"]):
            cache = tmp / f"{i}{''.join(dry)}"
            bean = subprocess.run(
                [sys.executable, __file__, "--run-bean", f"{mock}/b{i}", *opts, *dry,
                 "--cache", str(cache) + ".bean", "--clear-cache", str(ledger)],
                capture_output=True, text=True, env=env,
            )
            ours = subprocess.run(
                [a.binary, "price", *opts, *dry, "--cache", str(cache) + ".adzuki", "--clear-cache", str(ledger)],
                capture_output=True, text=True, env={**env, "ADZUKI_YAHOO_URL": f"{mock}/a{i}{''.join(dry)}"},
            )
            if bean.returncode != 0:
                return [f"{name}: bean-price failed\n{bean.stderr[-2000:]}"]
            if ours.returncode != 0:
                return [f"{name}: adzuki price failed\n{ours.stderr[-2000:]}"]
            want = bean.stdout.replace("beanprice.sources.", "")
            if ours.stdout != want:
                kind = "jobs" if dry else "prices"
                failures.append(f"{name}: the {kind} differ\n--- bean-price\n{want}--- adzuki\n{ours.stdout}")
            outs[bool(dry)] = ours.stdout
            if not dry:
                failed = set(re.findall(r"^Error fetching (\S+):", ours.stderr, re.M))
        with lock:
            asked = {t: n for (run, t), n in requests.items() if run == f"a{i}"}
        if any(n > 1 for n in asked.values()):
            failures.append(f"{name}: adzuki asked more than once for a ticker: {asked}")
        again = subprocess.run(
            [a.binary, "price", *opts, "--cache", str(tmp / f"{i}") + ".adzuki", str(ledger)],
            capture_output=True, text=True, env={**env, "ADZUKI_YAHOO_URL": f"{mock}/c{i}"},
        )
        if again.stdout != outs[False]:
            failures.append(f"{name}: the cached run printed other prices")
        with lock:
            # a day no source answered isn't cached (as in bean-price), so it is asked again
            cached_asked = sorted(t for run, t in requests if run == f"c{i}" and t not in failed)
        if cached_asked:
            failures.append(f"{name}: the run inside the cache's expiry asked Yahoo again for {cached_asked}")
        printed.append(outs[False].count("\n"))
        return failures

    def write(i: int, ledger: Path) -> list[str]:
        """`--write` with the rule equals bean-price's output put through the rule and merged into a file."""
        opts = ["--update", "--date", LAST]
        env = {**os.environ, "TZ": "UTC", "NO_PROXY": "127.0.0.1", "no_proxy": "127.0.0.1"}
        bean = subprocess.run(
            [sys.executable, __file__, "--run-bean", f"{mock}/w{i}", *opts,
             "--cache", str(tmp / f"w{i}.bean"), "--clear-cache", str(ledger)],
            capture_output=True, text=True, env=env,
        )
        lines = dict(reversed([by_rule(line) for line in bean.stdout.splitlines()]))  # the first of a day kept
        if not lines:
            return [f"{ledger.name} --write: bean-price printed nothing"]
        keys = sorted(lines)
        header = "; fictional prices\n\n"
        seeded = [keys[0], keys[len(keys) // 2]]
        target = tmp / f"w{i}.prices"
        target.write_text(header + "".join(lines[k] for k in sorted(seeded)))
        ours = subprocess.run(
            [a.binary, "price", *opts, "--write", str(target), "--places", "2", "--places-below", "10=4",
             "--column", "59", "--cache", str(tmp / f"w{i}.adzuki"), "--clear-cache", str(ledger)],
            capture_output=True, text=True, env={**env, "ADZUKI_YAHOO_URL": f"{mock}/x{i}"},
        )
        want = header + "".join(lines[k] for k in keys)
        if ours.returncode != 0 or target.read_text() != want:
            return [f"{ledger.name} --write: the file differs\n--- want\n{want}--- adzuki\n{target.read_text()}{ours.stderr}"]
        written.append(len(keys) - len(seeded))
        return []

    printed: list[int] = []
    written: list[int] = []
    with ThreadPoolExecutor(os.cpu_count()) as pool:
        results = list(pool.map(one, range(len(cases)), cases))
        results += pool.map(write, range(len(cases)), ledgers(a.paths))
    failures = [f for r in results for f in r]
    for f in failures:
        print(f)
    prices = sum(1 for (run, _), _ in requests.items() if run.startswith("b"))
    print(
        f"{len(cases)} runs, {len(failures)} differ; {sum(printed)} prices printed, "
        f"{sum(1 for n in printed if n == 0)} runs printed none; --write added {sum(written)} lines on "
        f"{len(written)} ledgers; bean-price asked {prices} (run, ticker) pairs"
    )
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
