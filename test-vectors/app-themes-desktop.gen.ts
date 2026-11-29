// Fixture generator: runs DESKTOP's own theme code (origin/staging >= 7a3af7486 "custom themes use your colours
// exactly as picked": no readability guard, so no adjustments / auditTheme; copied verbatim into ./src)
// and writes the outputs the Rust core must reproduce byte for byte.
import { THEMES, THEME_IDS, PALETTE_TOKENS, ALPHA_TOKENS, EFFECT_TOKENS } from './src/theme/themes';
import {
    normalizeCustomTheme, deriveCustomTheme, encodeShareCode, decodeShareCode, parseThemeImport,
    nudgeToContrast, customThemeFromBase, customThemeFromTheme, themeFileJson, customBootPayload, cleanThemeName, parseThemeColor,
    type CustomThemeDef, type Theme,
} from './src/theme/customTheme';
import { contrastRatio } from './src/theme/contrast';
import {
    parseThemeLink, themeCodeFromDeepLink, labelThemeLinks, buildThemeLink, themeShareMessage, sameThemeLook, isThemeLinkUrl, themeCodeFromLink,
} from './src/theme/themeLink';
import { CUSTOM_THEME_PRESETS } from './src/theme/customPresets';
import {
    parseThemesPayload, mergeThemeStates, buildThemesPayload, parseThemeLibrary, serializeThemeLibrary, parseThemeMeta,
    serializeThemeMeta, buildLocalThemeState, stampThemeEdit, restampAllThemes, type ThemeSyncState,
} from './src/utils/customThemeSync';
import { writeFileSync } from 'node:fs';

function rng(seed: number) {
    let a = seed >>> 0;
    return () => {
        a = (a + 0x6d2b79f5) >>> 0;
        let t = a;
        t = Math.imul(t ^ (t >>> 15), t | 1);
        t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
        return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
    };
}
const randHex = (r: () => number) => '#' + Math.floor(r() * 0x1000000).toString(16).padStart(6, '0');

const themeOut = (t: Theme) => ({
    id: t.id, customId: t.customId ?? null, name: t.name, scheme: t.scheme, contrast: t.contrast ?? null,
    palette: Object.fromEntries(PALETTE_TOKENS.map((k) => [k, t.palette[k]])),
    alpha: Object.fromEntries(ALPHA_TOKENS.map((k) => [k, t.alpha[k]])),
    effects: Object.fromEntries(EFFECT_TOKENS.map((k) => [k, t.effects[k]])),
    extra: t.extra ?? {}, boot: t.boot, nameMinContrast: t.nameMinContrast,
});
const normOut = (input: unknown) => {
    const r = normalizeCustomTheme(input);
    if (!r.ok) return { input, ok: false, error: r.error };
    return { input, ok: true, def: r.def, theme: themeOut(deriveCustomTheme(r.def, 'fx')) };
};

const out: Record<string, unknown> = {};
out.builtins = THEME_IDS.map((id) => themeOut(THEMES[id]));
out.seeds = {
    dark: customThemeFromBase('dark'), light: customThemeFromBase('light'),
    fromThemes: THEME_IDS.map((id) => customThemeFromTheme(THEMES[id])),
};
out.presets = CUSTOM_THEME_PRESETS.map((p) => ({ key: p.key, blurb: p.blurb, def: p.def, norm: normOut(p.def), code: encodeShareCode(p.def), link: buildThemeLink(p.def), file: themeFileJson(p.def) }));

