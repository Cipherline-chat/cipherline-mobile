# Cipherline crypto oracle — cross-implementation test vectors

Drives the **real** Cipherline desktop (`apps/desktop/electron/*.ts`,
`apps/desktop/src/utils/*.ts`) and API (`apps/api/src/**/*.ts`) TypeScript
source directly — under plain Node 22, with only Electron/DOM-only
dependencies stubbed out — and dumps deterministic-**schema** JSON test
vectors so a from-scratch mobile port (React Native / Kotlin / Swift /
whatever) can be proven byte-compatible with the desktop client and the
server's verification code.

**No logic is reimplemented anywhere in this oracle.** Every value in
`out/*.json` came from calling the actual exported function in the actual
repo file cited in that file's `source` field. Where a value needed to be
exposed but the real function doesn't return it (e.g. an ephemeral private
key that's used and discarded), that is called out explicitly — see
"Encrypt-replay vs decrypt-only" below.

This directory is entirely self-contained and read-only with respect to the
Cipherline desktop/API source checkout — nothing here ever writes
to it; it only imports source files from it.

## Quick start

```bash
./run.sh
```

Regenerates every vector file, builds the sample mobile-output fixture, and
runs the reverse-oracle self-test (PASS on a known-good input, FAIL on a
deliberately corrupted copy). This is the same thing CI/a developer should
run after any crypto-relevant change on the desktop/API side to refresh the
vectors.

To run pieces individually:

```bash
node run.mjs gen-test-vectors.mjs              # regenerate out/*.json
node run.mjs build-sample-mobile-output.mjs    # regenerate out/sample-mobile-output.json
node run.mjs verify-mobile-vectors.mjs [file]  # verify a mobile-output JSON file (default: out/sample-mobile-output.json)
```

## How it works (for anyone extending this oracle)

- **`lib/ts-loader.mjs`** — a Node [module customization
  hook](https://nodejs.org/api/module.html#customization-hooks) that lets
  `import()` load a `.ts` file straight from the repo: it strips TypeScript
  types with `esbuild`'s single-file `transform` (not a bundler — every
  relative import specifier is preserved byte-for-byte, nothing is inlined)
  and resolves the extensionless relative imports this codebase's source
  uses (`./storage` → `storage.ts`) since Node's ESM resolver never guesses
  extensions.
- **`lib/stub-map.mjs` + `lib/stubs/*.mjs`** — the ONLY specifier rewrites
  the loader performs, and the complete list of what's stubbed (see table
  below).
- **`lib/randomness-recorder.mjs`** — installs a permanent wrapper around
  `node:crypto`'s `randomBytes`/`generateKeyPairSync` (toggle-recorded via
  `captureRandomness()`) used to expose otherwise-internal ephemeral
  keys/IVs for the one "encrypt-replay" case in `dm-envelope-v3.json`. **Must
  be the first import** in any entrypoint that uses it — see its header
  comment for the empirically-confirmed reason (Node's ESM-facade for a CJS
  builtin snapshots property values at the whole process's first `import`
  of that builtin, not per-call).
- **`lib/helpers.mjs`** — `writeVectorFile`, `freshImport` (get an
  independent, freshly-evaluated copy of a module — needed because
  `e2ee-engine.ts`'s replay-guard and `channel-keys.ts`'s hot cache are
  module-scope state correctly modeling ONE real device; simulating several
  devices in one process needs one instance each), `IDS`, `sha256Hex`,
  `deterministicBuffer`.

### What's stubbed, and why

| Real specifier | Stub | Why |
|---|---|---|
| `electron` | `lib/stubs/electron-stub.mjs` | Not installed as a runnable Electron process; only reachable via `storage.ts`, which is itself replaced (below) — kept as a defensive fallback. |
| `./storage` (from `apps/desktop/electron/*.ts`) | `lib/stubs/storage-stub.mjs` | Real `storage.ts`'s `secureStore` wraps values with an OS-keystore-wrapped AES key (Electron `safeStorage`) purely for **at-rest** protection on disk — orthogonal to the E2EE algorithms under test, which only see already-decrypted plaintext values either way. The stub is an in-memory Map with the identical `get/set/setMany/delete/keys/initialize` interface, PLUS a `__useDevice(name)` control surface this oracle uses to simulate several independent devices sharing the one real `secureStore`-consuming module code. |
| `./secureLocalStore`, `./messageStore`, `../services/backupRegistry` (from `apps/desktop/src/utils/crypto.ts` only) | `lib/stubs/*-stub.mjs` | Pulled in **only** by `exportLocalHistory()`/`importLocalHistory()` (the full backup-vault export/import flow), which the oracle never calls — `file-crypto.json` only drives the WebCrypto blob/backup primitives crypto.ts also exports. Every stub function throws loudly if ever actually invoked, so a silent wrong-answer is impossible. |

