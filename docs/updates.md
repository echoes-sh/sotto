# Shipping Sotto updates

Sotto v0.0.1 needs one manual upgrade. The first updater-enabled DMG establishes the trusted public key. From then on, release builds check GitHub at launch (including login) and every six hours. The menu bar and sidebar show new stable versions. Only **Install and restart** downloads an archive. If dictation is active when verification finishes, Sotto leaves the app alone and asks you to retry.

## Create the signing key once

Use [Tauri's updater signing tools](https://v2.tauri.app/plugin/updater/) on the release Mac. Use tauri-cli 2.12.4 or newer for signatures that cover the version. Run this once outside the checkout and enter a strong password when prompted.

```sh
umask 077
mkdir -p "$HOME/.tauri"
cargo tauri signer generate -w "$HOME/.tauri/sotto.key"
```

Keep the private key and password in secure backups. Keep the matching public file alongside it as `sotto.key.pub`. Every future build must use the same pair. Losing the private key requires another manual upgrade. Never upload the private key, paste it into a command, or put it in the repository. Apple Developer ID signing and notarization are separate from archive verification.

## Prepare a stable release

1. On Apple silicon, install the normal build dependencies and Node.js. Bump the stable x.y.z version in `src-tauri/tauri.conf.json`, `src-tauri/Cargo.toml` and `package.json`. Refresh Cargo.lock. Use a version above every previously published stable release.
2. Configure Apple signing and notarization as usual. Supply `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` through your secret manager for the build. From the repository root run

   ```sh
   SOTTO_UPDATE_KEY="$HOME/.tauri/sotto.key" node scripts/release.mjs
   ```

   The script injects the public key into the app, builds the DMG and signed archive, generates the manifest, and tests installation in a temporary directory. It does not publish. Ordinary `cargo tauri build` and development builds have no trusted key and skip automatic checks.
3. After the script succeeds, prepare a draft in `echoes-sh/sotto` with the matching tag `vX.Y.Z`. From `src-tauri/target/release/bundle/` attach the DMG and checksum as usual, plus `macos/Sotto.app.tar.gz`, `macos/Sotto.app.tar.gz.sig` and `latest.json`. Keep the asset names unchanged. The manifest embeds the signature and pins the download URL to that tag.
4. Only mark a complete stable release as latest. The app reads `https://github.com/echoes-sh/sotto/releases/latest/download/latest.json`. Keep prereleases out of this feed. Update the public download pin in `marketing/src/release.ts` and README after publication.

## Test without publishing

Run `sh tests/update-bundle.sh` on an Apple silicon Mac. It creates a disposable key and an ad hoc debug bundle, exercises the same signing and manifest steps, and removes the key on exit. The integration test rejects a changed version and damaged archive before replacing a temporary Sotto.app with the verified build. Never distribute the test bundle.
