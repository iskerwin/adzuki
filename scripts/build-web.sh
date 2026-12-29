#!/bin/sh
# Build Rava for a browser with no server (docs/browser.md): build/web, to be served as it is at the root of an address.
# Needs a Rust toolchain with the target wasm32-wasip1.
set -eu
cd "$(dirname "$0")/.."
RUSTFLAGS="-C link-arg=-zstack-size=16777216" \
    cargo build -q --profile web -p adzuki-web --target wasm32-wasip1 --target-dir target/web
rm -rf build/web
mkdir -p build
cp -R web build/web
cp target/web/wasm32-wasip1/web/adzuki_web.wasm build/web/open/adzuki.wasm
cp crates/adzuki-rava/static/rava.css build/web/open/rava.css
# The ledger picker runs before the worker can serve the embedded fonts.
cp crates/adzuki-rava/static/inter.woff2 crates/adzuki-rava/static/han.ttf crates/adzuki-rava/static/fonts-LICENSE build/web/open/
# A fresh browser hasn't installed the worker that normally serves these pages.
pages="overview income-statement balance-sheet trial-balance payees statistics journal accounts planning documents events holdings prices editor query options errors add import claims people history sync"
sed "s|^<html>$|<html data-pages=\"$pages\">|" web/open/index.html > build/web/open/index.html
for page in $pages; do
    mkdir -p "build/web/$page"
    cp build/web/open/index.html "build/web/$page/index.html"
done
cp web/open/index.html build/web/404.html
# a new build is a new cache: the service worker loads all of it again
SUM=$(find build/web -type f | sort | xargs cat | shasum -a 256 | cut -c1-12)
sed -i.bak "s/adzuki-dev/adzuki-$SUM/" build/web/sw.js
rm build/web/sw.js.bak
