#!/bin/sh
# Fetch Beancount's sources at the pinned tag into a cache, never into this repo
# (Beancount is GPL-2.0; adzuki is Apache-2.0). Prints the checkout path.
#
# Most of Beancount's test ledgers live in Python docstrings, not .beancount
# files; oracle/extract_corpus.py pulls them out.
set -eu
TAG=3.2.3
COMMIT=eeda2aa2a3204ffb980dab11220b2abde5e80b38
DIR="${ADZUKI_CACHE:-${XDG_CACHE_HOME:-$HOME/.cache}/adzuki}/beancount-$TAG"

if [ ! -d "$DIR/.git" ]; then
    mkdir -p "$(dirname "$DIR")"
    git clone --quiet --depth 1 --branch "$TAG" https://github.com/beancount/beancount.git "$DIR"
fi
actual=$(git -C "$DIR" rev-parse HEAD)
if [ "$actual" != "$COMMIT" ]; then
    echo "fetch-corpus: $DIR is at $actual, expected $COMMIT" >&2
    exit 1
fi
echo "$DIR"
