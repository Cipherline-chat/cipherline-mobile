#!/usr/bin/env node
// Bootstrap for every oracle script in this directory. Registers the TS
// loader (lib/ts-loader.mjs — esbuild type-stripping + extensionless-import
// resolution + the small Electron/DOM stub allowlist) BEFORE importing the
// target script, and applies the minimal `window` alias real desktop
// renderer code expects (lib/globals-shim.mjs).
//
// Usage: node run.mjs <script.mjs> [...args]
import { register } from 'node:module';
import { pathToFileURL } from 'node:url';
import path from 'node:path';
import { existsSync } from 'node:fs';

const here = path.dirname(new URL(import.meta.url).pathname);
register(pathToFileURL(path.join(here, 'lib', 'ts-loader.mjs')).href, import.meta.url);

await import('./lib/globals-shim.mjs');

const target = process.argv[2];
if (!target) {
  console.error('usage: node run.mjs <script.mjs> [...args]');
  process.exit(1);
}
// Resolve the target against THIS directory first, so `npm run vectors:verify`
// works from the repo root as well as from inside scripts/test-vectors.
const targetPath = path.isAbsolute(target)
  ? target
  : (existsSync(path.join(here, target)) ? path.join(here, target) : path.resolve(target));

process.argv = [process.argv[0], targetPath, ...process.argv.slice(3)];
await import(pathToFileURL(targetPath).href);
