#!/bin/sh
set -e
key=${MIMIR_RELEASE_KEY:-$HOME/.config/syluxium-release-keys/mimir-update.pem}
for file in "$@"; do
    digest=$(mktemp)
    openssl dgst -sha256 -binary "$file" > "$digest"
    sum=$(od -An -tx1 -v "$digest" | tr -d ' \n')
    signature=$(openssl pkeyutl -sign -rawin -inkey "$key" -in "$digest" | base64 -w 0)
    rm -f "$digest"
    echo "$(basename "$file") size=$(stat -c %s "$file") sha256=$sum signature=$signature"
done
