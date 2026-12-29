import { bundle } from '../../src-tauri/tauri.conf.json';

export const minimumOS = parseInt(bundle.macOS.minimumSystemVersion, 10);
export const repository = 'https://github.com/echoes-sh/sotto';

// Keep the public installer independent of local builds and unreleased app versions.
const release = '0.0.1';
export const releaseNotes = `${repository}/releases/tag/v${release}`;
const published = `${repository}/releases/download/v${release}/Sotto_${release}_aarch64.dmg`;
export const downloadUrl = import.meta.env.PUBLIC_DOWNLOAD_URL?.trim() || published;
export const showSigningNotice = downloadUrl === published;