const base = customThemeFromBase('dark');
const lbase = customThemeFromBase('light');
const big = 'x'.repeat(3000);
const corpus: unknown[] = [
    null, 1, 'str', [], [base], {}, { v: 2, base: 'dark' }, { v: 1 }, { v: 1, base: 'blue' }, { v: '1', base: 'dark' },
    { v: 1, base: 'dark' }, { v: 1, base: 'light' }, { v: 1, base: 'dark', kind: 'cipherline-theme' }, { v: 1, base: 'dark', kind: 'other' },
    { ...base, name: 42 }, { ...base, name: '' }, { ...base, name: '   ' }, { ...base, name: '‮evil​ name\u0000\n\ttab' },
    { ...base, name: 'A'.repeat(60) }, { ...base, name: '😀'.repeat(45) }, { ...base, name: 'é café' }, { ...base, name: big },
    { ...base, colors: null }, { ...base, colors: [] }, { ...base, colors: 'red' }, { ...base, colors: {} },
    { ...base, colors: { ...base.colors, bg: 'url(https://evil.example/x.png)' } },
    { ...base, colors: { ...base.colors, accent: 'var(--x)' } },
    { ...base, colors: { ...base.colors, accent: 'theme(accent)' } },
    { ...base, colors: { ...base.colors, accent: 'red' } },
    { ...base, colors: { ...base.colors, accent: '#abc' } },
    { ...base, colors: { ...base.colors, accent: '#AABBCC80' } },
    { ...base, colors: { ...base.colors, accent: 'rgb(255, 0, 0)' } },
    { ...base, colors: { ...base.colors, accent: 'rgb(255 128 0 / 50%)' } },
    { ...base, colors: { ...base.colors, accent: 'hsl(200deg 60% 50%)' } },
    { ...base, colors: { ...base.colors, accent: 'hsla(10, 80%, 60%, 0.3)' } },
    { ...base, colors: { ...base.colors, accent: 12345 } },
    { ...base, colors: { ...base.colors, accent: '  #25E0C8  ' } },
    { ...base, colors: { ...base.colors, accent: 'linear-gradient(red, blue)' } },
    { ...base, colors: { ...base.colors, extra: '#ffffff' } },
    { ...base, glow: 'yes' }, { ...base, glow: false }, { ...lbase, glow: true }, { v: 1, base: 'light', glow: 1 },
    { ...base, colors: { ...base.colors, bg: '#ffffff', panel: '#ffffff', surface: '#ffffff' } },
    { ...lbase, colors: { ...lbase.colors, bg: '#000000', panel: '#000000', surface: '#000000' } },
    { ...base, colors: { ...base.colors, text: '#0b0f1e', muted: '#0b0f1e', onAccent: '#25e0c8' } },
    { ...lbase, colors: { ...lbase.colors, text: '#ffffff', muted: '#fff8ee' } },
    { ...base, colors: { ...base.colors, accent: '#777777', onAccent: '#777777' } },
    { ...base, colors: { ...base.colors, accent: '#000000', danger: '#000000', border: '#000000' } },
    { ...lbase, colors: { ...lbase.colors, accent: '#ffffff', danger: '#ffffff', border: '#ffffff' } },
    { ...base, extraField: { deep: [1, 2, 3] } },
    { ...base, __proto__: { polluted: true } },
    JSON.parse('{"v":1,"base":"dark","colors":{"__proto__":{"bg":"#ff0000"}}}'),
];
out.normalize = corpus.map(normOut);

const fuzz: unknown[] = [];
for (const b of ['dark', 'light'] as const) {
    const r = rng(b === 'dark' ? 7 : 11);
    for (let i = 0; i < 60; i++) {
        const d = customThemeFromBase(b);
        for (const k of Object.keys(d.colors) as (keyof CustomThemeDef['colors'])[]) d.colors[k] = randHex(r);
        d.glow = r() < 0.5;
        d.name = `Fuzz ${b} ${i}`;
        fuzz.push(normOut(d));
    }
}
out.fuzz = fuzz;

out.nudge = [
    ['#25e0c8', ['#ffffff'], 4.5], ['#777777', ['#000000', '#ffffff'], 4.5], ['#ff0000', ['#0b0f1e'], 7], ['#123456', ['#0b0f1e', '#131a30'], 4.5],
    ['#25e0c8', ['#25e0c8'], 4.5], ['#ffc94d', ['#fff8ee', '#ffffff'], 4.5], ['#0e8f7c', ['#ffffff'], 3],
].map(([hex, bgs, min]) => ({ hex, bgs, min, out: nudgeToContrast(hex as string, bgs as string[], min as number) }));
out.contrast = [['#ffffff', '#000000'], ['#25e0c8', '#0b0f1e'], ['#8591b5', '#243056'], ['#0a6b60', '#ffffff']].map(([a, b]) => ({ a, b, ratio: contrastRatio(a, b) }));
out.colors = ['#ABC', '#aabbccdd', 'rgb(1,2,3)', 'rgba(1,2,3,.5)', 'hsl(120, 100%, 25%)', 'hsl(0.5turn 50% 50%)', 'red', 'theme(lume)', 'url(x)', '', ' #fff', '#ggg', 'RGB(10%, 20%, 30%)', 'hsl(-30 50% 50%)', 'rgb(300, -5, 1e2)']
    .map((c) => ({ in: c, out: parseThemeColor(c) }));
out.names = ['  a  b  ', '‮​x', '😀'.repeat(41), 'x'.repeat(41), '', 7, '\u0000', 'Ｆｕｌｌ', 'é'].map((n) => ({ in: n, out: cleanThemeName(n) }));

