#!/usr/bin/env node
// The REVERSE oracle: reads a JSON file of MOBILE-produced outputs (in the
// cipherline.mobile-output.v1 schema — see build-sample-mobile-output.mjs
// for exactly how a valid one looks) and verifies/decrypts EVERY entry with
// the REAL desktop/API code, printing PASS/FAIL per case. Exits non-zero if
// any case fails.
//
// Usage:
//   node run.mjs verify-mobile-vectors.mjs [path/to/mobile-output.json]
//   (defaults to ../../test-vectors/sample-mobile-output.json)
import { DESKTOP, API, OUT_DIR, freshImport, sha256Hex } from './lib/helpers.mjs';
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { __useDevice, __resetDevice, secureStore } from './lib/stubs/storage-stub.mjs';

const inputPath = process.argv[2]
  ? path.resolve(process.argv[2])
  : path.join(OUT_DIR, 'sample-mobile-output.json');

console.log(`=== Verifying mobile output: ${inputPath} ===\n`);

let input;
try {
  input = JSON.parse(readFileSync(inputPath, 'utf8'));
} catch (e) {
  console.error(`FATAL: could not read/parse ${inputPath}: ${e.message}`);
  process.exit(1);
}

const results = [];
function record(group, name, pass, detail) {
  results.push({ group, name, pass, detail });
  const tag = pass ? 'PASS' : 'FAIL';
  console.log(`  [${tag}] ${group} / ${name}${detail ? ' — ' + detail : ''}`);
}

// ----------------------------------------------------------------------------
// device_proofs
// ----------------------------------------------------------------------------
async function verifyDeviceProofs(list) {
  if (!list?.length) return;
  console.log('\n-- device_proofs --');
  const identityProof = await import(`${API}/src/devices/identity-proof.util.ts`);
  for (const [i, entry] of list.entries()) {
    const name = entry.case_name ?? `entry-${i}`;
    try {
      const nowSec = entry.nowSec ?? entry.proofTs;
      const actualValid = identityProof.verifyRegisterProof(entry.userId, entry.identityKeyB64, entry.signature_b64, entry.proofTs, nowSec);
      const expected = entry.expected_valid !== undefined ? entry.expected_valid : true;
      record('device_proofs', name, actualValid === expected, `expected=${expected} actual=${actualValid}`);
    } catch (e) {
      record('device_proofs', name, entry.expected_valid === false, `threw: ${e.message}`);
    }
  }
}

// ----------------------------------------------------------------------------
// dm_envelopes — decrypt with the recipient's real private key material
// ----------------------------------------------------------------------------
async function verifyDmEnvelopes(list) {
  if (!list?.length) return;
  console.log('\n-- dm_envelopes --');
  for (const [i, entry] of list.entries()) {
    const name = entry.case_name ?? `entry-${i}`;
    try {
      const tag = `verify-dm-${i}`;
      const e2ee = await freshImport(`${DESKTOP}/electron/e2ee-engine.ts`, tag);
      // decryptEnvelope() reads the OTP private key straight out of
      // secureStore (only the SPK is passed explicitly via spkCandidates) —
      // inject it under a dedicated device profile before decrypting, mirroring
      // how a real device's local store would already hold it.
      __useDevice(tag);
      __resetDevice();
      if (entry.otp_id != null && entry.otp_priv_hex && entry.otp_pub_b64) {
        secureStore.set(`otp_priv_${entry.otp_id}`, entry.otp_priv_hex);
        secureStore.set(`otp_pub_${entry.otp_id}`, entry.otp_pub_b64);
      }
      const spkCandidates = [{ id: entry.spk_id ?? 1, privHex: entry.spk_priv_hex, pubB64: entry.spk_pub_b64 }];
      const decrypted = e2ee.decryptEnvelope(entry.envelope_b64, entry.recipient_device_id, spkCandidates);
      const expectFail = entry.expected_to_decrypt === false;
      if (expectFail) {
        record('dm_envelopes', name, false, 'expected decrypt to THROW but it succeeded');
        continue;
      }
      const matches = entry.expected_content_json !== undefined ? decrypted.contentJson === entry.expected_content_json : true;
      record('dm_envelopes', name, matches, matches ? 'plaintext matches' : `MISMATCH: got ${decrypted.contentJson}`);
    } catch (e) {
      const expectFail = entry.expected_to_decrypt === false;
      record('dm_envelopes', name, expectFail, expectFail ? `correctly threw: ${e.message}` : `unexpectedly threw: ${e.message}`);
    }
  }
}

