"""Check that pages with amounts hidden tell nothing about them.

  uv run veil_diff.py ADZUKI LEDGER...

Each ledger is served as it is and with every amount of money three times as large. With amounts hidden, each page of one
has to be the same, byte for byte, as that page of the other; with amounts shown, some have to differ. All the pages the
ledger's own pages lead to are read, by the month, by the year and as a whole.
"""

from __future__ import annotations

import html
import re
import shutil
import subprocess
import sys
import tempfile
import urllib.error
import urllib.parse
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from decimal import Decimal
from pathlib import Path

NUMBER = r"[-+]?\d[\d,]*(?:\.\d+)?"
# an account and its amount; a cost and a price each are left as they are, those of a whole lot aren't
LEG = re.compile(rf"^(\s+(?:[!*]\s+)?[^\s\";]+:[^\s\";]+\s+)({NUMBER})(\s*[A-Z])", re.M)
WHOLE = re.compile(rf"(@@\s*|\{{\{{\s*)({NUMBER})(\s*[A-Z])")
BALANCE = re.compile(rf"^(\d{{4}}-\d\d-\d\d\s+balance\s+\S+\s+)({NUMBER})((?:\s*~\s*)?)((?:{NUMBER})?)(\s*[A-Z])", re.M)
CUSTOM = re.compile(rf"^(\d{{4}}-\d\d-\d\d\s+custom\s+\"(?:budget|recurring|goal)\".*)$", re.M)
SAID = re.compile(rf"(?<![\w\-:.])({NUMBER})(\s+[A-Z]{{3}}\b)")
META = re.compile(rf"^(\s+[a-z][\w-]*:\s*)({NUMBER})(\s*[A-Z]{{3}}\b)", re.M)


def more(s: str) -> str:
    return str(Decimal(s.replace(",", "")) * 3)


def larger(text: str) -> str:
    text = LEG.sub(lambda m: m[1] + more(m[2]) + m[3], text)
    text = WHOLE.sub(lambda m: m[1] + more(m[2]) + m[3], text)
    text = BALANCE.sub(lambda m: m[1] + more(m[2]) + m[3] + (more(m[4]) if m[4] else "") + m[5], text)
    text = CUSTOM.sub(lambda m: SAID.sub(lambda n: more(n[1]) + n[2], m[1]), text)
    return META.sub(lambda m: m[1] + more(m[2]) + m[3], text)


class Served:
    def __init__(self, adzuki: str, ledger: Path):
        self.p = subprocess.Popen([adzuki, "serve", "--port", "0", "--today", "2026-12-27", str(ledger)], stdout=subprocess.PIPE, text=True)
        self.base = self.p.stdout.readline().strip().rstrip("/")

    def get(self, path: str, veil: bool = True) -> str:
        r = urllib.request.Request(self.base + path, headers={"Cookie": "rava-veil=on" if veil else "", "Accept-Language": "en"})
        try:
            with urllib.request.urlopen(r, timeout=30) as a:
                body, kind = a.read().decode(errors="replace"), a.headers["Content-Type"]
        except urllib.error.HTTPError as e:
            body, kind = f"{e.code} " + e.read().decode(errors="replace"), "text/html"
        if "text/html" not in kind:
            return ""
        body = body.replace(self.base, "")
        # each run's own, and the mark of a source that is sent back with a change to it
        return re.sub(r'data-(token|version|was)="[^"]*"', "", body)

    def stop(self) -> None:
        self.p.kill()
        self.p.wait()


# what isn't a page, or is one the user asks for with its amounts
APART = re.compile(r"^/(document|download|export|backup|static|open|api)|\.(csv|xlsx)|^/journal/export")


def check(adzuki: str, ledger: Path, at: Path) -> tuple[int, int, list[str]]:
    roots = []
    for name, change in (("one", str), ("three", larger)):
        root = at / name / "ledger"
        shutil.copytree(ledger.parent, root)
        for p in root.rglob("*.beancount"):
            p.write_text(change(p.read_text(errors="surrogateescape")), errors="surrogateescape")
        main = root / ledger.name
        # what is left over of an entry is three times as large too: it is an error in both or in neither
        with main.open("a") as f:
            f.write('\noption "inferred_tolerance_multiplier" "20"\n')
        roots.append(main)
    a, b = Served(adzuki, roots[0]), Served(adzuki, roots[1])
    wrong, differ = [], 0
    try:
        places = [q(str(at / n)) for n in ("one", "three") for q in (str, lambda p: urllib.parse.quote(p, safe=""), urllib.parse.quote)]
        plain = lambda s: re.sub("|".join(map(re.escape, places)), "", s)
        queue, seen = ["/overview/"], {"/overview/"}
        read = 0
        with ThreadPoolExecutor(6) as pool:
            def both(path):
                return path, plain(a.get(path)), plain(b.get(path)), plain(a.get(path, False)) != plain(b.get(path, False))
            while queue and read < 700:
                now, queue = queue[:60], queue[60:]
                for path, x, y, apart in pool.map(both, now):
                    read += 1
                    differ += apart
                    if x != y:
                        i = next((i for i, (c, d) in enumerate(zip(x, y)) if c != d), min(len(x), len(y)))
                        wrong.append(f"{ledger.name} {path}\n    {x[max(0, i - 90):i + 60]!r}\n    {y[max(0, i - 20):i + 60]!r}")
                    for h in re.findall(r'href="([^"#]*)', x):
                        h = html.unescape(h)
                        # a few of each kind of page is enough
                        kind = re.sub(r"\d+", "0", h.split("?")[0]), tuple(sorted(re.findall(r"[?&](\w+)=", h)))
                        if h.startswith("/") and h not in seen and not APART.search(h) and kinds.setdefault(kind, 0) < 12:
                            kinds[kind] += 1
                            seen.add(h)
                            queue.append(h)
    finally:
        a.stop()
        b.stop()
    return read, differ, wrong


kinds: dict = {}


def main() -> int:
    adzuki, *ledgers = sys.argv[1:]
    pages = apart = 0
    wrong: list[str] = []
    for name in ledgers:
        kinds.clear()
        with tempfile.TemporaryDirectory() as t:
            read, differ, bad = check(str(Path(adzuki).resolve()), Path(name).resolve(), Path(t).resolve())
        pages, apart = pages + read, apart + differ
        wrong += bad
        print(f"{Path(name).name}: {read} pages, {differ} with amounts that differ when shown, {len(bad)} that tell")
        if not differ:
            wrong.append(f"{name}: nothing differs even with amounts shown")
    for w in wrong[:25]:
        print(w)
    print(f"{pages} pages, {len(wrong)} wrong")
    return bool(wrong)


if __name__ == "__main__":
    sys.exit(main())