// Share codes / import / links.
const good = encodeShareCode(CUSTOM_THEME_PRESETS[2].def);
const codes: unknown[] = [
    good, ` ${good} `, good.slice(0, 40), 'clth1.', 'clth1.!!!!', 'clth2.' + good.slice(6), 'clth1.' + Buffer.from('not json').toString('base64url'),
    'clth1.' + Buffer.from('[1,2]').toString('base64url'), 'clth1.' + Buffer.from([0xff, 0xfe, 0x7b]).toString('base64url'),
    'clth1.' + 'A'.repeat(5000), 'clth1.' + Buffer.from(JSON.stringify({ ...base, name: 'Pad', colors: { ...base.colors } })).toString('base64'),
    'clth1.' + Buffer.from(JSON.stringify({ v: 1, base: 'light', name: 'Only base' })).toString('base64url'), 42, null,
    encodeShareCode({ ...base, name: '😀'.repeat(40) }),
];
out.codes = codes.map((c) => { const r = decodeShareCode(c); return { in: c, ok: r.ok, error: r.ok ? null : r.error, def: r.ok ? r.def : null }; });
const imports: unknown[] = [good, themeFileJson(CUSTOM_THEME_PRESETS[4].def), '  ' + themeFileJson(CUSTOM_THEME_PRESETS[3].def), '{bad json', 'hello', '[1]', '{' + ' '.repeat(5000) + '}', JSON.stringify({ ...base, kind: 'nope' }), 7];
out.imports = imports.map((c) => { const r = parseThemeImport(c); return { in: c, ok: r.ok, error: r.ok ? null : r.error, def: r.ok ? r.def : null }; });

const link = buildThemeLink(CUSTOM_THEME_PRESETS[2].def);
const linkCode = link.split('#')[1];
const links: unknown[] = [
    link, link.replace('https://', 'http://'), link.replace('cipherline.chat', 'CIPHERLINE.CHAT'), link.replace('/theme#', '/theme/#'),
    link.replace('cipherline.chat', 'www.cipherline.chat'), link.replace('cipherline.chat', 'cipherline.chat.evil.com'), 'https://cipherline.chat/theme',
    'https://cipherline.chat/theme#', 'https://cipherline.chat/theme#garbage', link.slice(0, 60), 'https://cipherline.chat/theme#' + encodeURIComponent(linkCode).replace(/\./g, '%2E'),
    'https://cipherline.chat/theme#%E0%A4%A', 'https://cipherline.chat/theme#clth1.' + 'A'.repeat(1100), 'https://cipherline.chat/theme?x=1#' + linkCode,
    'https://cipherline.chat/themes#' + linkCode, 'https://evil.example/theme#' + linkCode, 'cipherline://theme#' + linkCode, 7,
    'https://cipherline.chat/theme#' + linkCode + '&x', 'https://cipherline.chat/theme#  ' + linkCode,
];
out.links = links.map((u) => {
    const p = parseThemeLink(u);
    return { in: u, isLink: isThemeLinkUrl(u), code: themeCodeFromLink(u), kind: p.kind, def: p.kind === 'ok' ? p.result.def : null };
});
out.deepLinks = ['cipherline://theme#' + linkCode, 'CIPHERLINE://THEME/#' + linkCode, 'cipherline://theme#bad', 'cipherline://invite#' + linkCode, 'cipherline://theme#' + 'A'.repeat(2000)]
    .map((u) => ({ in: u, code: themeCodeFromDeepLink(u) }));
out.labels = [
    `look ${link} nice`, `${link}\n${buildThemeLink(CUSTOM_THEME_PRESETS[3].def)}`, 'https://cipherline.chat/theme#clth1.AAAA', 'no link here', `HTTPS://CIPHERLINE.CHAT/THEME#${linkCode}`,
].map((t) => ({ in: t, out: labelThemeLinks(t) }));
out.shareMessages = [['', link], ['  Try this  ', link]].map(([note]) => ({ note, out: themeShareMessage(CUSTOM_THEME_PRESETS[2].def, note) }));
out.sameLook = [
    [CUSTOM_THEME_PRESETS[2].def, { ...CUSTOM_THEME_PRESETS[2].def, name: 'Other' }],
    [CUSTOM_THEME_PRESETS[2].def, { ...CUSTOM_THEME_PRESETS[2].def, glow: false }],
    [CUSTOM_THEME_PRESETS[2].def, { ...CUSTOM_THEME_PRESETS[2].def, colors: { ...CUSTOM_THEME_PRESETS[2].def.colors, bg: '#06141F' } }],
].map(([a, b]) => ({ a, b, same: sameThemeLook(a, b) }));
out.boot = customBootPayload('abc-1', CUSTOM_THEME_PRESETS[2].def);