// ----------------------------------------------------------------------------
// channel_messages
// ----------------------------------------------------------------------------
async function verifyChannelMessages(list) {
  if (!list?.length) return;
  console.log('\n-- channel_messages --');
  for (const [i, entry] of list.entries()) {
    const name = entry.case_name ?? entry.channel_id ?? `entry-${i}`;
    let isG4 = false;
    try {
      const tag = `verify-chan-${i}`;
      const e2ee = await freshImport(`${DESKTOP}/electron/e2ee-engine.ts`, tag);
      const channelKeys = await freshImport(`${DESKTOP}/electron/channel-keys.ts`, tag);
      // Desktop G4 (context binding + replay ledger) exports its binding version; a pre-G4
      // engine (prod 1.0.16) does not, and ignores the extra params below.
      isG4 = typeof e2ee.CHANNEL_BINDING_VERSION === 'number';
      channelKeys.setChannelKey(entry.channel_id, entry.epoch, entry.channel_key_b64, new Date(Date.now() + 7 * 24 * 60 * 60 * 1000));
      const plaintext = e2ee.decryptChannelMessage({
        channel_id: entry.channel_id, epoch: entry.epoch, nonce_b64: entry.nonce_b64,
        ciphertext_b64: entry.ciphertext_b64, signature_b64: entry.signature_b64,
        sender_identity_pub_b64: entry.sender_identity_pub_b64,
        message_id: entry.message_id, sender_user_id: entry.sender_user_id, sender_device_id: entry.sender_device_id,
      });
      if (typeof e2ee.flushReplayCache === 'function') e2ee.flushReplayCache();
      const expectFail = entry.expected_to_decrypt === false || (isG4 && entry.g4_expected_error_tag);
      if (expectFail) {
        record('channel_messages', name, false, `expected decrypt to THROW (${isG4 ? 'G4' : 'pre-G4'} engine) but it succeeded`);
        continue;
      }
      // A G4 engine strips `_cb`; a pre-G4 one hands it through and the renderer JSON.parses
      // past it — so compare the content with `_cb` removed, and on pre-G4 also check the
      // binding it read through is exactly what mobile wrote.
      let content = plaintext;
      let detail = `plaintext matches (${isG4 ? 'G4' : 'pre-G4'} engine)`;
      let ok = true;
      let parsed;
      try { parsed = JSON.parse(plaintext); } catch { parsed = undefined; }
      if (parsed && typeof parsed === 'object' && !Array.isArray(parsed) && '_cb' in parsed) {
        if (isG4) { ok = false; detail = 'G4 engine returned content with `_cb` still in it'; }
        if (entry.expected_binding && JSON.stringify(parsed._cb) !== JSON.stringify(entry.expected_binding)) {
          ok = false; detail = `binding MISMATCH: got ${JSON.stringify(parsed._cb)}`;
        }
        const { _cb, ...rest } = parsed;
        void _cb;
        content = JSON.stringify(rest);
        if (ok) detail += ' — read through `_cb` (old client parses past the unknown key)';
      } else if (!isG4 && entry.expected_binding) {
        ok = false; detail = 'expected mobile to have sent a v2 binding, found none';
      }
      if (ok && entry.expected_plaintext_json !== undefined && content !== entry.expected_plaintext_json) {
        ok = false; detail = `MISMATCH: got ${plaintext}`;
      }
      record('channel_messages', name, ok, detail);
    } catch (e) {
      const tagMatch = /^\[E2EE:([A-Z_]+)\]/.exec(e.message);
      if (isG4 && entry.g4_expected_error_tag) {
        const ok = tagMatch?.[1] === entry.g4_expected_error_tag;
        record('channel_messages', name, ok, ok ? `correctly refused by the G4 engine: ${e.message}` : `wrong refusal: ${e.message}`);
        continue;
      }
      const expectFail = entry.expected_to_decrypt === false;
      record('channel_messages', name, expectFail, expectFail ? `correctly threw: ${e.message}` : `unexpectedly threw: ${e.message}`);
    }
  }
}

