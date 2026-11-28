"""Extract the test ledgers Beancount keeps in docstrings into a corpus folder.

Usage: uv run extract_corpus.py BEANCOUNT_CHECKOUT OUT_DIR

Beancount's tests decorate functions with `@parser.parse_doc` or
`@loader.load_doc`; the docstring is the ledger, dedented. Each becomes
OUT_DIR/<test file>__<class>__<function>.beancount. The corpus is GPL-2.0
like Beancount, so it lives in a cache and is never committed here.
"""

import ast
import sys
import textwrap
from pathlib import Path

DECORATORS = {"parse_doc", "load_doc"}


def decorator_name(d: ast.expr) -> str | None:
    if isinstance(d, ast.Call):
        d = d.func
    if isinstance(d, ast.Attribute):
        return d.attr
    if isinstance(d, ast.Name):
        return d.id
    return None


def main() -> int:
    src, out = Path(sys.argv[1]), Path(sys.argv[2])
    out.mkdir(parents=True, exist_ok=True)
    for old in out.glob("*.beancount"):
        old.unlink()
    count = 0
    for test in sorted(src.joinpath("beancount").rglob("*_test.py")):
        tree = ast.parse(test.read_text(encoding="utf-8"))
        rel = test.relative_to(src).with_suffix("").as_posix().replace("/", ".")
        for cls in [n for n in ast.walk(tree) if isinstance(n, ast.ClassDef)]:
            for fn in cls.body:
                if not isinstance(fn, ast.FunctionDef):
                    continue
                if not any(decorator_name(d) in DECORATORS for d in fn.decorator_list):
                    continue
                doc = ast.get_docstring(fn, clean=False)
                if doc is None:
                    continue
                name = f"{rel}__{cls.name}__{fn.name}.beancount"
                out.joinpath(name).write_text(textwrap.dedent(doc), encoding="utf-8")
                count += 1
    print(f"{count} ledgers in {out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
