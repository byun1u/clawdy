#!/bin/sh
# Builds macos/build/Clawdy.app: release binaries, Info.plist, shared data. Ad-hoc signed unless
# CLAWDY_SIGN_ID names a "Developer ID Application" identity (docs/macos.md §8).
# Usage: macos/bundle.sh
set -eu
cd "$(dirname "$0")"
cargo build --release --locked
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
bin=target/aarch64-apple-darwin/release
app=build/Clawdy.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$bin/Clawdy" "$bin/clawdy-hook" "$app/Contents/MacOS/"
sed "s/@VERSION@/$version/g" Info.plist > "$app/Contents/Info.plist"
sign_id=${CLAWDY_SIGN_ID:--}
# The helper first, then the app (signing the app seals what is inside it).
codesign --force --options runtime --timestamp=none -s "$sign_id" "$app/Contents/MacOS/clawdy-hook"
codesign --force --options runtime --timestamp=none -s "$sign_id" "$app"
echo "$app ($version)"
