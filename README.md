<p align="center">
  <img src="assets/sotto.svg" alt="Sotto" height="72">
</p>

<p align="center"><b>Speak, and Sotto types where your cursor is.</b><br>
Offline dictation for macOS · Apple silicon</p>

## What is Sotto?

Sotto lives in your Mac’s menu bar. You can dictate a reply, a note or a paragraph without leaving the app you’re writing in.

1. **Click where you want to write.** Open a message, a document or any other text field.
2. **Press the right ⌘ key and speak.** Press it again when you’re done, or press Esc to cancel.
3. **Keep writing.** Sotto pastes the text into the same app. If you switch apps while it’s transcribing, Sotto leaves the text on your clipboard so you can paste it yourself.

Prefer to hold the key while you talk? Switch from **Toggle** to **Push-to-Talk** in **Hotkeys & Audio**. You can also pick a different shortcut or microphone there.

<p align="center">
  <img src="docs/screenshots/history.png" alt="Sotto’s History view with sample dictations and controls to copy, replay or re-transcribe each one" width="100%">
</p>

## Install Sotto

[Download Sotto v0.0.2 for Apple silicon](https://github.com/echoes-sh/sotto/releases/download/v0.0.2/Sotto_0.0.2_aarch64.dmg) · [Release notes and checksum](https://github.com/echoes-sh/sotto/releases/tag/v0.0.2)

This build is ad hoc signed and has not been notarized by Apple. macOS may block it on first launch.

Open the DMG and drag **Sotto** into **Applications**. Launch it from there, grant Microphone and Accessibility access, then check **Models**. Existing local models stay in place and the installer contains no model weights. Quit any other dictation utility using the same shortcut before testing.

**Settings → Launch at login** starts Sotto in the menu bar with the main window hidden. Enable it after moving the app to its permanent location. To restore the previous clipboard after pasting, turn off **Keep transcript on clipboard**. If the destination app changes, Sotto skips the paste. In restore mode the clipboard stays untouched and the transcript is available in History.

**App updates** require one manual upgrade from v0.0.1 to the first updater-enabled release. Those builds contact GitHub at launch and every six hours to check for a newer stable version. No audio or transcripts are sent. When an update appears in the menu bar, open Sotto and choose **Install and restart** in the sidebar.

## What stays on your Mac?

The built-in engines transcribe speech on your Mac. Once you have a model, you can dictate offline.

**History** keeps your transcripts so you can copy them again. Recordings are limited to ten minutes. By default, Sotto discards the audio after successful transcription. To replay a recording or try another model on it, turn on **Keep audio for replay and re-transcription** in **Hotkeys & Audio** before you record.

Sotto saves captured audio to SQLite before transcription. If the microphone disconnects, Sotto retries the chosen input for a few seconds. System default follows device changes. An explicitly chosen microphone stays selected. If recovery fails or the engine stops, choose **Retry** on the saved History row. A retry preserves the clip. Esc discards an active take.

**Dictionary** lets you teach Sotto how to write names and phrases. For example, save “git hub” as “GitHub” and Sotto will make that change in future dictations. Matching uses whole words and phrases. Capitalization you specify, such as iOS or API, takes precedence. Lowercase replacements follow the spoken word’s case.

## In this repository

| Folder | What it is |
| --- | --- |
| [src/](src/) | The desktop interface and recording overlay (TypeScript and Vite) |
| [src-tauri/](src-tauri/) | The macOS app, global shortcuts, audio capture, speech engines and SQLite history (Rust, Tauri 2 and AppKit) |
| [design-system/](design-system/) | The shared styles and components, with a standalone preview |
| [assets/](assets/) | Shared Sotto app icon and bird mark (`@sotto/brand`) |
| [marketing/](marketing/) | The static Astro site and interactive voice sample (`@sotto/marketing`) |

## Marketing site

The desktop frontend is the root package of the Bun workspace. With Bun 1.5.0 and Node.js 22.23.4 or newer, run the following from the repository root.

```sh
bun install --frozen-lockfile
bun run dev:marketing
```

`bun run check:marketing` checks the Astro and TypeScript files. `bun run build:marketing` writes the static site to `marketing/dist`. Run `bun run preview:marketing` to serve that build.

Cloudflare Pages builds [sotto.echoes.sh](https://sotto.echoes.sh) from the `main` branch of `echoes-sh/sotto`. Run `bun run build:marketing` from the repository root and publish `marketing/dist` so Astro can read the shared design system, brand assets and Mac app metadata.

Download links use the published GitHub release pinned in [marketing/src/release.ts](marketing/src/release.ts). To use a signed and notarized installer, set `PUBLIC_DOWNLOAD_URL` to its URL before building. Local disk images are never bundled into the site.

## Run it

You’ll need an Apple silicon Mac running macOS 12 or later, Bun 1.5.0, Node.js 22.23.4+, Rust, CMake and the Xcode Command Line Tools.

```sh
cargo install tauri-cli --version "^2.0.0" --locked  # once
bun install --frozen-lockfile
cargo tauri dev
```

1. Open **Settings** from the menu bar and grant **Microphone** and **Accessibility** access. If the shortcut still doesn’t work, check **Input Monitoring** and make sure another dictation app isn’t using the same key.
2. Open **Models** and download **Whisper base** (148 MB) or choose a model already on your Mac. Click **Use model** if it isn’t marked **Active**.
3. Open a note and try the right ⌘ key. Closing Sotto’s window leaves it running. Quit from the menu bar.

<details>
<summary>Local models and storage</summary>

Sotto reads whisper.cpp GGML files and Parakeet NeMo transducer ONNX folders containing an encoder, decoder, joiner and `tokens.txt`. To use your own folder, enter its absolute path in **Settings → Model folder**, then click **Rescan** in **Models**. Sotto reads those files in place.

Downloads resume after interruptions. Sotto checks each file against a pinned SHA-256 digest before installing it.

For other formats, including GGUF, set **CLI executable** to a trusted offline engine. It receives the recording as a temporary WAV, runs with `-m MODEL -f WAV -nt` and must print plain text to stdout. Leave this field blank to use the built-in engines.

Settings, SQLite history and downloaded models live in `~/Library/Application Support/app.sotto.mac/`. Saved recordings are mono 16 kHz PCM WAVs in SQLite. Set `SOTTO_TEST_DIR` to a separate directory for an isolated debug run.

</details>

<details>
<summary>Build and test</summary>

```sh
bun run build
node --test tests/*.test.mjs
cargo tauri build
cd src-tauri
cargo test
cargo clippy --all-targets -- -D warnings
```

For GitHub Releases, follow the [signed update build instructions](docs/updates.md). Plain local builds skip update checks.

The development build and the packaged app may need separate macOS permissions. To reproduce the ad hoc local build, use `CI=true APPLE_SIGNING_IDENTITY=- cargo tauri build --ci`. The app and disk image are in `src-tauri/target/release/bundle/`. Distribution to other Macs requires separate signing and notarization for a normal Gatekeeper installation.

To test transcription with your own model and a mono 16 kHz WAV, run this from `src-tauri/`.

```sh
SOTTO_MODEL=/absolute/model/path SOTTO_WAV=/absolute/mono-16k.wav cargo test local_decode -- --ignored --nocapture
```

</details>

## License

Sotto is available under the [MIT License](LICENSE). Downloaded speech models and third-party dependencies have their own licenses.
