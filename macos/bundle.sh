#!/bin/sh
# Builds macos/build/Clawdy.app: the two release binaries (Clawdy, clawdy-hook) and Info.plist;
# with the icon; the sprite atlases and the strings are compiled into the binaries. Signed with
# CLAWDY_SIGN_ID (releases: the self-signed "Clawdy Release", docs/macos.md §8), else with
# the local "Clawdy Dev" identity when it exists (dev-cert.sh: rebuilds keep the Accessibility
# permission), else ad hoc.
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
cp ../shared/icons/clawdy.icns "$app/Contents/Resources/"
sed "s/@VERSION@/$version/g" Info.plist > "$app/Contents/Info.plist"
if [ -n "${CLAWDY_SIGN_ID:-}" ]; then
    sign_id=$CLAWDY_SIGN_ID
elif security find-certificate -c "Clawdy Dev" >/dev/null 2>&1; then
    sign_id="Clawdy Dev"
else
    sign_id=-
fi
# A secure timestamp only for notarization, which needs it (it needs the network).
if [ -n "${CLAWDY_NOTARY_PROFILE:-}" ]; then stamp=--timestamp; else stamp=--timestamp=none; fi
# The helper first, then the app (signing the app seals what is inside it).
codesign --force --options runtime $stamp -s "$sign_id" "$app/Contents/MacOS/clawdy-hook"
codesign --force --options runtime $stamp --entitlements Clawdy.entitlements \
    -s "$sign_id" "$app"
echo "$app ($version, signed: $sign_id)"
