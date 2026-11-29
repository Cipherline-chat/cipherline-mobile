// Extract the RN app's design tokens into design/tokens.json — the ONE source the Swift and
// Kotlin token files are generated from.
//
//   cd <cipherline-mobile checkout> && npx tsx <this file> <cipherline-native>/design/tokens.json
//
// tokens.ts and typography.ts are imported as modules (they import nothing). motion.ts
// imports react-native-reanimated, so its plain numeric tables are read from the source text.
import { readFileSync, writeFileSync } from 'node:fs';
import { execSync } from 'node:child_process';
import path from 'node:path';
import { pathToFileURL } from 'node:url';

const out = process.argv[2];
if (!out) throw new Error('usage: extract-tokens.mts <out.json>');
const src = path.resolve('src/design');
const tokens = await import(pathToFileURL(path.join(src, 'tokens.ts')).href);
const typo = await import(pathToFileURL(path.join(src, 'typography.ts')).href);
const motionText = readFileSync(path.join(src, 'motion.ts'), 'utf8');

function numberTable(name: string): Record<string, number> {
  const m = new RegExp(`export const ${name} = \\{([\\s\\S]*?)\\n\\}`).exec(motionText);
  if (!m) throw new Error(`motion.ts: ${name} not found`);
  const outT: Record<string, number> = {};
  for (const line of m[1].split('\n')) {
    const kv = /^\s*([A-Za-z0-9_]+):\s*([0-9.]+),/.exec(line);
    if (kv) outT[kv[1]] = Number(kv[2]);
  }
  return outT;
}
function curves(): Record<string, number[]> {
  const m = /export const easingCurves = \{([\s\S]*?)\n\}/.exec(motionText);
  if (!m) throw new Error('motion.ts: easingCurves not found');
  const outC: Record<string, number[]> = {};
  for (const line of m[1].split('\n')) {
    const kv = /^\s*([A-Za-z]+):\s*\[([^\]]+)\]/.exec(line);
    if (kv) outC[kv[1]] = kv[2].split(',').map((v) => Number(v.trim()));
  }
  return outC;
}
function spring(name: string) {
  const m = new RegExp(`export const ${name}: WithSpringConfig = \\{([^}]*)\\}`).exec(motionText);
  if (!m) throw new Error(`motion.ts: ${name} not found`);
  return Object.fromEntries([...m[1].matchAll(/(\w+):\s*([0-9.]+)/g)].map((x) => [x[1], Number(x[2])]));
}

const t = tokens.tokens;
const rev = execSync('git rev-parse --short HEAD').toString().trim();
const doc = {
  $source: `cipherline-mobile ${rev}: src/design/{tokens,typography,motion}.ts`,
  colors: t.colors,
  semantic: t.semantic,
  washes: t.washes,
  glow: t.glow,
  glass: t.glass,
  statusColors: t.statusColors,
  avatarPalette: t.avatarPalette,
  okButton: t.okButton,
  seaGlass: { lume: t.geometry.seaGlass, flash: t.geometry.seaGlassFlash, ok: t.geometry.seaGlassOk },
  radii: t.radii,
  spacing: t.spacing,
  borders: { hairlineWidth: t.borders.hairlineWidth, focusRingWidth: t.borders.focusRingWidth },
  avatarSizes: t.avatarSizes,
  controls: t.controls,
  geometry: t.geometry,
  buttonPadding: t.buttonPadding,
  elevation: Object.fromEntries(Object.entries(t.elevation).filter(([, v]: any) => v.rgba).map(([k, v]: any) => [k, { color: v.rgba, offsetY: v.offsetY, blur: v.blur }])),
  fonts: typo.fontFamily,
  type: typo.roles,
  motion: {
    durations: numberTable('durations'),
    timings: numberTable('timings'),
    easings: curves(),
    springs: { cl: spring('CL_SPRING'), snappy: spring('Snappy'), bouncy: spring('Bouncy'), gentle: spring('Gentle') },
  },
};
writeFileSync(out, JSON.stringify(doc, null, 2) + '\n');
console.log(`wrote ${out}`);
