#!/usr/bin/env node
// design/tokens.json  →  android/.../design/ClTokens.kt  +  ios/Cipherline/DesignSystem/ClTokens.swift
// and the brand fonts into both apps. Never hand-edit the outputs: change the RN source,
// re-run extract-tokens.mts, then this.
//
//   node design/tools/generate.mjs
import { readFileSync, writeFileSync, mkdirSync, copyFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const T = JSON.parse(readFileSync(path.join(root, 'design/tokens.json'), 'utf8'));
const KT = path.join(root, 'android/app/src/main/java/chat/cipherline/nativeapp/design/ClTokens.kt');
const SW = path.join(root, 'ios/Cipherline/DesignSystem/ClTokens.swift');

// ── fonts ──
// RN name → (file, Android resource, iOS PostScript name, family, weight)
const FONTS = {
  Fredoka_500Medium: ['fredoka_medium', 'Fredoka-Medium', 'fredoka', 500],
  Fredoka_600SemiBold: ['fredoka_semibold', 'Fredoka-SemiBold', 'fredoka', 600],
  Nunito_400Regular: ['nunito_regular', 'Nunito-Regular', 'nunito', 400],
  Nunito_600SemiBold: ['nunito_semibold', 'Nunito-SemiBold', 'nunito', 600],
  Nunito_700Bold: ['nunito_bold', 'Nunito-Bold', 'nunito', 700],
  Nunito_800ExtraBold: ['nunito_extrabold', 'Nunito-ExtraBold', 'nunito', 800],
  JetBrainsMono_400Regular: ['jetbrainsmono_regular', 'JetBrainsMono-Regular', 'mono', 400],
  JetBrainsMono_600SemiBold: ['jetbrainsmono_semibold', 'JetBrainsMono-SemiBold', 'mono', 600],
};
const fontRes = path.join(root, 'android/app/src/main/res/font');
const fontIos = path.join(root, 'ios/Cipherline/Fonts');
mkdirSync(fontRes, { recursive: true });
mkdirSync(fontIos, { recursive: true });
for (const [rn, [res]] of Object.entries(FONTS)) {
  copyFileSync(path.join(root, 'design/fonts', `${rn}.ttf`), path.join(fontRes, `${res}.ttf`));
  copyFileSync(path.join(root, 'design/fonts', `${rn}.ttf`), path.join(fontIos, `${rn}.ttf`));
}

// ── values ──
function parseColor(s) {
  if (typeof s !== 'string') return null;
  let m = /^#([0-9a-f]{6})([0-9a-f]{2})?$/i.exec(s);
  if (m) return { r: parseInt(m[1].slice(0, 2), 16), g: parseInt(m[1].slice(2, 4), 16), b: parseInt(m[1].slice(4, 6), 16), a: m[2] ? parseInt(m[2], 16) / 255 : 1 };
  m = /^rgba?\(\s*(\d+)\s*,\s*(\d+)\s*,\s*(\d+)\s*(?:,\s*([0-9.]+))?\s*\)$/i.exec(s);
  if (m) return { r: +m[1], g: +m[2], b: +m[3], a: m[4] === undefined ? 1 : +m[4] };
  if (s === 'transparent') return { r: 0, g: 0, b: 0, a: 0 };
  return null;
}
const hex2 = (n) => n.toString(16).padStart(2, '0').toUpperCase();
const ktColor = (c) => `Color(0x${hex2(Math.round(c.a * 255))}${hex2(c.r)}${hex2(c.g)}${hex2(c.b)})`;
const swColor = (c) => `Color(.sRGB, red: ${(c.r / 255).toFixed(4)}, green: ${(c.g / 255).toFixed(4)}, blue: ${(c.b / 255).toFixed(4)}, opacity: ${+c.a.toFixed(4)})`;
const num = (n) => (Number.isInteger(n) ? `${n}` : `${n}`);
const SWIFT_RESERVED = new Set(['default', 'in', 'is', 'as', 'case', 'repeat', 'return', 'self', 'Type', 'Protocol']);
const ident = (k) => (/^\d/.test(k) ? `n${k}` : k);
const swId = (k) => (SWIFT_RESERVED.has(k) ? `\`${k}\`` : k);

/** Emit a nested object of colours/numbers. Strings that are not colours are skipped. */
/**
 * Kotlin only (app themes, docs/specs/app-themes.md): colour groups that follow the active theme. Their tokens are
 * emitted as getters on the theme's palette (`ClTheme.tokens`), so every screen follows a theme switch without being
 * touched; `ClDark` keeps the static Dark values (dark islands: call stage, profile cards, celebrations).
 */
const KT_DYNAMIC = new Set(['Colors', 'Semantic', 'Washes', 'Glow', 'Glass', 'Status', 'SeaGlass']);
/** Every dynamic colour leaf: [flat field name, Kotlin colour literal]. */
const ktDynamicLeaves = [];
/** Swift twin (iOS app themes): every dynamic colour leaf: [flat field name, Swift colour literal]. */
const swDynamicLeaves = [];

function emit(lang, name, obj, indent, dyn = null, island = false) {
  const pad = ' '.repeat(indent);
  const lines = [];
  lines.push(lang === 'kt' ? `${pad}object ${name} {` : `${pad}enum ${name} {`);
  for (const [k, v] of Object.entries(obj)) {
    const id = ident(k);
    if (v && typeof v === 'object' && !Array.isArray(v)) {
      lines.push(...emit(lang, id[0].toUpperCase() + id.slice(1), v, indent + 4, dyn === null ? null : dyn + id[0].toUpperCase() + id.slice(1), island));
      continue;
    }
    if (Array.isArray(v)) {
      const cs = v.map(parseColor);
      if (cs.every(Boolean)) {
        lines.push(lang === 'kt' ? `${pad}    val ${id} = listOf(${cs.map(ktColor).join(', ')})` : `${pad}    static let ${id}: [Color] = [${cs.map(swColor).join(', ')}]`);
      } else if (v.every((x) => typeof x === 'number')) {
        lines.push(lang === 'kt' ? `${pad}    val ${id} = floatArrayOf(${v.map((x) => `${x}f`).join(', ')})` : `${pad}    static let ${id}: [CGFloat] = [${v.join(', ')}]`);
      }
      continue;
    }
    if (typeof v === 'number') {
      lines.push(lang === 'kt' ? `${pad}    const val ${id}: Float = ${num(v)}f` : `${pad}    static let ${swId(id)}: CGFloat = ${num(v)}`);
      continue;
    }
    const c = parseColor(v);
    if (c && lang === 'kt' && dyn !== null) {
      const flat = dyn + id[0].toUpperCase() + id.slice(1);
      if (!island) ktDynamicLeaves.push([flat, ktColor(c)]);
      lines.push(`${pad}    val ${id}: Color get() = ClTheme.${island ? 'island.tokens' : 'tokens'}.${flat}`);
    } else if (c && lang === 'sw' && dyn !== null) {
      const flat = dyn + id[0].toUpperCase() + id.slice(1);
      if (!island) swDynamicLeaves.push([flat, swColor(c)]);
      lines.push(`${pad}    static var ${swId(id)}: Color { ClTheme.${island ? 'island' : 'palette'}.tokens.${flat} }`);
    } else if (c) lines.push(lang === 'kt' ? `${pad}    val ${id} = ${ktColor(c)}` : `${pad}    static let ${swId(id)} = ${swColor(c)}`);
  }
  lines.push(`${pad}}`);
  return lines;
}

const GROUPS = [
  ['Colors', T.colors], ['Semantic', T.semantic], ['Washes', T.washes], ['Glow', T.glow], ['Glass', T.glass],
  ['Status', T.statusColors], ['OkButton', T.okButton], ['SeaGlass', T.seaGlass], ['Radii', T.radii],
  ['Spacing', T.spacing], ['Borders', T.borders], ['AvatarSizes', T.avatarSizes], ['Controls', T.controls],
  ['Geometry', T.geometry], ['ButtonPadding', T.buttonPadding], ['Elevation', T.elevation],
  ['Durations', T.motion.durations], ['Timings', T.motion.timings], ['Easings', T.motion.easings],
  ['Springs', T.motion.springs],
];

const header = (c) => `${c} GENERATED by design/tools/generate.mjs from design/tokens.json — do not edit.\n${c} Source: ${T.$source}\n`;

// ── Kotlin ──
{
  const out = [header('//'), 'package chat.cipherline.nativeapp.design', '',
    'import androidx.compose.ui.graphics.Color', 'import androidx.compose.ui.text.TextStyle',
    'import androidx.compose.ui.text.font.Font', 'import androidx.compose.ui.text.font.FontFamily',
    'import androidx.compose.ui.text.font.FontWeight', 'import androidx.compose.ui.unit.sp',
    'import chat.cipherline.nativeapp.R', '', '@Suppress("unused", "MemberVisibilityCanBePrivate")', 'object Cl {'];
  for (const [n, o] of GROUPS) out.push(...emit('kt', n, o, 4, KT_DYNAMIC.has(n) ? n[0].toLowerCase() + n.slice(1) : null));
  out.push(`    val avatarPalette = listOf(${T.avatarPalette.map((c) => ktColor(parseColor(c))).join(', ')})`);
  const fams = {};
  for (const [, [res, , fam, w]] of Object.entries(FONTS)) (fams[fam] ??= []).push(`Font(R.font.${res}, FontWeight(${w}))`);
  out.push('    object Fonts {');
  for (const [fam, fs] of Object.entries(fams)) out.push(`        val ${fam} = FontFamily(${fs.join(', ')})`);
  out.push('    }');
  out.push('    /** Text roles — RN `typography.roles`, one for one. */', '    object Roles {');
  for (const [role, s] of Object.entries(T.type)) {
    const [, , fam, w] = FONTS[s.fontFamily];
    const ls = s.letterSpacing ? `, letterSpacing = ${s.letterSpacing}.sp` : '';
    out.push(`        val ${role} = TextStyle(fontFamily = Fonts.${fam}, fontWeight = FontWeight(${w}), fontSize = ${s.fontSize}.sp, lineHeight = ${s.lineHeight}.sp${ls})`);
  }
  out.push('    }', '}', '');
  // The theme-following colours as one value (ClTheme swaps it), and Dark's.
  out.push('/** Every theme-following design token (the `Cl.Colors` … `Cl.SeaGlass` getters read these). */');
  out.push('@androidx.compose.runtime.Immutable', 'class ClTokenColors(');
  for (const [f] of ktDynamicLeaves) out.push(`    val ${f}: Color,`);
  out.push(')', '', '/** The design tokens as generated (the Dark theme). */', 'val ClTokenColorsDark = ClTokenColors(');
  for (const [f, c] of ktDynamicLeaves) out.push(`    ${f} = ${c},`);
  out.push(')', '');
  // Dark islands: the same token tree with static Dark values (`import …design.ClDark as Cl`).
  // call-popups-dark: the colour groups read the ISLAND palette (`ClTheme.island`: Dark, or High contrast dark while a
  // high-contrast theme is active); everything else keeps the static values.
  out.push('/** The dark-island tokens, same shape as [Cl]: dark islands import `ClDark as Cl`. Colours = [ClTheme.island] (Dark, or HC dark under a high-contrast theme). */', '@Suppress("unused", "MemberVisibilityCanBePrivate")', 'object ClDark {');
  for (const [n, o] of GROUPS) out.push(...emit('kt', n, o, 4, KT_DYNAMIC.has(n) ? n[0].toLowerCase() + n.slice(1) : null, true));
  out.push(`    val avatarPalette = Cl.avatarPalette`, '    val Fonts = Cl.Fonts', '    val Roles = Cl.Roles', '}', '');
  mkdirSync(path.dirname(KT), { recursive: true });
  writeFileSync(KT, out.join('\n'));
}

// ── Swift ──
{
  const out = [header('//'), 'import CoreText', 'import SwiftUI', '', 'enum Cl {'];
  for (const [n, o] of GROUPS) out.push(...emit('sw', n, o, 4, KT_DYNAMIC.has(n) ? n[0].toLowerCase() + n.slice(1) : null));
  out.push(`    static let avatarPalette: [Color] = [${T.avatarPalette.map((c) => swColor(parseColor(c))).join(', ')}]`);
  out.push('    /** Bundled font files; registered once at launch by `Cl.registerFonts()`. */');
  out.push(`    static let fontFiles = [${Object.keys(FONTS).map((f) => `"${f}"`).join(', ')}]`);
  out.push('    struct TypeRole {', '        let postScriptName: String', '        let size: CGFloat', '        let lineHeight: CGFloat', '        let tracking: CGFloat', '    }');
  out.push('    /** Text roles — RN `typography.roles`, one for one. */', '    enum Roles {');
  for (const [role, s] of Object.entries(T.type)) {
    out.push(`        static let ${role} = TypeRole(postScriptName: "${FONTS[s.fontFamily][1]}", size: ${s.fontSize}, lineHeight: ${s.lineHeight}, tracking: ${s.letterSpacing ?? 0})`);
  }
  out.push('    }', '}', '');
  // App themes (iOS): the theme-following colours as one value (ClTheme swaps it, docs/specs/app-themes.md), and Dark's.
  out.push('/// Every theme-following design token (the `Cl.Colors` … `Cl.SeaGlass` getters read these).', 'struct ClTokenColors {');
  for (const [f] of swDynamicLeaves) out.push(`    let ${f}: Color`);
  out.push('', '    /// The design tokens as generated (the Dark theme).', '    static let dark = ClTokenColors(');
  out.push(swDynamicLeaves.map(([f, c]) => `        ${f}: ${c}`).join(',\n'));
  out.push('    )', '', '    /// Built from a resolved role table (ClThemeMap); a role it lacks keeps Dark\'s value.', '    init(roles: (String) -> Color?) {');
  for (const [f] of swDynamicLeaves) out.push(`        ${f} = roles("${f}") ?? ClTokenColors.dark.${f}`);
  out.push('    }', '');
  out.push(`    init(${swDynamicLeaves.map(([f]) => `${f}: Color`).join(', ')}) {`);
  for (const [f] of swDynamicLeaves) out.push(`        self.${f} = ${f}`);
  out.push('    }', '}', '');
  // Dark islands: the colour groups with static Dark values (call stage, profile cards, celebrations write `ClDark.Colors.x`).
  // call-popups-dark: the colour groups read the ISLAND palette (`ClTheme.island`: Dark, or HC dark under a high-contrast theme).
  out.push('/// The dark-island colour tokens, same shape as `Cl`\'s colour groups: dark islands read `ClDark.Colors.x` (= `ClTheme.island`: Dark, or High contrast dark while a high-contrast theme is active).', 'enum ClDark {');
  for (const [n, o] of GROUPS) if (KT_DYNAMIC.has(n) || n === 'OkButton') out.push(...emit('sw', n, o, 4, KT_DYNAMIC.has(n) ? n[0].toLowerCase() + n.slice(1) : null, true));
  out.push('}', '');
  mkdirSync(path.dirname(SW), { recursive: true });
  writeFileSync(SW, out.join('\n'));
  // The flat role names, for ClThemeMap's logic tests (CipherlineLogicTests cannot link the app's token file).
  const keys = [header('//'), '/// Every theme-following token role ClThemeMap must produce (generated with ClTokens.swift).', 'let clThemeTokenKeys: [String] = ['];
  for (const [f] of swDynamicLeaves) keys.push(`    "${f}",`);
  keys.push(']', '');
  writeFileSync(path.join(path.dirname(SW), 'ClTokenKeys.swift'), keys.join('\n'));
}
// ── icons ──
{
  const I = JSON.parse(readFileSync(path.join(root, 'design/icons.json'), 'utf8'));
  const kName = (n) => (n.startsWith('Icon') ? n.slice(4) : n);
  const kt = [header('//'), 'package chat.cipherline.nativeapp.design', '', '@Suppress("unused")', 'object ClIcons {'];
  const sw = [header('//'), 'import Foundation', '', 'extension ClIcon {'];
  for (const [name, v] of Object.entries(I.icons)) {
    const paths = v.paths.map((p) => `ClIconPath("${p.d}", ${p.fill}, ${p.stroke})`).join(', ');
    kt.push(`    val ${kName(name)} = ClIconData(listOf(${paths}))`);
    const swPaths = v.paths.map((p) => `.init(d: "${p.d}", fill: ${p.fill}, stroke: ${p.stroke})`).join(', ');
    sw.push(`    static let ${kName(name)[0].toLowerCase() + kName(name).slice(1)} = ClIcon(paths: [${swPaths}])`);
  }
  kt.push('}', '');
  sw.push('}', '');
  writeFileSync(path.join(path.dirname(KT), 'ClIcons.kt'), kt.join('\n'));
  writeFileSync(path.join(path.dirname(SW), 'ClIcons.swift'), sw.join('\n'));
}
// ── nav pill glyphs + pages (design/nav-glyphs.json) ──
{
  const N = JSON.parse(readFileSync(path.join(root, 'design/nav-glyphs.json'), 'utf8'));
  const num = (n) => (Number.isInteger(n) ? `${n}` : `${n}`);
  const ktLayer = (l) => `NavGlyphLayer("${l.d}", ${l.style === 'fill'}, ${num(l.strokeWidth)}f, listOf(${l.cutouts.map((c) => `NavGlyphCut("${c.d}", ${num(c.strokeWidth)}f)`).join(', ')}), ${l.occluder ? `NavGlyphCut("${l.occluder.d}", ${num(l.occluder.strokeWidth)}f)` : 'null'})`;
  const swLayer = (l) => `.init(d: "${l.d}", fill: ${l.style === 'fill'}, strokeWidth: ${num(l.strokeWidth)}, cutouts: [${l.cutouts.map((c) => `.init(d: "${c.d}", strokeWidth: ${num(c.strokeWidth)})`).join(', ')}], occluder: ${l.occluder ? `.init(d: "${l.occluder.d}", strokeWidth: ${num(l.occluder.strokeWidth)})` : 'nil'})`;
  const kt = [header('//'), 'package chat.cipherline.nativeapp.design', '', '/** The nav pill\'s pages, in order, with their labels and glyphs. */', 'val NavPages: List<NavPage> = listOf('];
  const sw = [header('//'), 'import Foundation', '', '/// The nav pill\'s pages, in order, with their labels and glyphs.', 'let navPages: [NavPage] = ['];
  for (const id of N.pages) {
    const g = N.glyphs[id];
    kt.push(`    NavPage("${id}", "${N.labels[id]}", listOf(${g.layers.map(ktLayer).join(', ')})),`);
    sw.push(`    NavPage(id: "${id}", label: "${N.labels[id]}", layers: [${g.layers.map(swLayer).join(', ')}]),`);
  }
  kt.push(')', '', `const val NAV_DEFAULT_PAGE = "${N.defaultPage}"`, '');
  sw.push(']', '', `let navDefaultPage = "${N.defaultPage}"`, '');
  writeFileSync(path.join(path.dirname(KT), 'ClNavGlyphs.kt'), kt.join('\n'));
  writeFileSync(path.join(path.dirname(SW), 'ClNavGlyphs.swift'), sw.join('\n'));
}
console.log('generated', path.relative(root, KT), path.relative(root, SW), '+ icons + nav glyphs');
