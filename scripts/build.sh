#!/bin/sh
# Packages Checktoli.app (universal: Apple Silicon + Intel, macOS 12 or later) as a zip and a DMG.
set -eu
cd "$(dirname "$0")/.."
export CARGO_TARGET_DIR="$PWD/target" MACOSX_DEPLOYMENT_TARGET=12.0
ver=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
out=dist/Checktoli
app=$out/Checktoli.app
rm -rf dist
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" dist/obj

for pair in aarch64:arm64 x86_64:x86_64; do
    rust=${pair%:*}-apple-darwin arch=${pair#*:}
    cargo build --release --lib --bin checktoli --target "$rust"
    xcrun swiftc -O -whole-module-optimization -parse-as-library \
        -target "$arch-apple-macos$MACOSX_DEPLOYMENT_TARGET" \
        -import-objc-header app/bridge.h app/*.swift \
        "target/$rust/release/libchecktoli.a" \
        -framework IOKit -framework Metal -framework CoreFoundation -liconv \
        -o "dist/obj/Checktoli-$arch"
done
lipo -create dist/obj/Checktoli-arm64 dist/obj/Checktoli-x86_64 -output "$app/Contents/MacOS/checktoli"
strip -x "$app/Contents/MacOS/checktoli"
lipo -create target/aarch64-apple-darwin/release/checktoli target/x86_64-apple-darwin/release/checktoli -output "$app/Contents/MacOS/checktoli-cli"
strip -x "$app/Contents/MacOS/checktoli-cli"
cp scripts/Info.plist "$app/Contents/Info.plist"
[ -f assets/AppIcon.icns ] && cp assets/AppIcon.icns "$app/Contents/Resources/"
cp -R packs scripts/lproj/*.lproj "$app/Contents/Resources/"
cp GUIDE.md LICENSE "$out/"
rm -rf dist/obj
codesign --force --sign - "$app/Contents/MacOS/checktoli-cli"
codesign --force --sign - "$app"
codesign --verify --strict --deep "$app"

name="Checktoli-v$ver-macos-universal"
ditto -c -k --keepParent "$out" "dist/$name.zip"
hdiutil create -quiet -volname Checktoli -fs HFS+ -format UDZO -srcfolder "$out" "dist/$name.dmg"
(cd dist && for f in "$name.zip" "$name.dmg"; do shasum -a 256 "$f" > "$f.sha256"; done)
lipo -archs "$app/Contents/MacOS/checktoli"
lipo -archs "$app/Contents/MacOS/checktoli-cli"
ls -lh dist
