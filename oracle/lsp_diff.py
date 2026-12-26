"""The language server's diagnostics equal `adzuki check --format json`, its formatting `adzuki format`
(docs/editor.md, M3a).

For each ledger: start `adzuki lsp`, agree on UTF-8 positions, name the ledger and open it; the diagnostics it
publishes, file by file and in order, must be check's, each at its place (bytes), or a diagnostic without one at the
root's first line, with the same code and message. The root with the server's formatting edits applied must be
`adzuki format --stdout`'s.

    uv run lsp_diff.py BINARY LEDGER_OR_DIR...
"""

from __future__ import annotations

import argparse
import json
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from urllib.parse import quote, unquote


def ledgers(paths: list[str]) -> list[Path]:
    out = []
    for p in map(Path, paths):
        if p.is_dir():
            out += sorted(f for f in p.rglob("*") if f.suffix in (".beancount", ".bean", ".adzuki"))
        else:
            out.append(p)
    return out


# ledgers whose formatting wasn't compared: `adzuki format --stdout` refused them
formatting_skipped: list[Path] = []


def frame(msg: dict) -> bytes:
    body = json.dumps(msg).encode()
    return b"Content-Length: %d\r\n\r\n" % len(body) + body


def read(stream) -> dict:
    length = None
    while True:
        line = stream.readline()
        if not line:
            raise EOFError("the server closed its output")
        if line in (b"\r\n", b"\n"):
            break
        if line.lower().startswith(b"content-length:"):
            length = int(line.split(b":")[1])
    return json.loads(stream.read(length))


def server(binary: str, root: Path, text: str) -> tuple[list[dict], list[dict]]:
    """What the server publishes after opening `root`, as (uri, diagnostics) notifications, and its formatting
    edits."""
    p = subprocess.Popen([binary, "lsp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
    uri = "file://" + quote(str(root))
    for m in [
        {"jsonrpc": "2.0", "id": 1, "method": "initialize",
         "params": {"capabilities": {"general": {"positionEncodings": ["utf-8"]}},
                    "initializationOptions": {"ledger": str(root)}}},
        {"jsonrpc": "2.0", "method": "initialized", "params": {}},
        {"jsonrpc": "2.0", "method": "textDocument/didOpen",
         "params": {"textDocument": {"uri": uri, "languageId": "beancount", "version": 1, "text": text}}},
        # reads the ledger, so the server loads it and publishes its diagnostics first
        {"jsonrpc": "2.0", "id": 4, "method": "textDocument/foldingRange", "params": {"textDocument": {"uri": uri}}},
        {"jsonrpc": "2.0", "id": 2, "method": "textDocument/formatting",
         "params": {"textDocument": {"uri": uri}, "options": {"tabSize": 2, "insertSpaces": True}}},
        # answered after everything before it
        {"jsonrpc": "2.0", "id": 3, "method": "shutdown"},
    ]:
        p.stdin.write(frame(m))
    p.stdin.flush()
    published, edits = [], []
    while True:
        m = read(p.stdout)
        if m.get("method") == "textDocument/publishDiagnostics":
            published.append(m["params"])
        if m.get("id") == 2:
            edits = m["result"]
        if m.get("id") == 3:
            break
    p.stdin.write(frame({"jsonrpc": "2.0", "method": "exit"}))
    p.stdin.close()
    p.wait(timeout=30)
    return published, edits


def offset(text: bytes, pos: dict) -> int:
    start = 0
    for _ in range(pos["line"]):
        start = text.index(b"\n", start) + 1
    return start + pos["character"]


def first_line(text: bytes) -> tuple[int, int]:
    end = text.find(b"\n")
    return 0, len(text) if end < 0 else end


SKIP = "skipped: "


def compare(binary: str, root: Path) -> str | None:
    """None when equal, else the first difference, or why it was skipped (SKIP...)."""
    root = root.resolve()
    raw = root.read_bytes()
    try:
        text = raw.decode()
    except UnicodeDecodeError:
        return SKIP + "not UTF-8"
    r = subprocess.run([binary, "check", "--format", "json", str(root)], capture_output=True, text=True, timeout=120)
    want: dict[str, list] = {}
    for d in json.loads(r.stdout):
        p = d["place"]
        if p:
            file, at = p["file"], (p["start"], p["end"])
        else:
            file, at = str(root), first_line(raw)
        want.setdefault(file, []).append((at, d["code"], d["message"]))
    got: dict[str, list] = {}
    texts: dict[str, bytes] = {}
    published, edits = server(binary, root, text)
    formatted = bytearray(raw)
    for e in sorted(edits, key=lambda e: offset(raw, e["range"]["start"]), reverse=True):
        formatted[offset(raw, e["range"]["start"]):offset(raw, e["range"]["end"])] = e["newText"].encode()
    f = subprocess.run([binary, "format", "--stdout", str(root)], capture_output=True, timeout=120)
    if f.returncode != 0:
        formatting_skipped.append(root)
    elif bytes(formatted) != f.stdout:
        return f"formatting: the server's edits give {len(formatted)} bytes, adzuki format {len(f.stdout)}"
    for n in published:
        file = unquote(n["uri"].removeprefix("file://"))
        if not n["diagnostics"]:
            continue
        t = texts.setdefault(file, Path(file).read_bytes() if Path(file).exists() else b"")
        got[file] = [((offset(t, d["range"]["start"]), offset(t, d["range"]["end"])), d["code"], d["message"])
                     for d in n["diagnostics"]]
    if got == want:
        return None
    for file in sorted(set(got) | set(want)):
        g, w = got.get(file, []), want.get(file, [])
        if g != w:
            bad = next((i for i, (x, y) in enumerate(zip(w, g)) if x != y), min(len(w), len(g)))
            return (f"{file}: diagnostic {bad}: check {w[bad] if bad < len(w) else '(none)'}, "
                    f"server {g[bad] if bad < len(g) else '(none)'}")[:600]
    return "different files"


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("binary")
    ap.add_argument("paths", nargs="+")
    ap.add_argument("--show", type=int, default=10)
    a = ap.parse_args()
    files = ledgers(a.paths)
    with ThreadPoolExecutor(8) as pool:
        results = list(pool.map(lambda f: (f, compare(a.binary, f)), files))
    skipped = [f for f, d in results if d and d.startswith(SKIP)]
    bad = [(f, d) for f, d in results if d and not d.startswith(SKIP)]
    for f, d in bad[: a.show]:
        print(f"DIFFER {f}\n  {d}")
    equal = len(files) - len(bad) - len(skipped)
    print(f"{equal} equal, {len(bad)} differ, {len(skipped)} skipped (not UTF-8), of {len(files)} ledgers; "
          f"formatting not compared on {len(formatting_skipped)} (adzuki format refuses them)")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
