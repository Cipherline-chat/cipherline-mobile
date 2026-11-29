// Shared utilities for gen-test-vectors.mjs and verify-mobile-vectors.mjs.
import { createRequire } from 'node:module';
import { writeFileSync, mkdirSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

/**
 * Absolute path to the Cipherline MONOREPO checkout whose real desktop/API
 * TypeScript this oracle drives. This mobile repo is standalone, so the
 * monorepo is a dependency of vector GENERATION and REVERSE VERIFICATION
 * only — replaying the committed `test-vectors/*.json` (what `npm run
 * test:node` does) needs nothing outside this repo. Override the location
 * with the CIPHERLINE_MONOREPO env var.
 */
export const MONOREPO = process.env.CIPHERLINE_MONOREPO || path.resolve('..', 'cipherline-desktop');
export const DESKTOP = path.join(MONOREPO, 'apps', 'desktop');
export const API = path.join(MONOREPO, 'apps', 'api');
/** Vectors land straight in this repo's committed `test-vectors/` directory. */
export const OUT_DIR = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..', 'test-vectors');

mkdirSync(OUT_DIR, { recursive: true });

/** Pretty-print and write one vector file under test-vectors/. */
export function writeVectorFile(filename, data) {
  const full = path.join(OUT_DIR, filename);
  writeFileSync(full, JSON.stringify(data, null, 2) + '\n', 'utf8');
  console.log(`  wrote ${filename} (${data.cases ? data.cases.length : Object.keys(data).length} top-level cases/keys)`);
  return full;
}

// captureRandomness() lives in ./randomness-recorder.mjs, which MUST be the
// FIRST import in any entrypoint that uses it (see that file's header
// comment for the empirically-confirmed reason). Re-exported here so callers
// only need to import from one place; the entrypoint script still needs its
// own direct `import './lib/randomness-recorder.mjs'` line placed first.
export { captureRandomness } from './randomness-recorder.mjs';

/** Deterministic-looking (but fixed, not random) UUID-shaped test ids so the
 *  SCHEMA of every vector file is stable across regenerations even though the
 *  actual key material is fresh real randomness on every run (as it must be
 *  — these are real crypto keys, not fixtures). */
export const IDS = {
  senderUser: '11111111-1111-4111-8111-111111111111',
  senderDevice1: '11111111-1111-4111-8111-111111111112',
  senderDevice2: '11111111-1111-4111-8111-111111111113',
  recipientUser: '22222222-2222-4222-8222-222222222221',
  recipientDevice1: '22222222-2222-4222-8222-222222222222',
  recipientDevice2: '22222222-2222-4222-8222-222222222223',
  otherUser: '33333333-3333-4333-8333-333333333331',
  otherDevice: '33333333-3333-4333-8333-333333333332',
  conversation: '44444444-4444-4444-8444-444444444444',
  channel: '55555555-5555-4555-8555-555555555555',
  server: '66666666-6666-4666-8666-666666666666',
};

let freshImportCounter = 0;
/**
 * Import a fresh, independently-stateful instance of a module — used when
 * simulating multiple separate "devices" in one process that must each own
 * their OWN copy of a module-level cache/Set, exactly like they would as
 * separate real installations. e2ee-engine.ts's replay-guard `seenEphKeys` is
 * the motivating case: it is a plain module-scope `Set`, correctly modeling
 * ONE device's local replay cache — reusing a single imported instance across
 * several simulated recipient devices in this oracle would make the second
 * "device" see the first device's already-seen ephemeral keys and wrongly
 * throw REPLAY. Node treats each distinct URL (including query string) as a
 * separate module instantiation, so appending `?instance=<tag>` gets us a
 * clean one — real repo file untouched.
 */
export async function freshImport(absolutePath, tag) {
  const t = tag ?? `auto${freshImportCounter++}`;
  return import(`${absolutePath}?instance=${encodeURIComponent(t)}`);
}

export function sha256Hex(buf) {
  const require = createRequire(import.meta.url);
  const nodeCrypto = require('crypto');
  return nodeCrypto.createHash('sha256').update(buf).digest('hex');
}

/** A DETERMINISTIC (not random) N-byte buffer: byte i = i mod 256. Used
 *  anywhere the vector needs "some real bytes" without needing them to be
 *  cryptographically random (e.g. plaintext file content for encryptBlob). */
export function deterministicBuffer(n) {
  const buf = Buffer.alloc(n);
  for (let i = 0; i < n; i++) buf[i] = i & 0xff;
  return buf;
}
