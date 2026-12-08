// Build the updater manifest for one Windows NSIS release, for both clients.
//
// Tauri looks up `{os}-{arch}-{installer}` first and `{os}-{arch}` second, so
// both keys carry the same signature and URL: newer clients pick the NSIS one,
// older ones the plain target. cargo-packager's updater (the Slint build) reads
// `{os}-{arch}` and requires a `format` — `Tauri`-era manifests had none, and a
// manifest without it is an error in that client, so every entry carries it.
// Tauri ignores the field. The signature is minisign over the installer bytes,
// so renaming the installer for humans is fine.
//
// Usage: node scripts/latest-json.mjs <version> <installer.sig> <installer-url> <out.json> [notes]
import { readFileSync, writeFileSync } from 'node:fs';

const [, , version, sigPath, url, out, notes] = process.argv;
if (!version || !sigPath || !url || !out) {
  console.error('usage: node scripts/latest-json.mjs <version> <sig> <url> <out.json> [notes]');
  process.exit(2);
}
const signature = readFileSync(sigPath, 'utf8').trim();
if (!signature) {
  console.error(`${sigPath} is empty: the build was not signed`);
  process.exit(1);
}
// Both keys name the same NSIS installer, so both say so.
const platform = { signature, url, format: 'nsis' };
const manifest = {
  version,
  notes: notes || 'See the release notes on GitHub.',
  pub_date: new Date().toISOString().replace(/\.\d{3}Z$/, 'Z'),
  platforms: {
    'windows-x86_64-nsis': platform,
    'windows-x86_64': platform,
  },
};
writeFileSync(out, `${JSON.stringify(manifest, null, 2)}\n`);
console.log(`wrote ${out} for ${version}`);
