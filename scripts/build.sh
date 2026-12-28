#!/bin/bash
# Dựng KiemTraMac.app (arm64, ký ad-hoc) và đóng gói dist/KiemTraMac-v<phiên bản>-macos-arm64.{zip,dmg} (+ .sha256).
set -euo pipefail
cd "$(dirname "$0")/.."
export MACOSX_DEPLOYMENT_TARGET=13.0
export CARGO_TARGET_DIR="$PWD/target"
cargo build --release --target aarch64-apple-darwin
rm -rf dist && mkdir -p dist/KiemTraMac/KiemTraMac.app/Contents/MacOS
app=dist/KiemTraMac/KiemTraMac.app
cp target/aarch64-apple-darwin/release/kiemtramac "$app/Contents/MacOS/"
cp scripts/Info.plist "$app/Contents/"
codesign --force --sign - "$app"
codesign --verify --strict "$app"
cp HUONG-DAN.html dist/KiemTraMac/
ver=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml)
zip="KiemTraMac-v$ver-macos-arm64.zip"
ditto -c -k --norsrc --noextattr --keepParent dist/KiemTraMac "dist/$zip"
(cd dist && shasum -a 256 "$zip" | tee "$zip.sha256")
dmg="${zip%.zip}.dmg"
hdiutil create -quiet -volname KiemTraMac -srcfolder dist/KiemTraMac -fs HFS+ -format UDZO "dist/$dmg"
(cd dist && shasum -a 256 "$dmg" | tee "$dmg.sha256")
