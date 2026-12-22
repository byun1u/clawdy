#!/bin/sh
# Release files for macOS (docs/PROTOCOL.md §7, docs/macos.md §8), in macos/build/:
#   Clawdy-X.Y.Z-macOS.zip  the app for the self-update (ditto, keeps the signature)
#   Clawdy-X.Y.Z.dmg        the app and a link to /Applications, for a manual install
# Signing as bundle.sh does (CLAWDY_SIGN_ID: releases use the self-signed "Clawdy Release", the
# same for every version). With CLAWDY_NOTARY_PROFILE (a `xcrun notarytool store-credentials`
# profile; needs a Developer ID, which the project does not have) the app and the disk image are
# notarized and stapled; without it Gatekeeper blocks the first start (README, "Install").
# Usage: macos/release.sh
set -eu
cd "$(dirname "$0")"
./bundle.sh
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
app=build/Clawdy.app
zip=build/Clawdy-$version-macOS.zip
dmg=build/Clawdy-$version.dmg
rm -f "$zip" "$dmg"

notarize() {
    xcrun notarytool submit "$1" --keychain-profile "$CLAWDY_NOTARY_PROFILE" --wait
}

if [ -n "${CLAWDY_NOTARY_PROFILE:-}" ]; then
    ditto -c -k --keepParent "$app" "$zip"
    notarize "$zip"
    xcrun stapler staple "$app"
    rm -f "$zip"
fi
ditto -c -k --keepParent "$app" "$zip"

stage=$(mktemp -d)
ditto "$app" "$stage/Clawdy.app"
ln -s /Applications "$stage/Applications"
hdiutil create -quiet -volname Clawdy -srcfolder "$stage" -fs APFS -format UDZO "$dmg"
rm -rf "$stage"
if [ -n "${CLAWDY_SIGN_ID:-}" ]; then
    if [ -n "${CLAWDY_NOTARY_PROFILE:-}" ]; then stamp=--timestamp; else stamp=--timestamp=none; fi
    codesign --force $stamp -s "$CLAWDY_SIGN_ID" "$dmg"
fi
if [ -n "${CLAWDY_NOTARY_PROFILE:-}" ]; then
    notarize "$dmg"
    xcrun stapler staple "$dmg"
    # Gatekeeper must accept what users download
    xcrun stapler validate "$app"
    xcrun stapler validate "$dmg"
    spctl --assess --type execute --verbose "$app"
fi
codesign --verify --deep --strict "$app"
ls -l "$zip" "$dmg"
