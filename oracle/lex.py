"""Print Python Beancount's tokens for one file, one JSON array per line.

Usage: uv run lex.py FILE

Each line is [type, line, text, value]: the token name as `lex_iter` gives
it, its line (EOL reports the line after it, as Beancount does), its source
text, and its value as a string (null for tokens without one).
`adzuki lex --python FILE` prints the same format.
"""

import json
import sys

from beancount.parser import lexer


def value(v):
    if v is None or isinstance(v, str):
        return v
    return str(v)


def main() -> int:
    out = sys.stdout
    for kind, line, text, val in lexer.lex_iter(sys.argv[1]):
        out.write(json.dumps([kind, line, text.decode("utf-8", "backslashreplace"), value(val)], ensure_ascii=False, separators=(",", ":")))
        out.write("\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
