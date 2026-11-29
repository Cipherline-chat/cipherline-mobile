#!/usr/bin/env node
// REVERSE oracle for achievements: Rust-made merges and slot payloads, checked by the REAL desktop
// TypeScript (state.ts mergeState / sanitizeState, achievementsSyncService parse). Exits non-zero on
// any mismatch.
//   ACH_REVERSE_OUT=/tmp/x.json cargo test -p cl-sync emit_reverse_vectors
//   CIPHERLINE_MONOREPO=<checkout> node run.mjs verify-achievements-vectors.mjs /tmp/x.json
import './lib/randomness-recorder.mjs';
import path from 'node:path';
import { readFileSync } from 'node:fs';
import { isDeepStrictEqual } from 'node:util';
import { DESKTOP } from './lib/helpers.mjs';

const S = await import(path.join(DESKTOP, 'src', 'utils', 'achievements', 'state.ts'));
const input = JSON.parse(readFileSync(process.argv[2], 'utf8'));
let fail = 0;
const canon = (v) => JSON.parse(JSON.stringify(v, (_k, x) => (x && typeof x === 'object' && !Array.isArray(x) ? Object.fromEntries(Object.entries(x).sort(([p], [q]) => (p < q ? -1 : 1))) : x)));
input.cases.forEach((c, i) => {
  const a = S.sanitizeState(c.a), b = S.sanitizeState(c.b);
  const desktopMerge = S.mergeState(a, b);
  const okMerge = isDeepStrictEqual(canon(desktopMerge), canon(S.sanitizeState(c.merged)));
  // The payload Rust writes parses with desktop's reader to the same state.
  const parsed = S.sanitizeState(JSON.parse(c.payload).state);
  const okPayload = isDeepStrictEqual(canon(parsed), canon(desktopMerge));
  // Desktop merging Rust's result back in is a no-op (idempotent across implementations).
  const okIdem = S.sameState(S.mergeState(S.sanitizeState(c.merged), a), desktopMerge);
  const ok = okMerge && okPayload && okIdem;
  if (!ok) fail++;
  console.log(`  [${ok ? 'PASS' : 'FAIL'}] case ${i} merge=${okMerge} payload=${okPayload} idempotent=${okIdem}`);
});
console.log(fail ? `${fail} FAILED` : `all ${input.cases.length} cases PASS`);
process.exit(fail ? 1 : 0);
