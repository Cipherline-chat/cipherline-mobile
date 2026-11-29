#!/usr/bin/env node
// Extract every icon the RN app exports (src/design/icons/index.ts) into design/icons.json as
// ABSOLUTE M/L/C/Q/Z path data: circles, ellipses, rects, lines, polylines, arcs, relative and
// shorthand commands are all converted here, so each platform needs only a tiny parser.
//
//   node design/tools/extract-icons.mjs <cipherline-mobile checkout> design/icons.json
//
// Sources: the app's own DS stroke set (`DS_ICON_NODES` in icons/ds.tsx) and Lucide (ISC),
// both drawn on a 24×24 grid with round caps/joins; stroke width 2.2 (DS_STROKE) for all.
import { readFileSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import vm from 'node:vm';
import { arcToCubics, ellipse, f, normalize, rrect } from './svgpath.mjs';

const [mobile, out] = process.argv.slice(2);
if (!mobile || !out) throw new Error('usage: extract-icons.mjs <mobile> <out.json>');
const iconsDir = path.join(mobile, 'src/design/icons');
const lucideDir = path.join(mobile, 'node_modules/lucide-react-native/dist/esm/icons');
const index = readFileSync(path.join(iconsDir, 'index.ts'), 'utf8');
const ds = readFileSync(path.join(iconsDir, 'ds.tsx'), 'utf8');

// ── sources ──
const lucideImports = Object.fromEntries([...index.matchAll(/import (L_\w+) from 'lucide-react-native\/icons\/([\w-]+)';/g)].map((m) => [m[1], m[2]]));
const start = ds.indexOf('export const DS_ICON_NODES = {');
const endMatch = /\n\}(?: as const)?(?: satisfies [^;]+)?;/.exec(ds.slice(start));
if (start < 0 || !endMatch) throw new Error('DS_ICON_NODES not found');
const dsLiteral = ds.slice(ds.indexOf('{', start), start + endMatch.index + 2).replace(/\bas const\b/g, '');
const dsNodes = vm.runInNewContext(`(${dsLiteral})`, {
  p: (d, extra = {}) => ['path', { d, ...extra }],
  rect: (a) => ['rect', a],
  circle: (a) => ['circle', a],
  // Module-level string constants the literal references (e.g. SLASH_PATH).
  ...Object.fromEntries([...ds.matchAll(/export const ([A-Z_]+) = '([^']*)';/g)].map((m) => [m[1], m[2]])),
});
function lucideNodes(file) {
  const src = readFileSync(path.join(lucideDir, `${file}.mjs`), 'utf8');
  const m = /const iconData = (\{[\s\S]*?\n\});/.exec(src);
  if (!m) throw new Error(`lucide ${file}: no icon data`);
  return vm.runInNewContext(`(${m[1]})`, {}).node;
}
const icons = {};
// Desktop-only glyphs the RN app does not export. Desktop is the reference: its Save-for-me
// indicator is lucide `Save` (the floppy), not the bookmark the RN app maps IconSave to.
const DESKTOP_LUCIDE = { IconSaveFloppy: 'save', IconArchive: 'archive', IconPinDesktop: 'pin' };
// Every DS icon by its own name too (`MIcons.Cam`), since screens use some not re-exported.
for (const [dsName, nodes] of Object.entries(dsNodes)) icons[`Ds${dsName}`] = { source: `ds:${dsName}`, nodes };
for (const m of index.matchAll(/export const (Icon\w+) = (?:MIcons\.(\w+)|withDsStroke\((L_\w+),)/g)) {
  const [, name, dsName, lName] = m;
  if (dsName) {
    if (!dsNodes[dsName]) throw new Error(`${name}: MIcons.${dsName} missing`);
    icons[name] = { source: `ds:${dsName}`, nodes: dsNodes[dsName] };
  } else {
    icons[name] = { source: `lucide:${lucideImports[lName]}`, nodes: lucideNodes(lucideImports[lName]) };
  }
}

// ── geometry → absolute path data ──
const num = (k, a) => Number(a[k] ?? 0);
function toSegments([tag, a]) {
  switch (tag) {
    case 'path': return normalize(a.d);
    case 'circle': return ellipse(num('cx', a), num('cy', a), num('r', a), num('r', a));
    case 'ellipse': return ellipse(num('cx', a), num('cy', a), num('rx', a), num('ry', a));
    case 'rect': { const rx = a.rx ?? a.ry ?? 0, ry = a.ry ?? a.rx ?? 0; return rrect(num('x', a), num('y', a), num('width', a), num('height', a), Number(rx), Number(ry)); }
    case 'line': return [['M', num('x1', a), num('y1', a)], ['L', num('x2', a), num('y2', a)]];
    case 'polyline': case 'polygon': {
      const pts = String(a.points).trim().split(/[\s,]+/).map(Number);
      const segs = [];
      for (let i = 0; i < pts.length; i += 2) segs.push([i ? 'L' : 'M', pts[i], pts[i + 1]]);
      if (tag === 'polygon') segs.push(['Z']);
      return segs;
    }
    default: throw new Error(`unsupported element ${tag}`);
  }
}
for (const [name, file] of Object.entries(DESKTOP_LUCIDE)) icons[name] = { source: `lucide:${file}`, nodes: lucideNodes(file) };
const result = { $source: 'cipherline-mobile src/design/icons (DS set + lucide-react-native, ISC)', viewBox: 24, strokeWidth: 2.2, icons: {} };
for (const [name, { source, nodes }] of Object.entries(icons)) {
  result.icons[name] = {
    source,
    paths: nodes.map((node) => ({
      d: toSegments(node).map(([c, ...v]) => c + v.map(f).join(' ')).join(''),
      fill: node[1].fill === 'currentColor',
      stroke: node[1].stroke !== 'none',
    })),
  };
}
writeFileSync(out, JSON.stringify(result, null, 1) + '\n');
console.log(`wrote ${Object.keys(result.icons).length} icons to ${out}`);

// `--compare out.svg`: every icon drawn twice — the ORIGINAL elements (left, as the RN app
// renders them) and the normalised paths (right, in the lume colour on top of a faint copy of
// the original) — so a conversion bug is visible at a glance.
const cmpIdx = process.argv.indexOf('--compare');
if (cmpIdx > 0) {
  const names = Object.keys(icons);
  const cols = 8, cell = 64;
  const rows = Math.ceil(names.length / cols);
  const attr = (a) => Object.entries(a).filter(([k]) => k !== 'key' && k !== 'fill' && k !== 'stroke').map(([k, v]) => `${k}="${v}"`).join(' ');
  let svg = `<svg xmlns="http://www.w3.org/2000/svg" width="${cols * cell * 2}" height="${rows * cell}" style="background:#0B0F1E">`;
  names.forEach((name, i) => {
    const x = (i % cols) * cell * 2, y = Math.floor(i / cols) * cell;
    const g = (tx, body) => `<g transform="translate(${tx + 8},${y + 8}) scale(2)" fill="none" stroke-linecap="round" stroke-linejoin="round" stroke-width="2.2">${body}</g>`;
    const orig = icons[name].nodes.map(([t, a]) => `<${t} ${attr(a)} stroke="#F4F7FF" ${a.fill === 'currentColor' ? 'fill="#F4F7FF"' : ''}/>`).join('');
    const norm = result.icons[name].paths.map((p) => `<path d="${p.d}" stroke="#25E0C8" ${p.fill ? 'fill="#25E0C8"' : ''}/>`).join('');
    svg += g(x, orig) + g(x + cell, orig.replaceAll('#F4F7FF', '#2A3558') + norm);
  });
  writeFileSync(process.argv[cmpIdx + 1], svg + '</svg>');
}
