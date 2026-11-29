#!/bin/sh
# Build the FFI for this Mac, generate Swift bindings, compile and run apple/smoke.
set -eu
cd "$(dirname "$0")/.."
OUT=build/smoke
cargo build -q -p adzuki-ffi --release
rm -rf "$OUT" && mkdir -p "$OUT"
cargo run -q -p uniffi-bindgen -- generate \
    --library target/release/libadzuki_ffi.a --language swift --out-dir "$OUT"
swiftc -O -I "$OUT" -Xcc -fmodule-map-file="$OUT/adzuki_ffiFFI.modulemap" \
    "$OUT/adzuki_ffi.swift" apple/AdzukiPacked.swift apple/smoke/main.swift \
    target/release/libadzuki_ffi.a -o "$OUT/smoke"
"$OUT/smoke"
