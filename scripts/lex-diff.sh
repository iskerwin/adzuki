#!/bin/bash
# Diff adzuki's tokens against Python Beancount's for each file given.
# Prints the first differences per file; exits 1 if any file differs.
set -u
cd "$(dirname "$0")/.."
cargo build -q --release -p adzuki-cli || exit 2
status=0
for f in "$@"; do
    py=$(cd oracle && uv run -q lex.py "$f") || { echo "$f: oracle failed"; status=1; continue; }
    rs=$(target/release/adzuki tokens "$f")
    if [ "$py" = "$rs" ]; then
        echo "same  $(printf '%s\n' "$py" | wc -l | tr -d ' ') tokens  $f"
    else
        echo "DIFF  $f"
        diff <(printf '%s\n' "$py") <(printf '%s\n' "$rs") | head -10
        status=1
    fi
done
exit $status
