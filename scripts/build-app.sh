#!/bin/sh
# Build Rava's desktop app (docs/rava.md) for this Mac: build/Rava.app. Needs the Command Line Tools only.
# `--smoke` builds apple/rava-smoke around the same sources instead, under a name and an identifier of its own.
set -eu
cd "$(dirname "$0")/.."
NAME=Rava ID=dev.adzuki.rava MAIN=apple/rava/main.swift
[ "${1:-}" = --smoke ] && NAME=RavaSmoke ID=dev.adzuki.rava-smoke MAIN=apple/rava-smoke/main.swift
VERSION=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\([0-9.]*\).*/\1/p' Cargo.toml)
APP=build/$NAME.app
cargo build -q --release -p adzuki-cli
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Helpers" "$APP/Contents/Resources"
cp target/release/adzuki "$APP/Contents/Helpers/adzuki"
swiftc -O -swift-version 5 -target "$(uname -m)-apple-macosx13.0" \
    apple/rava/Engine.swift apple/rava/Page.swift apple/rava/App.swift "$MAIN" -o "$APP/Contents/MacOS/$NAME"
if [ ! -f build/Rava.icns ] || [ apple/rava/icon.swift -nt build/Rava.icns ]; then
    swift apple/rava/icon.swift build/Rava.iconset
    iconutil -c icns build/Rava.iconset -o build/Rava.icns
fi
cp build/Rava.icns "$APP/Contents/Resources/Rava.icns"
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
<key>CFBundleName</key><string>$NAME</string>
<key>CFBundleIdentifier</key><string>$ID</string>
<key>CFBundleExecutable</key><string>$NAME</string>
<key>CFBundleIconFile</key><string>Rava</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$VERSION</string>
<key>CFBundleVersion</key><string>$VERSION</string>
<key>CFBundleDevelopmentRegion</key><string>en</string>
<key>CFBundleLocalizations</key><array><string>en</string><string>zh-Hans</string></array>
<key>LSMinimumSystemVersion</key><string>13.0</string>
<key>LSApplicationCategoryType</key><string>public.app-category.finance</string>
<key>NSHighResolutionCapable</key><true/>
<key>NSAppTransportSecurity</key><dict><key>NSAllowsLocalNetworking</key><true/></dict>
$([ "$NAME" = Rava ] && cat <<TYPES
<key>UTImportedTypeDeclarations</key><array><dict>
<key>UTTypeIdentifier</key><string>io.github.beancount.ledger</string>
<key>UTTypeDescription</key><string>Beancount ledger</string>
<key>UTTypeConformsTo</key><array><string>public.plain-text</string></array>
<key>UTTypeTagSpecification</key><dict><key>public.filename-extension</key><array><string>beancount</string><string>bean</string></array></dict>
</dict></array>
<key>CFBundleDocumentTypes</key><array><dict>
<key>CFBundleTypeName</key><string>Beancount ledger</string>
<key>CFBundleTypeRole</key><string>Editor</string>
<key>LSHandlerRank</key><string>Alternate</string>
<key>LSItemContentTypes</key><array><string>io.github.beancount.ledger</string></array>
</dict></array>
TYPES
)
</dict>
</plist>
PLIST
plutil -lint -s "$APP/Contents/Info.plist"
codesign --force -s - "$APP/Contents/Helpers/adzuki"
codesign --force -s - "$APP"
codesign --verify --deep --strict "$APP"
echo "$APP"
