#!/bin/sh
set -eu
umask 077
dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
cargo tauri signer generate --ci -p '' -w "$dir/test.key" >/dev/null
SOTTO_UPDATE_KEY="$dir/test.key" TAURI_SIGNING_PRIVATE_KEY_PASSWORD='' APPLE_SIGNING_IDENTITY=- node scripts/release.mjs --test-bundle
