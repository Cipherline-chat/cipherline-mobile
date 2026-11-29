// Extract the nav pill's four glyphs (mobile `src/shell/pill/navIconGeometry.ts`, owner-approved
// 2026-09-26) and the pages they label (`src/shell/pages.ts`) into design/nav-glyphs.json, as
// ABSOLUTE M/L/C/Q/Z path data.
//
//   cd <mobile checkout> && npx tsx <native>/design/tools/extract-nav-glyphs.mts <mobile> <out.json>
//
// A layer may carry CUTOUTS (stroked hole outlines removed from a filled body — the Keys brows)
// and an OCCLUDER (a front silhouette, filled AND stroked at `strokeWidth`, removed from a back
// layer — the gap between overlapping figures). Platforms draw each layer in its own offscreen
// layer and erase those with a clear blend, which equals the mobile app's Skia path ops.
import { writeFileSync } from 'node:fs';
import path from 'node:path';
import { pathToFileURL } from 'node:url';
// @ts-expect-error — plain ESM helper
import { normalize, segString } from './svgpath.mjs';

const [mobile, out] = process.argv.slice(2);
if (!mobile || !out) throw new Error('usage: extract-nav-glyphs.mts <mobile> <out.json>');
const geo = await import(pathToFileURL(path.join(mobile, 'src/shell/pill/navIconGeometry.ts')).href);
const pages = await import(pathToFileURL(path.join(mobile, 'src/shell/pages.ts')).href);
const abs = (d: string) => segString(normalize(d));

const glyphs: Record<string, unknown> = {};
for (const id of pages.SHELL_PAGES as string[]) {
  const name = geo.NAV_GLYPH[id];
  glyphs[id] = {
    glyph: name,
    layers: geo.GLYPHS[name].layers.map((l: any) => ({
      d: abs(l.d),
      style: l.style,
      strokeWidth: l.strokeWidth ?? 0,
      cutouts: (l.cutouts ?? []).map((c: any) => ({ d: abs(c.d), strokeWidth: c.strokeWidth })),
      occluder: l.occludedBy ? { d: abs(l.occludedBy.d), strokeWidth: l.occludedBy.strokeWidth } : null,
    })),
  };
}
const result = {
  $source: 'cipherline-mobile src/shell/pill/navIconGeometry.ts + src/shell/pages.ts',
  viewBox: 24,
  pages: pages.SHELL_PAGES,
  labels: pages.SHELL_PAGE_LABELS,
  defaultPage: pages.DEFAULT_PAGE,
  glyphs,
};
writeFileSync(out, JSON.stringify(result, null, 1) + '\n');
console.log(`wrote ${Object.keys(glyphs).length} nav glyphs to ${out}`);
