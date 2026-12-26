"""Check that the foundation's interfaces change only with a new version.

Each interface in docs/interfaces.toml lists the files that define it (and, optionally, a pattern its items must
match). Its public surface is every `pub` item there (signatures, and the bodies of public structs and enums), with
comments, spacing and private struct fields dropped; the recorded hash is of that surface.

  uv run --no-project scripts/check-interfaces.py           fail if a surface differs from its recorded hash, or
                                                             if a hash changed against BASE without a new version
  uv run --no-project scripts/check-interfaces.py --bump NAME VERSION
                                                             record NAME's new surface under VERSION

BASE is origin/main's docs/interfaces.toml when it exists (`--base REF` to choose another).
"""

from __future__ import annotations

import argparse
import hashlib
import re
import subprocess
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TOML = ROOT / "docs" / "interfaces.toml"


def read_now(f: str) -> str | None:
    p = ROOT / f
    return p.read_text() if p.exists() else None


def read_at(ref: str):
    def read(f: str) -> str | None:
        r = subprocess.run(["git", "show", f"{ref}:{f}"], cwd=ROOT, capture_output=True, text=True)
        return r.stdout if r.returncode == 0 else None
    return read


def surface(files: list[str], pattern: str | None, read=read_now) -> list[str]:
    out: list[str] = []
    want = re.compile(pattern) if pattern else None
    for f in files:
        text = read(f)
        if text is None:
            continue
        lines = text.splitlines()
        i = 0
        while i < len(lines):
            line = lines[i].split("//")[0].rstrip()
            s = line.strip()
            if s.startswith("pub ") and not s.startswith("pub(") and (want is None or want.search(s)):
                item = [s]
                indent = len(line) - len(line.lstrip())
                is_struct = re.match(r"pub struct\b", s) is not None
                if re.match(r"pub (struct|enum|trait)\b", s) and s.endswith("{"):
                    # the body, to the closing brace at the same indent
                    while i + 1 < len(lines):
                        i += 1
                        body = lines[i].split("//")[0].rstrip()
                        if body.strip() == "}" and len(body) - len(body.lstrip()) == indent:
                            break
                        b = body.strip()
                        # a struct's private fields are not part of its surface
                        if b and not b.startswith(("#[", "///")) and (not is_struct or b.startswith("pub ")):
                            item.append(b)
                elif s.startswith("pub fn") or s.startswith("pub const fn"):
                    # the signature, to its opening brace
                    while not item[-1].endswith("{") and i + 1 < len(lines):
                        i += 1
                        item.append(lines[i].split("//")[0].strip())
                    item[-1] = item[-1].rstrip("{").rstrip()
                out.append(" ".join(item))
            i += 1
    return out


def digest(items: list[str]) -> str:
    return hashlib.sha256("\n".join(items).encode()).hexdigest()[:16]


def load(text: str) -> dict:
    return tomllib.loads(text)["interface"]


def write(interfaces: dict) -> None:
    out = ["# The foundation's interfaces (docs/foundation.md): a change to one's public surface needs a new version.",
           "# Checked by scripts/check-interfaces.py; record a change with --bump NAME VERSION.", ""]
    for name, i in interfaces.items():
        out.append(f"[interface.{name}]")
        out.append(f'version = "{i["version"]}"')
        out.append("files = [" + ", ".join(f'"{f}"' for f in i["files"]) + "]")
        if i.get("pattern"):
            out.append(f"pattern = '{i['pattern']}'")
        out.append(f'hash = "{i["hash"]}"')
        out.append("")
    TOML.write_text("\n".join(out))


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--bump", nargs=2, metavar=("NAME", "VERSION"))
    ap.add_argument("--base", default="origin/main")
    a = ap.parse_args()
    interfaces = load(TOML.read_text())
    if a.bump:
        name, version = a.bump
        i = interfaces[name]
        i["hash"] = digest(surface(i["files"], i.get("pattern")))
        i["version"] = version
        write(interfaces)
        print(f"{name} {version} {i['hash']}")
        return 0
    bad = 0
    for name, i in interfaces.items():
        h = digest(surface(i["files"], i.get("pattern")))
        if h != i["hash"]:
            bad += 1
            print(f"{name}: its public surface changed (recorded {i['hash']}, now {h}); record it with a new version: --bump {name} VERSION")
    r = subprocess.run(["git", "show", f"{a.base}:docs/interfaces.toml"], cwd=ROOT, capture_output=True, text=True)
    if r.returncode == 0:
        for name, old in load(r.stdout).items():
            new = interfaces.get(name)
            # both surfaces computed now, from each side's own files, so a change to this script can't look like one
            then = digest(surface(old["files"], old.get("pattern"), read_at(a.base)))
            now = digest(surface(new["files"], new.get("pattern"))) if new else None
            if new and now != then and new["version"] == old["version"]:
                bad += 1
                print(f"{name}: surface changed since {a.base} but the version is still {old['version']}")
    print("interfaces as recorded" if not bad else f"{bad} interface problem(s)")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
