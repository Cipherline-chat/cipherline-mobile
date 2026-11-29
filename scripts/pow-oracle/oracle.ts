// Live proof of the registration proof-of-work: the API's OWN issuer + verifier (pow.util.ts) against
// the native app's Rust solver (core/cl-crypto/src/pow.rs via examples/pow_solve.rs).
//   cargo build --release -p cl-crypto --example pow_solve
//   node --experimental-strip-types scripts/pow-oracle/oracle.ts target/release/examples/pow_solve <monorepo>/apps/api/src/auth/pow.util.ts
// Oracle: the API's own pow.util.ts issues + verifies; the native app's Rust solver solves.
// argv[2] = the solver binary, argv[3] = the API's apps/api/src/auth/pow.util.ts (read-only, never copied).
const { issueChallengeToken, verifyChallengeToken, meetsDifficulty, parsePowDifficulty } = await import(process.argv[3]);
import { execFileSync } from 'node:child_process';
import { randomBytes } from 'node:crypto';

const secret = randomBytes(32).toString('hex');
const bin = process.argv[2];
for (const d of [1, 8, 16, 20, 22]) {
  const difficulty = parsePowDifficulty(String(d));
  const tokens = Array.from({ length: d >= 20 ? 2 : 4 }, () => issueChallengeToken(secret, Date.now(), randomBytes(16).toString('hex')));
  const out = execFileSync(bin, [String(difficulty), ...tokens], { encoding: 'utf8' }).trim().split('\n');
  let ok = 0, bad = 0, fullTokenWouldPass = 0;
  const times: number[] = [];
  for (const line of out) {
    const [token, nonce, ms] = line.split(' ');
    const challenge = verifyChallengeToken(token, secret, Date.now());
    if (challenge && meetsDifficulty(challenge, nonce, difficulty)) ok++; else bad++;
    // Negative control: the desktop bug (hashing the whole 3-part token) does NOT verify.
    if (meetsDifficulty(token, nonce, difficulty)) fullTokenWouldPass++;
    times.push(Number(ms));
  }
  // Negative control 2: a tampered nonce fails.
  const [t0, n0] = out[0].split(' ');
  const tampered = meetsDifficulty(verifyChallengeToken(t0, secret, Date.now())!, String(Number(n0) + 1), difficulty) && difficulty >= 16;
  console.log(`difficulty ${difficulty}: server-verified ${ok}/${ok + bad}; full-token-hash would pass ${fullTokenWouldPass}; tampered nonce passes: ${tampered}; solve ms ${times.join(',')}`);
}
