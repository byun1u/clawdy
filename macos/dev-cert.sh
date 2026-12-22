#!/bin/sh
# Creates a self-signed code signing identity "Clawdy Dev" in the login keychain, once per Mac.
# bundle.sh signs with it when it exists, so a rebuilt Clawdy.app keeps the same signature
# identity and macOS keeps its Accessibility permission (an ad-hoc signature changes with every
# build). For development only: releases are signed with "Clawdy Release" (docs/macos.md §8).
# The key never leaves the keychain; nothing is written to the repository.
set -eu
NAME="Clawdy Dev"
if security find-certificate -c "$NAME" >/dev/null 2>&1; then
    echo "\"$NAME\" is already in the keychain"
    exit 0
fi
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cat > "$tmp/cert.cnf" <<EOF
[req]
distinguished_name = dn
x509_extensions = ext
prompt = no
[dn]
CN = $NAME
[ext]
basicConstraints = critical, CA:false
keyUsage = critical, digitalSignature
extendedKeyUsage = critical, codeSigning
EOF
# LibreSSL from macOS: its PKCS#12 is what `security import` reads
/usr/bin/openssl req -x509 -newkey rsa:2048 -nodes -days 3650 \
    -keyout "$tmp/key.pem" -out "$tmp/cert.pem" -config "$tmp/cert.cnf" 2>/dev/null
pass=$(/usr/bin/openssl rand -hex 16)
/usr/bin/openssl pkcs12 -export -inkey "$tmp/key.pem" -in "$tmp/cert.pem" \
    -name "$NAME" -out "$tmp/id.p12" -passout "pass:$pass"
# -T: codesign may use the key without asking
security import "$tmp/id.p12" -k "$HOME/Library/Keychains/login.keychain-db" \
    -P "$pass" -T /usr/bin/codesign
echo "created \"$NAME\"; bundle.sh now signs with it"
