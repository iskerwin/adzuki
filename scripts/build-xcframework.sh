#!/bin/sh
# Build AdzukiFFI.xcframework (iOS device, iOS simulator, macOS universal) and
# the Swift bindings into build/apple/, and zip both as AdzukiFFI.zip (what a
# release carries). Needs rustup with the targets in
# rust-toolchain.toml, and Xcode.
set -eu
cd "$(dirname "$0")/.."
OUT=build/apple
LIB=libadzuki_ffi.a
TARGETS="aarch64-apple-ios aarch64-apple-ios-sim aarch64-apple-darwin x86_64-apple-darwin"

if ! command -v rustup >/dev/null; then
    echo "build-xcframework: rustup is required to build for iOS" >&2
    exit 1
fi
rustup target add $TARGETS >/dev/null

for t in $TARGETS; do
    cargo build -p adzuki-ffi --release --target "$t"
done

rm -rf "$OUT" && mkdir -p "$OUT/bindings" "$OUT/headers" "$OUT/macos"
cargo run -q -p uniffi-bindgen -- generate \
    --library "target/aarch64-apple-darwin/release/$LIB" --language swift --out-dir "$OUT/bindings"
cp "$OUT/bindings/"*.h "$OUT/headers/"
cp "$OUT/bindings/adzuki_ffiFFI.modulemap" "$OUT/headers/module.modulemap"

lipo -create -output "$OUT/macos/$LIB" \
    "target/aarch64-apple-darwin/release/$LIB" "target/x86_64-apple-darwin/release/$LIB"

xcodebuild -create-xcframework \
    -library "target/aarch64-apple-ios/release/$LIB" -headers "$OUT/headers" \
    -library "target/aarch64-apple-ios-sim/release/$LIB" -headers "$OUT/headers" \
    -library "$OUT/macos/$LIB" -headers "$OUT/headers" \
    -output "$OUT/AdzukiFFI.xcframework"

du -sh "$OUT/AdzukiFFI.xcframework"/*/"$LIB"

# The zip: AdzukiFFI.xcframework/, and in Sources/ the bindings and their packed reader.
mkdir -p "$OUT/zip/Sources"
cp -R "$OUT/AdzukiFFI.xcframework" "$OUT/zip/"
cp "$OUT/bindings/adzuki_ffi.swift" apple/AdzukiPacked.swift "$OUT/zip/Sources/"
(cd "$OUT/zip" && zip -qrX ../AdzukiFFI.zip AdzukiFFI.xcframework Sources)
shasum -a 256 "$OUT/AdzukiFFI.zip"