// ----------------------------------------------------------------------------
// file_blobs
// ----------------------------------------------------------------------------
async function verifyFileBlobs(list) {
  if (!list?.length) return;
  console.log('\n-- file_blobs --');
  const cryptoUtils = await import(`${DESKTOP}/src/utils/crypto.ts`);
  for (const [i, entry] of list.entries()) {
    const name = entry.case_name ?? `entry-${i}`;
    try {
      const key = await cryptoUtils.importKeyFromBase64(entry.key_b64);
      const encryptedBlob = new Blob([Buffer.from(entry.encrypted_b64, 'base64')]);
      const decrypted = await cryptoUtils.decryptBlob(encryptedBlob, key, entry.bundle_iv ? null : entry.iv_b64, 'application/octet-stream');
      const decryptedBytes = Buffer.from(await decrypted.arrayBuffer());
      const actualSha256 = sha256Hex(decryptedBytes);
      const matches = actualSha256 === entry.expected_sha256;
      record('file_blobs', name, matches, matches ? 'sha256 matches' : `MISMATCH: expected ${entry.expected_sha256} got ${actualSha256}`);
    } catch (e) {
      const expectFail = entry.expected_to_decrypt === false;
      record('file_blobs', name, expectFail, expectFail ? `correctly threw: ${e.message}` : `unexpectedly threw: ${e.message}`);
    }
  }
}

// ----------------------------------------------------------------------------
// pow_solutions
// ----------------------------------------------------------------------------
async function verifyPowSolutions(list) {
  if (!list?.length) return;
  console.log('\n-- pow_solutions --');
  const powUtil = await import(`${API}/src/auth/pow.util.ts`);
  for (const [i, entry] of list.entries()) {
    const name = entry.case_name ?? `entry-${i}`;
    try {
      const challenge = powUtil.verifyChallengeToken(entry.challenge_token, entry.secret, entry.nowMs ?? Date.now());
      const actualValid = challenge != null && powUtil.meetsDifficulty(challenge, entry.nonce, entry.difficulty);
      const expected = entry.expected_valid !== undefined ? entry.expected_valid : true;
      record('pow_solutions', name, actualValid === expected, `expected=${expected} actual=${actualValid}`);
    } catch (e) {
      record('pow_solutions', name, entry.expected_valid === false, `threw: ${e.message}`);
    }
  }
}

// ----------------------------------------------------------------------------
// attest_headers
// ----------------------------------------------------------------------------
async function verifyAttestHeaders(list) {
  if (!list?.length) return;
  console.log('\n-- attest_headers --');
  const attestationUtil = await import(`${API}/src/common/attestation.util.ts`);
  for (const [i, entry] of list.entries()) {
    const name = entry.case_name ?? `entry-${i}`;
    try {
      const actualValid = attestationUtil.verifyAttestation(entry.token_b64, [entry.secret], entry.nowMs ?? Date.now());
      const expected = entry.expected_valid !== undefined ? entry.expected_valid : true;
      record('attest_headers', name, actualValid === expected, `expected=${expected} actual=${actualValid}`);
    } catch (e) {
      record('attest_headers', name, entry.expected_valid === false, `threw: ${e.message}`);
    }
  }
}

await verifyDeviceProofs(input.device_proofs);
await verifyDmEnvelopes(input.dm_envelopes);
await verifyChannelMessages(input.channel_messages);
await verifyFileBlobs(input.file_blobs);
await verifyPowSolutions(input.pow_solutions);
await verifyAttestHeaders(input.attest_headers);

const total = results.length;
const failed = results.filter(r => !r.pass);

console.log(`\n=== ${total - failed.length}/${total} passed ===`);
if (failed.length > 0) {
  console.log(`\nFAILED (${failed.length}):`);
  for (const f of failed) console.log(`  - ${f.group} / ${f.name}: ${f.detail}`);
  process.exit(1);
}
if (total === 0) {
  console.log('WARNING: input file contained no recognized entries in any section — nothing was verified.');
  process.exit(1);
}
process.exit(0);
