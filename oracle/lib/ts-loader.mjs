// Minimal, self-contained ESM loader (Node module customization hooks) that
// lets the oracle scripts `import()` REAL Cipherline TypeScript source files
// directly from apps/desktop and apps/api by absolute path, with:
//
//   1. TypeScript type-stripping via esbuild's single-file `transform` (NOT a
//      bundler — every relative import specifier in the source is preserved
//      byte-for-byte; esbuild only removes type syntax and downlevels
//      nothing since target is esnext). This is the same tool Vite/tsc-adjacent
//      tooling in this monorepo already uses, applied file-by-file.
//   2. Extensionless relative-import resolution (`./storage` -> `storage.ts`),
//      since these source files are written for a bundler and Node's native
//      ESM resolver never guesses extensions.
//   3. A short allowlist of specifier rewrites for Electron/DOM-only modules
//      that cannot run outside Electron/a browser — see stub-map.mjs. Every
//      other import (crypto, @noble/*, other repo source files) resolves
//      completely normally, walking up to the monorepo's real node_modules.
//
// This is intentionally NOT a bundler: nothing is inlined, nothing is
// rewritten except the handful of explicit stub redirects, and no repo file
// is ever modified — the loader only decides which bytes Node sees when it
// asks to load a given URL.
import { readFileSync, existsSync, statSync } from 'node:fs';
import { fileURLToPath, pathToFileURL } from 'node:url';
import path from 'node:path';
import * as esbuild from 'esbuild';
import { STUB_MAP } from './stub-map.mjs';

const CANDIDATE_EXTS = ['.ts', '.tsx', '.mts', '.js', '.mjs', '.cjs', '.json'];

function tryResolveExtensionless(basePath) {
  // Exact file already has an extension esbuild/Node understands.
  if (existsSync(basePath)) {
    const st = statSync(basePath);
    if (st.isFile()) return basePath;
  }
  for (const ext of CANDIDATE_EXTS) {
    const candidate = basePath + ext;
    if (existsSync(candidate)) return candidate;
  }
  // Directory with an index file (not used by this codebase's relative
  // imports today, but cheap to support correctly).
  for (const ext of CANDIDATE_EXTS) {
    const candidate = path.join(basePath, 'index' + ext);
    if (existsSync(candidate)) return candidate;
  }
  return null;
}

export async function resolve(specifier, context, nextResolve) {
  const parentURL = context.parentURL || '';

  const stubbed = STUB_MAP(specifier, parentURL);
  if (stubbed) {
    return { url: pathToFileURL(stubbed).href, shortCircuit: true };
  }

  // Only handle relative/absolute filesystem specifiers ourselves; bare
  // package specifiers (node:crypto, @noble/curves/ed25519, ...) and
  // already-resolved file: URLs go through Node's normal resolver, which
  // correctly walks up to the monorepo root node_modules.
  //
  // A specifier may carry a `?query` cache-buster (see freshImport() in
  // lib/helpers.mjs — used to get an independent top-level-state copy of a
  // module, e.g. one e2ee-engine.ts instance per simulated device so each
  // has its own replay-guard Set). Strip it for filesystem resolution, then
  // reattach it to the resolved URL so Node's module cache treats it as a
  // distinct module instance.
  const qIdx = specifier.indexOf('?');
  const specifierNoQuery = qIdx === -1 ? specifier : specifier.slice(0, qIdx);
  let query = qIdx === -1 ? '' : specifier.slice(qIdx);

  // Propagate an `?instance=` tag from parent to child: a relative import
  // reached FROM a freshImport()-tagged module (see helpers.mjs) inherits the
  // SAME tag, so the whole subgraph of sibling source files sharing
  // module-level state (e.g. e2ee-engine.ts -> ./channel-keys) gets isolated
  // together as one "device". Explicit stub redirects (handled above, before
  // this point) are exempt on purpose — the storage stub stays ONE shared
  // instance; it does its own device-switching via __useDevice().
  if (!query && parentURL.includes('?instance=')) {
    const parentQuery = parentURL.slice(parentURL.indexOf('?'));
    query = parentQuery;
  }

  const isRelative = specifierNoQuery.startsWith('./') || specifierNoQuery.startsWith('../');
  const isAbsoluteFsPath = specifierNoQuery.startsWith('/');
  if (!isRelative && !isAbsoluteFsPath) {
    return nextResolve(specifier, context);
  }

  const baseDir = parentURL ? path.dirname(fileURLToPath(parentURL)) : process.cwd();
  const basePath = isAbsoluteFsPath ? specifierNoQuery : path.resolve(baseDir, specifierNoQuery);
  const resolved = tryResolveExtensionless(basePath);
  if (!resolved) {
    // Let Node produce its normal, informative not-found error.
    return nextResolve(specifier, context);
  }
  if (query) {
    return { url: pathToFileURL(resolved).href + query, shortCircuit: true };
  }
  return { url: pathToFileURL(resolved).href, shortCircuit: true };
}

const TS_EXT = new Set(['.ts', '.tsx', '.mts']);

export async function load(url, context, nextLoad) {
  let filePath;
  try {
    filePath = fileURLToPath(url);
  } catch {
    return nextLoad(url, context);
  }
  const ext = path.extname(filePath);
  if (!TS_EXT.has(ext)) {
    return nextLoad(url, context);
  }

  const source = readFileSync(filePath, 'utf8');
  const result = await esbuild.transform(source, {
    loader: ext === '.tsx' ? 'tsx' : 'ts',
    format: 'esm',
    target: 'esnext',
    platform: 'node',
    sourcefile: filePath,
    sourcemap: 'inline',
    // Class fields as real defineProperty semantics, matching tsconfig's
    // useDefineForClassFields / modern TS output — not load-bearing for any
    // module we exercise (no decorators/class-field edge cases in the crypto
    // paths) but kept faithful to how the real build compiles this source.
  });
  return { format: 'module', source: result.code, shortCircuit: true };
}
