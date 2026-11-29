// Records every node:crypto `randomBytes`/`generateKeyPairSync` call made by
// ANY later-imported module, toggled on/off around a specific call via
// captureRandomness(). This file MUST be the very first import in any script
// that wants to use captureRandomness() — see the long comment below for why.
//
// GOTCHA (confirmed empirically): Node's synthetic ESM facade for a CJS
// BUILTIN module (what `import * as crypto from "crypto"` resolves to) is
// created and its property values captured ONCE, the first time ANYTHING in
// the process does a true `import`/`import()` of that builtin — not a live
// getter re-read on every property access, and not per-importing-module.
// Patching `require('crypto').randomBytes` AFTER some earlier module already
// triggered that first ESM import is a silent no-op for every module that
// imports 'crypto' via ESM syntax (which is exactly what the transpiled
// desktop TypeScript source does). The only reliable fix is to install our
// wrapper BEFORE the very first `import ... from 'crypto'` anywhere in the
// process, so that FIRST snapshot captures OUR wrapper (which always
// delegates to the real implementation) rather than the original. Once
// installed this way, toggling a plain in-memory flag around one call works
// perfectly, because we never reassign the property again.
import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);
const cjsCrypto = require('crypto');

const origRandomBytes = cjsCrypto.randomBytes;
const origGenerateKeyPairSync = cjsCrypto.generateKeyPairSync;

let recording = false;
let calls = [];

cjsCrypto.randomBytes = function (...args) {
  const result = origRandomBytes.apply(this, args);
  if (recording && typeof args[0] === 'number' && Buffer.isBuffer(result)) {
    calls.push({ fn: 'randomBytes', len: args[0], hex: result.toString('hex') });
  }
  return result;
};

cjsCrypto.generateKeyPairSync = function (...args) {
  const result = origGenerateKeyPairSync.apply(this, args);
  if (recording) {
    let privHex = null;
    let pubB64 = null;
    try {
      if (args[0] === 'x25519' || args[0] === 'ed25519') {
        const privJwk = result.privateKey.export({ format: 'jwk' });
        privHex = Buffer.from(privJwk.d, 'base64url').toString('hex');
        const pubJwk = result.publicKey.export({ format: 'jwk' });
        pubB64 = Buffer.from(pubJwk.x, 'base64url').toString('base64');
      }
    } catch { /* not an OKP key pair we know how to decode */ }
    calls.push({ fn: 'generateKeyPairSync', type: args[0], privHex, pubB64 });
  }
  return result;
};

/**
 * Record every randomBytes/generateKeyPairSync call made during `asyncFn`,
 * in order. Returns `{ result, calls }`. Safe to call as many times as
 * needed, and works on modules imported before OR after this file, as long
 * as THIS file was the process's first-ever importer of 'crypto' via ESM
 * syntax (guaranteed by gen-test-vectors.mjs importing it first).
 */
export async function captureRandomness(asyncFn) {
  const savedCalls = calls;
  calls = [];
  recording = true;
  try {
    const result = await asyncFn();
    return { result, calls };
  } finally {
    recording = false;
    calls = savedCalls;
  }
}
