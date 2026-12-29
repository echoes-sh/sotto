import { execFileSync } from 'node:child_process';
import { readFileSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';

const read = path => readFileSync(path, 'utf8').trim();
const { version } = JSON.parse(read('src-tauri/tauri.conf.json'));
if (!/^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/.test(version))
  throw new Error('Expected a stable x.y.z app version');
if (process.platform !== 'darwin' || process.arch !== 'arm64')
  throw new Error('Build on an Apple silicon Mac');
if (!process.env.SOTTO_UPDATE_KEY)
  throw new Error('Set SOTTO_UPDATE_KEY to the private key path. See docs/updates.md');
const key = resolve(process.env.SOTTO_UPDATE_KEY);
const pubkey = read(key + '.pub');
if (!Buffer.from(pubkey, 'base64').toString().startsWith('untrusted comment:'))
  throw new Error('Expected a Tauri public key');
const config = { bundle: { createUpdaterArtifacts: true }, plugins: { updater: { pubkey } } };
const debug = process.argv[2] === '--test-bundle';
const args = ['tauri', 'build', '--ci', '--config', JSON.stringify(config)];
if (debug) args.push('--debug', '--bundles', 'app');
execFileSync('cargo', args, {
  stdio: 'inherit',
  env: { ...process.env, TAURI_SIGNING_PRIVATE_KEY: key },
});

const bundle = `src-tauri/target/${debug ? 'debug' : 'release'}/bundle`;
if (!readFileSync(bundle + '/macos/Sotto.app/Contents/MacOS/sotto').includes(pubkey))
  throw new Error('The packaged app is missing the updater public key');
const archive = 'Sotto.app.tar.gz';
const signature = read(`${bundle}/macos/${archive}.sig`);
const comment = Buffer.from(signature, 'base64').toString().split('\n')[2];
if (!comment?.split('\t').includes('version:' + version))
  throw new Error('Missing signed version. Use tauri-cli 2.12.4 or newer.');
const url = `https://github.com/echoes-sh/sotto/releases/download/v${version}/${archive}`;
const manifest = { version, platforms: { 'darwin-aarch64': { signature, url } } };
writeFileSync(bundle + '/latest.json', JSON.stringify(manifest, null, 2) + '\n');
const testArgs = ['test', '--manifest-path', 'src-tauri/Cargo.toml', '--test', 'updater', '--', '--ignored'];
execFileSync('cargo', testArgs, {
  stdio: 'inherit',
  env: { ...process.env, SOTTO_BUNDLE: resolve(bundle), SOTTO_PUBLIC_KEY: pubkey },
});
console.log(`Prepared ${bundle}/latest.json for v${version}. Nothing was published.`);