// Sync.
const NOW = 1_800_000_000_000;
const it = (id: string, name: string, created: number, at: number, d: CustomThemeDef = CUSTOM_THEME_PRESETS[2].def) => ({ id, def: { ...d, name }, created, at });
const A: ThemeSyncState = { items: [it('a', 'Alpha', 10, 100), it('b', 'Beta', 20, 200)], tombstones: { c: 300 } };
const B: ThemeSyncState = { items: [it('a', 'Alpha edited', 10, 150), it('c', 'Gamma', 30, 250, CUSTOM_THEME_PRESETS[4].def), it('d', 'Delta', 40, 400)], tombstones: { b: 250, old: NOW - 31 * 86400000 } };
const T1: ThemeSyncState = { items: [it('x', 'Same', 1, 500)], tombstones: {} };
const T2: ThemeSyncState = { items: [it('x', 'Also same', 1, 500, CUSTOM_THEME_PRESETS[3].def)], tombstones: {} };
const T3: ThemeSyncState = { items: [], tombstones: { x: 500 } };
out.merge = [[A, B], [B, A], [T1, T2], [T2, T1], [T1, T3], [T3, T1], [A, A]].map(([a, b]) => ({ a, b, out: mergeThemeStates(a, b, NOW) }));
const many: ThemeSyncState = { items: Array.from({ length: 30 }, (_, i) => it(`m${i}`, `M${i}`, i, 100 + i)), tombstones: {} };
out.mergeCap = mergeThemeStates(many, { items: [], tombstones: {} }, NOW);
const payloads = [
    JSON.stringify(buildThemesPayload(B, NOW)),
    JSON.stringify({ v: 1, writtenAt: 1, items: [{ id: 'ok', theme: CUSTOM_THEME_PRESETS[5].def, created: 1, at: 2 }, { id: 'bad id!', theme: CUSTOM_THEME_PRESETS[5].def, created: 1, at: 2 }, { id: 'bad', theme: { v: 1, base: 'x' }, created: 1, at: 2 }, { id: 'future', theme: CUSTOM_THEME_PRESETS[5].def, created: 1, at: NOW + 2 * 86400000 }, { id: 'ok', theme: CUSTOM_THEME_PRESETS[4].def, created: 1, at: 3 }, { id: 'tomb', theme: CUSTOM_THEME_PRESETS[4].def, created: 1, at: 5 }], tombstones: { tomb: 6, ok: 1, 'bad id!': 3, neg: -1 } }),
    JSON.stringify({ v: 2, items: [] }), '[]', 'nope', JSON.stringify({ v: 1 }), JSON.stringify({ v: 1, items: [], tombstones: [] }), 'x'.repeat(140000),
];
out.payloads = payloads.map((p) => { try { return { in: p.length > 1000 && !p.startsWith('{') ? `x*${p.length}` : p, ok: true, state: parseThemesPayload(p, NOW) }; } catch (e) { return { in: p.length > 1000 && !p.startsWith('{') ? `x*${p.length}` : p, ok: false, error: String((e as Error).message) }; } });
out.buildPayload = JSON.stringify(buildThemesPayload(A, NOW));
const lib = [{ id: 'l1', ...CUSTOM_THEME_PRESETS[2].def }, { id: 'l2', ...CUSTOM_THEME_PRESETS[4].def }];
const libRaw = serializeThemeLibrary(lib);
out.library = {
    serialized: libRaw,
    parsed: parseThemeLibrary(libRaw),
    hostile: parseThemeLibrary(JSON.stringify({ v: 1, items: [{ id: 'l1', ...CUSTOM_THEME_PRESETS[2].def }, { id: 'l1', ...CUSTOM_THEME_PRESETS[3].def }, { id: '../x', ...CUSTOM_THEME_PRESETS[3].def }, { id: 'l3', v: 1, base: 'dark', colors: { bg: 'url(x)' } }, 'str', null] })),
};
const meta0 = parseThemeMeta(JSON.stringify({ v: 1, stamps: { l1: { created: 5, at: 9 }, bad: { created: 'x', at: 1 } }, tombstones: { gone: 7, l2: 1 } }), NOW);
out.meta = {
    parsed: meta0, serialized: serializeThemeMeta(meta0), local: buildLocalThemeState(lib, meta0),
    stampCreate: stampThemeEdit(meta0, 'create', 'l9', NOW), stampEditBehind: stampThemeEdit({ stamps: { l1: { created: 5, at: NOW + 10 } }, tombstones: {} }, 'edit', 'l1', NOW),
    stampRemove: stampThemeEdit(meta0, 'remove', 'l1', NOW), restamp: restampAllThemes(buildLocalThemeState(lib, meta0), NOW),
};

writeFileSync(process.argv[2], JSON.stringify(out) + '\n');
console.log('fixtures written', Object.keys(out).join(','));
