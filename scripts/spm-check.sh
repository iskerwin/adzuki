#!/bin/sh
# Check build/apple/AdzukiFFI.zip (or the zip given) works as Ledger X uses it: unzipped into an SPM
# package as a binary target plus a target for its Swift sources, beside a path
# dependency with unsafe flags (as LedgerKit has), then call loadLedger.
set -eu
cd "$(dirname "$0")/.."
ZIP="${1:-$PWD/build/apple/AdzukiFFI.zip}"
PKG=build/spm-check
rm -rf "$PKG" && mkdir -p "$PKG/c/Vendor" "$PKG/c/Sources/Use" "$PKG/dep/Sources/Dep"
(cd "$PKG/c/Vendor" && unzip -q "$ZIP")
cat > "$PKG/dep/Package.swift" <<'SWIFT'
// swift-tools-version:5.9
import PackageDescription
let package = Package(name: "Dep", platforms: [.macOS(.v14)], products: [.library(name: "Dep", targets: ["Dep"])],
    targets: [.target(name: "Dep", swiftSettings: [.unsafeFlags(["-strict-concurrency=targeted"])])])
SWIFT
echo 'public let dep = 1' > "$PKG/dep/Sources/Dep/Dep.swift"
cat > "$PKG/c/Package.swift" <<'SWIFT'
// swift-tools-version:5.9
import PackageDescription
let package = Package(name: "C", platforms: [.macOS(.v14)], dependencies: [.package(path: "../dep")],
    targets: [
        .binaryTarget(name: "AdzukiFFI", path: "Vendor/AdzukiFFI.xcframework"),
        .target(name: "Adzuki", dependencies: ["AdzukiFFI"], path: "Vendor/Sources"),
        .executableTarget(name: "Use", dependencies: ["Adzuki", .product(name: "Dep", package: "Dep")]),
    ])
SWIFT
cat > "$PKG/c/Sources/Use/main.swift" <<'SWIFT'
import Adzuki
import Dep
final class One: FileSource, @unchecked Sendable {
    func read(path: String) throws -> String { "2025-01-01 open Assets:Cash\n" }
    func glob(pattern: String) throws -> [String] { [] }
    func exists(path: String) -> Bool { true }
    func walk(top: String) throws -> [WalkDir] { [] }
}
let n = loadLedger(root: "/one.bean", source: One()).directives.count
guard n == 1, dep == 1, RavaDesign.Radius.l == 16 else { fatalError("loaded \(n)") }
print("spm check: ok (adzuki \(version()))")
SWIFT
swift run -q --package-path "$PKG/c" Use
