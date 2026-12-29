import { existsSync } from 'node:fs';
import { resolve } from 'node:path';
import { version, bundle } from '../../src-tauri/tauri.conf.json';

export const minimumOS = parseInt(bundle.macOS.minimumSystemVersion, 10);
export const fileName = `Sotto_${version}_aarch64.dmg`;
const packaged = resolve('../release', fileName);
export const dmgPath = existsSync(packaged)
  ? packaged
  : resolve('../src-tauri/target/release/bundle/dmg', fileName);

const publicRelease = import.meta.env.PUBLIC_DOWNLOAD_URL?.trim();
export const localRelease = !publicRelease && existsSync(dmgPath);
export const downloadUrl = publicRelease || (localRelease ? `/downloads/${fileName}` : null);
