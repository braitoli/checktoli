#!/bin/sh
# Đóng gói KiemTraMac.app (universal: Apple Silicon + Intel, macOS 12 trở lên) thành zip và DMG.
set -eu
cd "$(dirname "$0")/.."
export CARGO_TARGET_DIR="$PWD/target" MACOSX_DEPLOYMENT_TARGET=12.0
ver=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
out=dist/KiemTraMac
app=$out/KiemTraMac.app
rm -rf dist
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" dist/obj

for pair in aarch64:arm64 x86_64:x86_64; do
    rust=${pair%:*}-apple-darwin arch=${pair#*:}
    cargo build --release --lib --target "$rust"
    xcrun swiftc -O -whole-module-optimization -parse-as-library \
        -target "$arch-apple-macos$MACOSX_DEPLOYMENT_TARGET" \
        -import-objc-header app/bridge.h app/*.swift \
        "target/$rust/release/libkiemtramac.a" \
        -framework IOKit -framework Metal -framework CoreFoundation -liconv \
        -o "dist/obj/KiemTraMac-$arch"
done
lipo -create dist/obj/KiemTraMac-arm64 dist/obj/KiemTraMac-x86_64 -output "$app/Contents/MacOS/kiemtramac"
strip -x "$app/Contents/MacOS/kiemtramac"
cp scripts/Info.plist "$app/Contents/Info.plist"
[ -f assets/AppIcon.icns ] && cp assets/AppIcon.icns "$app/Contents/Resources/"
cp -R packs "$app/Contents/Resources/"
cp HUONG-DAN.html "$out/"
rm -rf dist/obj
codesign --force --sign - "$app"
codesign --verify --strict "$app"

name="KiemTraMac-v$ver-macos-universal"
ditto -c -k --keepParent "$out" "dist/$name.zip"
hdiutil create -quiet -volname KiemTraMac -fs HFS+ -format UDZO -srcfolder "$out" "dist/$name.dmg"
(cd dist && for f in "$name.zip" "$name.dmg"; do shasum -a 256 "$f" > "$f.sha256"; done)
lipo -archs "$app/Contents/MacOS/kiemtramac"
ls -lh dist
