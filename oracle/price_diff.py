"""`adzuki price` equals `bean-price` 2.1.0 (docs/import.md, M6a).

Both run against one local mock of every service adzuki has a source for (Yahoo's chart and quote APIs, Coinbase,
frankfurter.app, the ECB, TSP, Alpha Vantage, CoinMarketCap), serving made-up prices for fictional tickers: holidays,
null and whole closes, markets in three timezones, rates missing on some days, a ticker with no data and one that
doesn't exist. Nothing reaches a real service. bean-price runs as itself, its HTTP sessions pointed at the mock.

For each ledger and timezone: `--update` at each rate, with and without `--inactive` (plus compress, clobber,
swap-inverted, `--undeclared`, a weekend last day), and prices at one day and the latest, with and without
`--inactive`, `--undeclared` and `--all`; and price expressions (`-e`). The jobs (`--dry-run`) and the printed prices
must be equal. adzuki must ask Yahoo's chart API at most once per ticker in a run, and a second run inside the cache's
expiry must ask only for tickers that failed, and print what bean-price's second run on its own cache prints.
A run where bean-price crashes on a pair without a `commodity` directive (deviation 26) is counted, not compared.
`--write` with the real ledger's rule must equal bean-price's output put
through that rule (written here from its description) and merged into a file.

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
from concurrent.futures import ThreadPoolExecutor
from decimal import ROUND_HALF_UP, Decimal
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, unquote, urlsplit

LAST = "2024-03-15"
TIMEZONES = ["UTC", "America/New_York", "Asia/Shanghai", "Pacific/Kiritimati"]
RATES = ["daily", "weekday", "weekly"]
# what the services call "now" for the latest price
LATEST = dt.date(2024, 3, 15)

# the services, by the path under the mock bean-price's addresses are sent to
SERVICES = {
    "https://query1.finance.yahoo.com": "yahoo",
    "https://fc.yahoo.com": "yahoo-cookie",
    "https://api.coinbase.com": "coinbase",
    "https://api.frankfurter.app": "ratesapi",
    "https://data-api.ecb.europa.eu": "ecbrates",
    "https://secure.tsp.gov": "tsp",
    "https://www.alphavantage.co": "alphavantage",
    "https://pro-api.coinmarketcap.com": "coinmarketcap",
}
KEYS = {"ALPHAVANTAGE_API_KEY": "fictional", "COINMARKETCAP_API_KEY": "fictional"}

# Yahoo tickers: (UTC hour and minute of daily bars, gmtoffset, exchange timezone, currency, closed days, base price)
NEW_YORK = ((14, 30), -18000, "America/New_York", "USD", {"2024-01-15", "2024-02-19"})
SHANGHAI = ((1, 30), 28800, "Asia/Shanghai", "CNY", {f"2024-02-{d:02}" for d in range(9, 17)})
LONDON = ((0, 0), 0, "Europe/London")
TICKERS = {
    "KITE": (*NEW_YORK, 150),
    "GONE": (*NEW_YORK, 1),
    "IDLE": (*NEW_YORK, 42),
    "CASHY": (*NEW_YORK, 1),
    "LATE": (*NEW_YORK, 9),
    "ACME": (*NEW_YORK, 88),
    "ZEN.SS": (*SHANGHAI, 12),
    "USDEUR=X": (*LONDON, "EUR", set(), 0),
    "GBPUSD=X": (*LONDON, "USD", set(), 1),
    "GBPEUR=X": (*LONDON, "EUR", set(), 1),
    "USDJPY=X": (*LONDON, "JPY", set(), 147),
}
FIRST_BAR = dt.date(2023, 11, 1)


def h(*parts: object) -> int:
    return int(hashlib.sha256("|".join(map(str, parts)).encode()).hexdigest(), 16)


def digits(base: int, *key: object, places: int = 14) -> str:
    """A made-up number near `base`, with up to `places` decimals."""
    x = h(*key)
    return f"{base + x % 5}.{x % 10**places:0{places}d}"


def close(ticker: str, day: dt.date) -> str | None:
    """A close, as the JSON text Yahoo would send: long binary-looking decimals, sometimes whole, sometimes null."""
    x = h(ticker, day)
    if x % 11 == 0:
        return None
    base = TICKERS[ticker][-1]
    if x % 13 == 0:
        return str(base + (day - FIRST_BAR).days % 7)
    return digits(base, ticker, day)


def weekday_on_or_before(day: dt.date, skip: set[str] = frozenset()) -> dt.date:
    while day.weekday() >= 5 or str(day) in skip:
        day -= dt.timedelta(days=1)
    return day


def number(text: str) -> str:
    """A JSON number written exactly (see `Mock.send`)."""
    return f"#{text}"


def yahoo_chart(ticker: str, q: dict) -> tuple[int, object]:
    if ticker == "EMPTY":
        meta = {"currency": "USD", "gmtoffset": 0, "exchangeTimezoneName": "Europe/London"}
        return 200, {"chart": {"result": [{"meta": meta, "indicators": {"quote": [{}]}}], "error": None}}
    if ticker not in TICKERS:
        error = {"code": "Not Found", "description": "No data found, symbol may be delisted"}
        return 404, {"chart": {"result": None, "error": error}}
    period1, period2 = int(q["period1"]), int(q["period2"])
    (hour, minute), offset, zone, currency, closed, _ = TICKERS[ticker]
    times, closes = [], []
    day = FIRST_BAR
    while day < dt.date(2024, 7, 1):
        t = int(dt.datetime(day.year, day.month, day.day, hour, minute, tzinfo=dt.UTC).timestamp())
        if day.weekday() < 5 and str(day) not in closed and period1 <= t < period2:
            times.append(t)
            c = close(ticker, day)
            closes.append(None if c is None else number(c))
        day += dt.timedelta(days=1)
    meta = {"currency": currency, "gmtoffset": offset, "exchangeTimezoneName": zone}
    result = {"meta": meta, "indicators": {"quote": [{"close": closes}]}}
    if times:
        result["timestamp"] = times
    return 200, {"chart": {"result": [result], "error": None}}


def yahoo_quote(q: dict) -> tuple[int, object]:
    ticker = q["symbols"]
    if ticker not in TICKERS:
        return 200, {"quoteResponse": {"result": [], "error": None}}
    (hour, minute), offset, zone, *_ = TICKERS[ticker]
    t = int(dt.datetime(LATEST.year, LATEST.month, LATEST.day, hour, minute, tzinfo=dt.UTC).timestamp())
    r = {"regularMarketPrice": number(digits(TICKERS[ticker][-1], ticker, "latest", places=2)),
         "regularMarketTime": t, "gmtOffSetMilliseconds": offset * 1000, "exchangeTimezoneName": zone}
    if zone == "America/New_York":
        r["market"] = "us_market"
    return 200, {"quoteResponse": {"result": [r], "error": None}}


def coinbase(pair: str, q: dict) -> tuple[int, object]:
    if pair not in ("btc-usd", "eth-usd"):
        return 404, {"errors": [{"id": "not_found", "message": "Invalid currency"}]}
    day = q.get("date", "latest")
    return 200, {"data": {"base": pair[:3].upper(), "currency": "USD", "amount": digits(30000, pair, day, places=2)}}


# currencies the ECB and frankfurter quote, per euro; ISK has no rate on some days
FX = {"USD": 1, "CHF": 0, "SEK": 11, "NOK": 11, "PLN": 4, "DKK": 7, "ISK": 149, "GBP": 0}
ISK_GAPS = {f"2024-03-{d:02}" for d in (4, 11, 12)} | {f"2024-02-{d:02}" for d in range(5, 10)}


def per_euro(ccy: str, day: dt.date) -> str:
    return digits(FX[ccy], ccy, day, places=4)


def ratesapi(day: str, q: dict) -> tuple[int, object]:
    d = weekday_on_or_before(LATEST if day == "latest" else dt.date.fromisoformat(day))
    base = q.get("base", "EUR")
    if base not in FX and base != "EUR":
        return 404, {"message": "not found"}
    def rate(c: str) -> str:
        r = Decimal(1) if c == "EUR" else Decimal(per_euro(c, d))
        r = r / (Decimal(1) if base == "EUR" else Decimal(per_euro(base, d)))
        x = h(c, d) % 3
        # floats as JSON writes them: some whole, some short, some long
        return "2.0" if x == 0 and c == "DKK" else f"{float(r):.{4 + x * 4}g}"
    rates = {c: number(rate(c)) for c in [*FX, "EUR"] if c != base}
    return 200, {"amount": 1.0, "base": base, "date": str(d), "rates": rates}


def ecbrates(series: str, q: dict) -> tuple[int, str]:
    ccy = series.split(".")[1]
    header = 'KEY,FREQ,CURRENCY,TITLE_COMPL,TIME_PERIOD,OBS_VALUE,DECIMALS\n'
    if ccy == "XXX":
        return 200, header
    if ccy not in FX:
        return 404, "No results found"
    end = dt.date.fromisoformat(q["endPeriod"]) if "endPeriod" in q else LATEST
    d = weekday_on_or_before(end, ISK_GAPS if ccy == "ISK" else set())
    title = f'"ECB reference exchange rate, {ccy}/Euro, 2:15 pm (C.E.T.)"'
    return 200, header + f"EXR.{series},D,{ccy},{title},{d},{per_euro(ccy, d)},4\n"


TSP_COLUMNS = ["L Income", "L 2025", "L 2030", "L 2035", "L 2040", "L 2045", "L 2050", "L 2055", "L 2060", "L 2065",
               "G Fund", "F Fund", "C Fund", "S Fund", "I Fund"]


def tsp(q: dict) -> tuple[int, str]:
    start = dt.datetime.strptime(q["startdate"], "%Y%m%d").date()
    end = dt.datetime.strptime(q["enddate"], "%Y%m%d").date()
    rows = ["Date," + ",".join(TSP_COLUMNS)]
    day = start
    while day <= end:
        if day.weekday() < 5:
            # the L 2025 fund has closed: its column is empty
            cells = ["" if c == "L 2025" else digits(20, c, day, places=4) for c in TSP_COLUMNS]
            rows.append(day.strftime("%b %d. %Y") + "," + ",".join(cells))
        day += dt.timedelta(days=1)
    return 200, "\n".join(rows) + "\n"


def alphavantage(q: dict) -> tuple[int, object]:
    if q.get("function") == "GLOBAL_QUOTE":
        if q.get("symbol") != "ACME":
            return 200, {"Error Message": "Invalid API call."}
        return 200, {"Global Quote": {"01. symbol": "ACME", "05. price": "88.1200",
                                      "07. latest trading day": str(LATEST)}}
    if q.get("from_currency") not in FX:
        return 200, {"Error Message": "Invalid API call."}
    return 200, {"Realtime Currency Exchange Rate": {"5. Exchange Rate": "7.45810000",
                                                     "6. Last Refreshed": "2024-03-15 23:55:01",
                                                     "7. Time Zone": "Asia/Tokyo"}}


def coinmarketcap(q: dict) -> tuple[int, object]:
    symbol, convert = q.get("symbol"), q.get("convert")
    if symbol != "ETH":
        return 200, {"status": {"error_code": 400, "error_message": f'Invalid value for "symbol": "{symbol}"'}}
    quote = {"price": number("3456.7890123456"), "last_updated": "2024-03-15T22:34:56.000Z"}
    return 200, {"status": {"error_code": 0}, "data": {symbol: {"quote": {convert: quote}}}}


# requests by run (the first path segment), service and ticker
requests: Counter[tuple[str, str, str]] = Counter()
lock = threading.Lock()


class Server(ThreadingHTTPServer):
    request_queue_size = 1024
    daemon_threads = True


class Mock(BaseHTTPRequestHandler):
    def do_GET(self) -> None:  # noqa: N802 (http.server's name)
        url = urlsplit(self.path)
        run, service, path = (url.path.lstrip("/").split("/", 2) + ["", ""])[:3]
        path = unquote(path)
        q = {k: v[0] for k, v in parse_qs(url.query).items()}
        ticker = ""
        status, doc = 200, ""
        if service == "yahoo" and path.startswith("v8/finance/chart/"):
            ticker = path.removeprefix("v8/finance/chart/")
            status, doc = yahoo_chart(ticker, q)
        elif service == "yahoo" and path == "v7/finance/quote":
            ticker = q.get("symbols", "")
            # as Yahoo: the quote API wants the cookie and the crumb that goes with it
            if "A3=fictional" not in (self.headers.get("Cookie") or "") or q.get("crumb") != "crumb":
                status, doc = 401, {"finance": {"result": None, "error": {"code": "Unauthorized"}}}
            else:
                status, doc = yahoo_quote(q)
        elif service == "yahoo" and path == "v1/test/getcrumb":
            if "A3=fictional" in (self.headers.get("Cookie") or ""):
                doc = "crumb"
            else:
                status, doc = 401, {"finance": {"result": None, "error": {"code": "Unauthorized"}}}
        elif service == "yahoo-cookie":
            self.cookie = "A3=fictional; Path=/"
        elif service == "coinbase":
            ticker = path.split("/")[2].upper()
            status, doc = coinbase(path.split("/")[2], q)
        elif service == "ratesapi":
            ticker = f"{q.get('base')}-{q.get('symbol')}"
            status, doc = ratesapi(path, q)
        elif service == "ecbrates":
            # by currency: a pair asks for one or both
            ticker = path.rsplit("/", 1)[-1].split(".")[1]
            status, doc = ecbrates(path.rsplit("/", 1)[-1], q)
        elif service == "tsp":
            # one table for every fund
            ticker = "tsp"
            status, doc = tsp(q)
        elif service == "alphavantage":
            ticker = q.get("symbol") or q.get("from_currency", "")
            status, doc = alphavantage(q)
        elif service == "coinmarketcap":
            ticker = f"{q.get('symbol')}-{q.get('convert')}"
            status, doc = coinmarketcap(q)
        with lock:
            requests[(run, service, ticker)] += 1
        self.send(status, doc)

    cookie = None

    def send(self, status: int, doc: object) -> None:
        if isinstance(doc, str):
            body = doc.encode()
        else:
            # "#1.50" is the JSON number 1.50, written exactly
            body = re.sub(r'"#(-?[0-9.eE+-]+)"', r"\1", json.dumps(doc)).encode()
        self.send_response(status)
        if self.cookie:
            self.send_header("Set-Cookie", self.cookie)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args) -> None:
        pass


def run_bean(base: str, args: list[str]) -> None:
    """bean-price itself, every request it makes sent to the mock at `base`."""
    import requests as rq
    from curl_cffi import requests as cr

    from beanprice import price

    def to_mock(url: str) -> str:
        for real, name in SERVICES.items():
            if url.startswith(real):
                return f"{base}/{name}{url.removeprefix(real)}"
        raise AssertionError(f"bean-price asked a real service: {url}")

    for session in (cr.Session, rq.sessions.Session):
        original = session.request

        def request(self, method, url, *a, _original=original, **k):
            return _original(self, method, to_mock(url), *a, **k)

        session.request = request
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


EXPRESSIONS = ["USD:coinbase/BTC-USD", "USD:coinmarketcap/ETH-USD", "EUR:ecbrates/CHF-EUR", "USD:yahoo/KITE CNY:yahoo/ZEN.SS",
               "USD:ratesapi/^USD-PLN", "USD:tsp/GFund", "EUR:alphavantage/fx:DKK:EUR"]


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
    base_env = {**os.environ, **KEYS, "NO_PROXY": "127.0.0.1", "no_proxy": "127.0.0.1"}

    # (timezone, options and arguments)
    cases: list[tuple[str, list[str]]] = []
    for ledger in map(str, ledgers(a.paths)):
        for tz in TIMEZONES:
            for rate in RATES:
                for inactive in ([], ["--inactive"]):
                    cases.append((tz, ["--update", "--date", LAST, "--update-rate", rate, *inactive, ledger]))
            for day in (["--date", LAST], ["--date", "2024-02-10"], []):
                for more in ([], ["--inactive"], ["--undeclared"], ["--all"]):
                    cases.append((tz, [*day, *more, ledger]))
        for more in (["--update-compress", "5"], ["--clobber"], ["--swap-inverted"], ["--undeclared"],
                     ["--undeclared", "--inactive"]):
            cases.append(("UTC", ["--update", "--date", LAST, *more, ledger]))
        cases.append(("Asia/Shanghai", ["--update", "--update-rate", "daily", "--date", "2024-03-17", ledger]))
    for tz in TIMEZONES:
        for day in (["--date", LAST], ["--date", "2024-03-09"], []):
            cases.append((tz, ["-e", *day, *EXPRESSIONS]))

    printed: list[int] = []

    def one(i: int, case: tuple[str, list[str]]) -> list[str]:
        tz, args = case
        env = {**base_env, "TZ": tz}
        name = f"TZ={tz} {' '.join(args)}"
        failures = []
        outs = {}
        failed: set[str] = set()
        for dry in ([], ["--dry-run"]):
            run = f"{i}{''.join(dry)}"
            bean = subprocess.run(
                [sys.executable, __file__, "--run-bean", f"{mock}/b{run}", *dry,
                 "--cache", str(tmp / f"{run}.bean"), "--clear-cache", *args],
                capture_output=True, text=True, env=env,
            )
            ours = subprocess.run(
                [a.binary, "price", *dry, "--cache", str(tmp / f"{run}.adzuki"), "--clear-cache", *args],
                capture_output=True, text=True, env={**env, "ADZUKI_PRICE_MOCK": f"{mock}/a{run}"},
            )
            if bean.returncode != 0 and "AttributeError: 'NoneType' object has no attribute 'date'" in bean.stderr:
                # deviation 26: --undeclared --inactive with a pair that has no `commodity` directive
                undefined.append(name)
                return []
            if bean.returncode != 0:
                return [f"{name}: bean-price failed\n{bean.stderr[-3000:]}"]
            if ours.returncode != 0:
                return [f"{name}: adzuki price failed\n{ours.stderr[-3000:]}"]
            want = bean.stdout.replace("beanprice.sources.", "")
            if ours.stdout != want:
                kind = "jobs" if dry else "prices"
                failures.append(f"{name}: the {kind} differ\n--- bean-price\n{want}--- adzuki\n{ours.stdout}"
                                f"--- adzuki's errors\n{ours.stderr}")
            outs[bool(dry)] = ours.stdout
            if not dry:
                failed = set(re.findall(r"^Error fetching (\S+):", ours.stderr, re.M))
        with lock:
            charts = {t: n for (run, s, t), n in requests.items() if run == f"a{i}" and s == "yahoo" and t}
        if any(n > 1 for n in charts.values()):
            failures.append(f"{name}: adzuki asked Yahoo more than once for a ticker: {charts}")
        # again on each one's cache: what was kept answers, as in bean-price (where a cached answer, unlike a
        # fetched one, leaves the decimal context as it was)
        bean = subprocess.run(
            [sys.executable, __file__, "--run-bean", f"{mock}/d{i}", "--cache", str(tmp / f"{i}.bean"), *args],
            capture_output=True, text=True, env=env,
        )
        again = subprocess.run(
            [a.binary, "price", "--cache", str(tmp / f"{i}.adzuki"), *args],
            capture_output=True, text=True, env={**env, "ADZUKI_PRICE_MOCK": f"{mock}/c{i}"},
        )
        want = bean.stdout
        if again.stdout != want:
            failures.append(f"{name}: the cached runs differ\n--- bean-price\n{want}--- adzuki\n{again.stdout}")
        # a source that failed isn't cached (as in bean-price), so its ticker is asked again; a ticker's parts too
        # (an ECB pair asks for each currency, Alpha Vantage for the symbol); Yahoo's cookie and crumb go with a quote
        exempt = {p for f in failed for p in [f, *re.split(r"[-:]", f)]}
        with lock:
            asked = sorted({(s, t) for run, s, t in requests if run == f"c{i}" and s != "yahoo-cookie"
                            and not (s == "yahoo" and not t) and t not in exempt})
        if asked:
            failures.append(f"{name}: the run inside the cache's expiry asked again: {asked}")
        printed.append(outs[False].count("\n"))
        return failures

    def write(i: int, ledger: Path) -> list[str]:
        """`--write` with the rule equals bean-price's output put through the rule and merged into a file."""
        opts = ["--update", "--date", LAST]
        env = {**base_env, "TZ": "UTC"}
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
            capture_output=True, text=True, env={**env, "ADZUKI_PRICE_MOCK": f"{mock}/x{i}"},
        )
        want = header + "".join(lines[k] for k in keys)
        if ours.returncode != 0 or target.read_text() != want:
            return [f"{ledger.name} --write: the file differs\n--- want\n{want}--- adzuki\n{target.read_text()}{ours.stderr}"]
        written.append(len(keys) - len(seeded))
        return []

    written: list[int] = []
    undefined: list[str] = []
    with ThreadPoolExecutor(os.cpu_count()) as pool:
        results = list(pool.map(one, range(len(cases)), cases))
        results += pool.map(write, range(len(cases)), ledgers(a.paths))
    failures = [f for r in results for f in r]
    for f in failures:
        print(f)
    services = Counter(s for (run, s, _), n in requests.items() if run.startswith("b") for _ in range(n))
    print(
        f"{len(cases)} runs, {len(failures)} differ; {sum(printed)} prices printed, "
        f"{sum(1 for n in printed if n == 0)} runs printed none, {len(undefined)} undefined (deviation 26); --write added {sum(written)} lines on "
        f"{len(written)} ledgers; bean-price's requests by service: {dict(sorted(services.items()))}"
    )
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
