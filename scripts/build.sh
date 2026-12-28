#!/bin/bash
# Dựng KiemTraMac.app (arm64, ký ad-hoc) và đóng gói dist/KiemTraMac.zip để chép ra USB.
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
ditto -c -k --norsrc --noextattr --keepParent dist/KiemTraMac dist/KiemTraMac.zip
shasum -a 256 dist/KiemTraMac.zip