Every other import — `crypto`, `node:crypto`, `@noble/curves/ed25519`, other
repo source files, `packages/shared` types — resolves **completely
normally**, walking up to the monorepo's real `node_modules`.

`window` is aliased to `globalThis` (`lib/globals-shim.mjs`) so
`window.crypto.subtle`/`window.btoa`/`window.atob` resolve to Node 22's
already-global WebCrypto/base64 implementations — no shimming of the crypto
algorithms themselves, only the `window.` prefix desktop renderer code uses.

### Functions that could NOT be driven directly, and what was done instead

- **`deriveWrapKeyV2`** (`e2ee-engine.ts`) — a private, non-exported
  function. Exercised for real on every `encryptForDevices()`/
  `decryptEnvelope()` call; `dm-envelope-v3.json`'s
  `encrypt-replay-worked-example` case additionally captures its raw ECDH
  inputs so a port can recompute the exact same `crypto.hkdfSync` call.
- **The v1 legacy recovery-backup ENCODER** (`file-crypto.json` §5.5) — no
  encoder exists anywhere in the current codebase (only the decoder,
  `decryptBackup()`/`parseBackupHeader()`, still reads old backups for
  compatibility). The real `deriveBackupKey()` was called with v1's own
  parameters and the bytes hand-assembled per the documented layout (a
  standard WebCrypto `AES-GCM` encrypt call — no Cipherline-specific logic to
  reimplement); the DECODE side that then reads those bytes back is 100%
  real, unmodified code.
- **The client-side attestation signer** (`attestation.json`) and **the PoW
  solve loop** — both are inlined directly inside
  `apps/desktop/electron/main.ts`'s `ipcMain.handle(...)` bodies, not
  exported as standalone functions, and wrapped in Electron IPC plumbing
  (`isTrustedSender`, `ipcMain`) that has nothing to do with the crypto
  itself. The oracle executes the identical few lines of plain
  `node:crypto` those handlers contain (copied verbatim, not
  reimplemented), and cross-verifies every output against the real,
  unmodified server-side verifier (`attestation.util.ts` /
  `pow.util.ts`).
- **The chunked/manifest-era legacy backup layout** (`incrementalBackup.ts`)
  — out of scope: it's many small files, not a single blob, so a
  representative sample isn't a single JSON-embeddable fixture the way the
  v1/v2/v3 formats are. Noted in `backup-container-v3.json`'s
  `legacy_v2_full_vault_note`.

## Vector files

Every file has a top-level `schema` string and a `source` array of
`file:line` pointers into the real repo. All figures below are for one
representative generation; exact byte counts are not stable run-to-run
(fresh real key material every time) — case *counts* and pass/fail
*outcomes* are.

