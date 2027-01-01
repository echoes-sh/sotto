import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { resolve } from 'node:path';

if (process.platform !== 'darwin' || process.arch !== 'arm64') {
  throw new Error('Local macOS install requires an Apple silicon Mac.');
}

function detectIdentity() {
  if (process.env.APPLE_SIGNING_IDENTITY) return process.env.APPLE_SIGNING_IDENTITY;
  const out = execFileSync('security', ['find-identity', '-v', '-p', 'codesigning'], {
    encoding: 'utf8',
  });
  const dev = out.match(/"(Apple Development:[^"]+)"/)?.[1];
  if (dev) return dev;
  const devId = out.match(/"(Developer ID Application:[^"]+)"/)?.[1];
  if (devId) return devId;
  return '-';
}

const identity = detectIdentity();
const pubPath = resolve(process.env.SOTTO_UPDATE_KEY ? `${process.env.SOTTO_UPDATE_KEY}.pub` : `${homedir()}/.tauri/sotto.key.pub`);
const args = ['tauri', 'build', '--ci', '--bundles', 'app'];
if (existsSync(pubPath)) {
  const pubkey = readFileSync(pubPath, 'utf8').trim();
  args.push('--config', JSON.stringify({ plugins: { updater: { pubkey } } }));
}

console.log(`Building Sotto.app with signing identity: ${identity}`);
execFileSync('cargo', args, {
  stdio: 'inherit',
  env: { ...process.env, CI: 'true', APPLE_SIGNING_IDENTITY: identity },
});

const built = resolve('src-tauri/target/release/bundle/macos/Sotto.app');
try {
  execFileSync('pkill', ['-x', 'sotto'], { stdio: 'ignore' });
} catch {
  // Not running.
}
execFileSync('rm', ['-rf', '/Applications/Sotto.app']);
execFileSync('ditto', [built, '/Applications/Sotto.app']);
execFileSync('open', ['-a', '/Applications/Sotto.app']);
console.log('Installed and launched /Applications/Sotto.app.');