| File | Schema producer (real function) | Cases | Encrypt-replay or decrypt-only? |
|---|---|---|---|
| `identity.json` | `ensureSignalIdentity`, `generateRotationBundle` (`signal-identity.ts`) | 3: fresh generation, idempotent reload, rotation | N/A — key generation, not encrypt/decrypt |
| `device-proof.json` | `registerProofMessage`, `verifyRegisterProof` (`identity-proof.util.ts`) | 3: normal, unicode userId, 5 boundary-length/timestamp subcases | Both — message+signature can be reproduced exactly by any Ed25519 signer, AND `verifyRegisterProof()` is run for real on every one |
| `dm-envelope-v3.json` | `encryptForDevices`, `decryptEnvelope` (`e2ee-engine.ts`) | 14: 11 `ClientContent` variants (to 3 devices: 2 real recipient devices + the sender's own 2nd device / self-fan-out) + tampered-ciphertext-MUST-FAIL + wrong-recipient-MUST-FAIL + 1 encrypt-replay worked example | **13 decrypt-only**, **1 encrypt-replay** (`encrypt-replay-worked-example` — the only case with raw ephemeral/content-key/IV material exposed) |
| `channel-sender-key.json` | `rotateChannelKey`, `setChannelKey` (`channel-keys.ts`) + `encryptChannelMessage`, `decryptChannelMessage` (`e2ee-engine.ts`) | 4: epoch-1 create+message, epoch-2 rotation (+ proves the epoch-1 message still decrypts), wrong-sender-identity-MUST-FAIL, tampered-ciphertext-MUST-FAIL | Decrypt-only (Sender-Key ciphertexts are deterministic given the key+nonce, but the nonce/key themselves are fresh randomness every run) |
| `file-crypto.json` | `encryptBlob`/`decryptBlob`, `sanitizeMime`, `deriveBackupKey`/`encryptBackup`/`decryptBackup`/`parseBackupHeader`, `encryptWithKey`/`decryptWithKey` (`crypto.ts`) | 6 top-level cases (object, not array): 1 MiB attachment (both IV-bundling variants), avatar-format-is-identical proof, MIME sanitizer (7 subcases), v2 recovery backup + wrong-password-MUST-FAIL, v1 legacy recovery backup, reusable-key chunk encryption | Decrypt-only (all of these use random IVs/salts internally; correctness is proven via SHA-256/plaintext round-trip, not exact-ciphertext matching) |
| `safety-number.json` | `computeSafetyNumber`, `formatSafetyNumber` (`safetyNumber.ts`) | 3 pairs | **Deterministic, fully replayable** — pure function of the two public keys, no randomness involved at all |
| `backup-container-v3.json` | `ContainerWriter`, `openContainer` (`backupContainer.ts`) | 2: fresh 5-record write (+ wrong-password-MUST-FAIL), in-place update (1 record changed, 4 carried by reference) | Decrypt-only |
| `kdf.json` | `deriveUserSubkey` (`localMasterKey.ts`) | 2 (one per test userId) | Decrypt-only, proven via a real-vs-independently-derived cross-encrypt/decrypt check (see below) |
| `pow.json` | `issueChallengeToken`/`verifyChallengeToken`/`meetsDifficulty` (`pow.util.ts`) | 4: difficulty 0/8/12 (brute-forced real solve) + 1 **format-surprise finding** (see below) | Encrypt-replay (challenge/solve is fully deterministic given the inputs) |
| `attestation.json` | `verifyAttestation` (`attestation.util.ts`) | 3 pairs + 4 failure cases | Encrypt-replay (HMAC is deterministic given secret+timestamp) |
| `channel-binding-v2.json` | Desktop **G4** (monorepo merge `afa7ee64`): `encryptChannelMessage`/`decryptChannelMessage` (`e2ee-engine.ts`), the replay ledger (`channel-replay.ts`), `oldestFirst` (`channelIntegrity.ts`). Generated by its own `gen-channel-binding.mjs` against a G4 tree (the main checkout predates it — see that script's header) | 14 messages (v2 bound, unbound, legacy v1, copied `_cb`, future version, forged re-bind) · 27 single-shot decrypt verdicts · 6 stateful ledger sequences (replay, re-encoded nonce, legacy replay, failed-check-claims-nothing, restart, oldest-first) · 6 ledger entries | **Byte-exact both ways**: every sealed plaintext (binding included) is reproduced by `bindChannelContent`, every decrypt verdict — content string or `[E2EE:CHANNEL_*]` text — by the port, every ledger key/tag by `channelReplayKey`/`channelMessageIdTag` |

`sample-mobile-output.json` is a **separate**, leaner schema
(`cipherline.mobile-output.v1`) standing in for what a real mobile port would
submit — see "The reverse oracle" below.

### `kdf.json`'s cross-check technique

`deriveUserSubkey()` returns a `CryptoKey` created with `extractable: false`
(by design — the app can't exfiltrate it even if compromised), so its raw
bytes can't be dumped directly. Each case instead: (1) calls the REAL
`deriveUserSubkey()` and encrypts a known plaintext with its non-extractable
output, then (2) independently re-derives the identical key via the exact
same `crypto.subtle.deriveKey(...)` call with `extractable: true` flipped
(not a reimplementation of HKDF — the identical standard WebCrypto call, one
flag different, purely so this oracle can expose bytes), and decrypts step
(1)'s ciphertext with it. Decryption only succeeds if the two keys are
byte-identical — confirmed `true` in both cases in the generated file. This
same "real non-extractable key encrypts, independently-derived extractable
key decrypts" pattern is also how `file-crypto.json` proves `deriveBackupKey()`
derivations are correct.

### `pow.json`'s desktop-client bug finding

**`DESKTOP_CLIENT_BUG-pow-input-mismatch`** in `pow.json`: the live Electron
client (`AuthScreen.tsx` → `main.ts`'s `pow:solve` IPC handler) hashes its
PoW solve attempts over the **full 3-part** `challenge_token` string
(`<ts>.<rand>.<hmac>`), but the server's `verifyChallengeToken()` strips the
trailing `.{hmac}` segment first and only ever difficulty-checks
`sha256("<ts>.<rand>:<nonce>")` — a different string. The vector file proves
this empirically (not just by reading the source): a nonce solved against
the client's actual input essentially never satisfies the server's real
check. **This bug is currently dormant** because `REGISTER_POW_DIFFICULTY`
defaults to `0` (disabled) — the moment an operator enables it, the official
desktop client's registrations would start failing PoW. **A mobile port must
NOT copy the live desktop client's behavior** — hash over the 2-part
`<ts>.<rand>` prefix instead, matching what the server actually checks. See
the case's `mobile_port_guidance` field for the exact fix.

### `safety-number.json`'s doc/code mismatch

Confirmed by real execution, not just reading: `safetyNumber.ts`'s header
comment says "twelve groups of five decimal digits" (matching Signal's
format), but the loop bound (`for (let i = 0; i < 30; i += 5)` over the
first 30 of 64 SHA-512 bytes) produces exactly **6** groups, always. Every
case in the file confirms `group_count: 6`. A mobile port must implement 6
groups, not 12.

## The reverse oracle: `verify-mobile-vectors.mjs`

Reads a JSON file in the `cipherline.mobile-output.v1` schema — a MOBILE
port's actual output, shaped as:

```jsonc
{
  "device_proofs":   [{ userId, identityKeyB64, proofTs, signature_b64, expected_valid }],
  "dm_envelopes":    [{ envelope_b64, recipient_device_id, spk_priv_hex, spk_pub_b64, spk_id,
                         otp_priv_hex?, otp_pub_b64?, otp_id?, expected_content_json }],
  "channel_messages":[{ channel_id, epoch, nonce_b64, ciphertext_b64, signature_b64,
                         sender_identity_pub_b64, channel_key_b64, expected_plaintext_json }],
  "file_blobs":      [{ key_b64, iv_b64?, bundle_iv, encrypted_b64, expected_sha256 }],
  "pow_solutions":   [{ challenge_token, secret, nonce, difficulty, nowMs, expected_valid }],
  "attest_headers":  [{ token_b64, secret, nowMs, expected_valid }]
}
```

...and for every entry in every section, calls the REAL desktop/API
decrypt/verify function and prints `[PASS]`/`[FAIL]`, exiting non-zero if
anything failed. `dm_envelopes`/`channel_messages`/`file_blobs` entries may
set `expected_to_decrypt: false` for a deliberate should-fail case (mirroring
`dm-envelope-v3.json`'s MUST-FAIL cases) — the verifier treats a thrown error
as a PASS in that situation.

**`build-sample-mobile-output.mjs`** produces `out/sample-mobile-output.json`
by re-running the real desktop/API code as a stand-in for an actual mobile
port (since none exists yet) — proving the verifier passes on a known-good
input before it's trusted to catch a broken one. `run.sh` additionally
corrupts a copy (flips one character in a DM envelope's base64) and confirms
the verifier both reports `[FAIL]` on that specific case AND exits non-zero.

To check a real mobile port's output once one exists: have it dump its own
encrypt/sign outputs into this exact schema (with the real private key
material the DESKTOP-side recipient/verifier needs — these are TEST
fixtures with throwaway keys, never real user keys) and run
`node run.mjs verify-mobile-vectors.mjs path/to/that.json`.

## Regenerating after a desktop/API crypto change

```bash
./run.sh
```

If a source file's exported function signature changed, the corresponding
section of `gen-test-vectors.mjs` (search for the file:line comments) or
`verify-mobile-vectors.mjs` will need a matching update — they call these
functions directly, so a signature change is a compile-adjacent (not
silent) break: `esbuild` will still transpile fine (it doesn't type-check),
but the call will throw or behave differently at runtime, which `run.sh`'s
`set -e` will surface immediately.
