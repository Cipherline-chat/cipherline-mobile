// Generates test-vectors/link-embeds-media.json from the DESKTOP sources (monorepo origin/main 3a14dad1a, which carries
// embeds-media-everywhere 037da2e54) so the Rust port of media-by-content + media copies is checked against the real code.
// Run from a dir holding the desktop files flattened with `.ts` import paths (link-embeds.ts, sameSite.ts, media-sniff.ts,
// page-media.ts, clip-page.ts, parse-page.ts, youtube-oembed.ts, clip-links.ts):
//   node --experimental-strip-types link-embeds-media.gen.mjs <core/cl-unfurl/fixtures> <out.json>
import * as L from './link-embeds.ts';
import * as S from './media-sniff.ts';
import * as PM from './page-media.ts';
import * as SS from './sameSite.ts';
import fs from 'node:fs';
import path from 'node:path';

const fx = process.argv[2];
const outPath = process.argv[3];
const KEY = 'A'.repeat(43) + '=';
const NONCE = 'B'.repeat(16);
const ID = '0B3C7A9E-1f2d-4c5b-8a6e-9d0f1e2a3b4c';
const file = (n) => ({ attachment_id: ID, file_key_b64: KEY, file_nonce_b64: NONCE, byte_size: n });
const out = {};

// ── the contract: animated + media.file ──
const singles = [
  { url: 'https://cdn.discordapp.com/a.gif?ex=1&hm=2', kind: 'image', site: 'cdn.discordapp.com', media: { url: 'https://cdn.discordapp.com/a.gif?ex=1&hm=2', mime: 'image/gif', width: 128, height: 128, animated: true, file: file(95920) } },
  { url: 'https://cdn.discordapp.com/a.png', kind: 'image', media: { url: 'https://cdn.discordapp.com/a.png', mime: 'image/png', animated: true, file: file(8 * 1024 * 1024) } },
  { url: 'https://cdn.discordapp.com/a.png', kind: 'image', media: { url: 'https://cdn.discordapp.com/a.png', mime: 'image/png', file: file(8 * 1024 * 1024 + 1) } },
  { url: 'https://cdn.discordapp.com/a.mp4', kind: 'video', media: { url: 'https://cdn.discordapp.com/a.mp4', mime: 'video/mp4', animated: true, loop: true, no_audio: true, duration_s: 2, file: file(25 * 1024 * 1024) } },
  { url: 'https://cdn.discordapp.com/a.mp4', kind: 'video', media: { url: 'https://cdn.discordapp.com/a.mp4', mime: 'video/mp4', file: file(25 * 1024 * 1024 + 1) } },
  { url: 'https://cdn.discordapp.com/a.mp4', kind: 'video', media: { url: 'https://cdn.discordapp.com/a.mp4', mime: 'video/mp4', file: { ...file(10), attachment_id: 'nope' } } },
  { url: 'https://cdn.discordapp.com/a.mp4', kind: 'video', media: { url: 'https://cdn.discordapp.com/a.mp4', mime: 'video/mp4', file: { ...file(10), file_key_b64: 'x' } } },
  { url: 'https://cdn.discordapp.com/a.mp4', kind: 'video', media: { url: 'https://cdn.discordapp.com/a.mp4', mime: 'video/mp4', file: { ...file(10), file_nonce_b64: 'x' } } },
  { url: 'https://cdn.discordapp.com/a.mp4', kind: 'video', media: { url: 'https://cdn.discordapp.com/a.mp4', mime: 'video/mp4', file: { ...file(0) } } },
  { url: 'https://cdn.discordapp.com/a.mp4', kind: 'video', media: { url: 'https://cdn.discordapp.com/a.mp4', mime: 'video/mp4', file: { ...file(1.5) } } },
  { url: 'https://cdn.discordapp.com/a.mp4', kind: 'video', media: { url: 'https://cdn.discordapp.com/a.mp4', mime: 'video/mp4', file: 'x' } },
  { url: 'https://klipy.com/gifs/x', kind: 'image', site: 'KLIPY', title: 'x', media: { url: 'https://static2.klipy.com/ii/a/b.gif', mime: 'image/gif', width: 281, height: 374, animated: true } },
  { url: 'https://a.example/p', kind: 'image', media: { url: 'https://a.example/p', mime: 'image/webp', animated: 'yes' } },
  { url: 'https://a.example/p', kind: 'card', title: 't', media: { url: 'https://a.example/p.mp4', mime: 'video/mp4', file: file(10) } },
];
out.singles = singles.map((s) => ({ input: s, output: L.sanitizeLinkEmbed(s) ?? null }));
const withFile = singles.filter((_, i) => i < 2 || i === 3).map((s) => L.sanitizeLinkEmbed(s));
out.attachment_ids = { embeds: withFile, output: L.linkEmbedAttachmentIds(withFile) };
out.report = { embeds: withFile, output: L.linkEmbedsReportText(withFile) };
out.copy_caps = ['image/gif', 'image/webp', 'video/mp4', 'video/quicktime', ''].map((m) => ({ mime: m, cap: L.linkEmbedCopyCap(m) }));

// ── media-sniff over the live corpus (whole files and prefixes) ──
const corpus = JSON.parse(fs.readFileSync(path.join(fx, 'media', 'corpus.json'), 'utf8'));
out.sniff = [];
const bodies = new Set();
for (const e of corpus.entries) for (const h of e.hops) if (h.body) bodies.add(h.body);
for (const b of [...bodies].sort()) {
  const bytes = new Uint8Array(fs.readFileSync(path.join(fx, 'media', b)));
  for (const n of [bytes.length, 4096, 512, 64, 30, 13, 12, 7]) {
    if (n > bytes.length) continue;
    const f = S.sniffMedia(bytes.subarray(0, n));
    out.sniff.push({ file: b, len: n, output: f, short_loop: S.isShortLoop(f) });
  }
}
// Hand-made hostile containers.
const evil = new Uint8Array(64); evil.set([0, 0, 0, 0x18, 0x66, 0x74, 0x79, 0x70, 0x69, 0x73, 0x6f, 0x6d]); evil.set([0xff, 0xff, 0xff, 0xff, 0x6d, 0x6f, 0x6f, 0x76], 24);
const sixtyfour = new Uint8Array(48); sixtyfour.set([0, 0, 0, 0x10, 0x66, 0x74, 0x79, 0x70, 0x71, 0x74, 0x20, 0x20]); sixtyfour.set([0, 0, 0, 1, 0x6d, 0x6f, 0x6f, 0x76, 0, 0, 0, 0, 0, 0, 0, 0x20], 16);
const avis = new Uint8Array(16); avis.set([0, 0, 0, 0x10, 0x66, 0x74, 0x79, 0x70, 0x61, 0x76, 0x69, 0x73]);
const vp8l = new Uint8Array(30); vp8l.set([0x52, 0x49, 0x46, 0x46, 0, 0, 0, 0, 0x57, 0x45, 0x42, 0x50, 0x56, 0x50, 0x38, 0x4c, 0, 0, 0, 0, 0x2f, 0x3f, 0x80, 0x0f, 0]);
const jpegNoSof = new Uint8Array([0xff, 0xd8, 0xff, 0xe0, 0, 4, 0, 0, 0xff, 0xda, 0, 2, 0, 0, 0]);
const pngAnim = new Uint8Array(64); pngAnim.set([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, 0x49, 0x48, 0x44, 0x52, 0, 0, 1, 0, 0, 0, 0, 0x80]); pngAnim.set([0, 0, 0, 8, 0x61, 0x63, 0x54, 0x4c], 33);
const gifTiny = new Uint8Array([0x47, 0x49, 0x46, 0x38, 0x39, 0x61, 2, 0]);
for (const [name, b] of [['evil-moov', evil], ['qt-64bit-moov', sixtyfour], ['avis', avis], ['vp8l', vp8l], ['jpeg-no-sof', jpegNoSof], ['apng-head', pngAnim], ['gif-8-bytes', gifTiny], ['webm', new Uint8Array([0x1a, 0x45, 0xdf, 0xa3, 1, 2, 3, 4, 5, 6, 7, 8])], ['json', new TextEncoder().encode('{"message":"404 Not Found"}')], ['empty', new Uint8Array(0)]]) {
  const f = S.sniffMedia(b);
  out.sniff.push({ hex: Buffer.from(b).toString('hex'), name, output: f, short_loop: S.isShortLoop(f) });
}
out.short_loop = [
  { mime: 'video/mp4', hasAudio: false, durationS: 15 }, { mime: 'video/mp4', hasAudio: false, durationS: 15.01 }, { mime: 'video/mp4', hasAudio: true, durationS: 2 },
  { mime: 'video/mp4', durationS: 2 }, { mime: 'image/gif', hasAudio: false, durationS: 2 }, { mime: 'video/webm', hasAudio: false, durationS: 0 },
].map((f) => ({ facts: f, output: S.isShortLoop(f) }));

// ── expiring links ──
const EXP = [
  'https://cdn.discordapp.com/attachments/1/2/a.gif?ex=656a5c4b&is=6557e74b&hm=2b0ef6', 'https://media.discordapp.net/attachments/1/2/a.mp4?ex=656a5c4b&is=6557e74b&hm=2b&=&width=400',
  'https://cdn.discordapp.com/attachments/1/2/a.png', 'https://cdn.discordapp.com/ephemeral-attachments/1/2/a.png', 'https://cdn.discordapp.com/emojis/1113579886439833690.gif?size=128',
  'https://cdn.discordapp.com/emojis/1113579886439833690.gif?size=128&ex=6745d2a1&is=67448121&hm=9f3c', 'https://CDN.Discord.com/attachments/1/2/x.webp',
  'https://other.example/a.gif?ex=6745d2a1&hm=9f3c', 'https://other.example/a.gif?ex=67zz&hm=9f3c', 'https://other.example/a.gif?EX=6745d2a1&HM=9f3c',
  'https://bucket.s3.amazonaws.com/a.mp4?X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Date=20261124T000000Z&X-Amz-Expires=3600&X-Amz-Signature=abc', 'https://bucket.s3.amazonaws.com/a.mp4?X-Amz-Signature=abc',
  'https://storage.googleapis.com/b/a.gif?X-Goog-Algorithm=GOOG4&X-Goog-Expires=900&X-Goog-Signature=abc', 'https://storage.googleapis.com/b/a.gif?GoogleAccessId=x&Expires=1&Signature=y',
  'https://d111.cloudfront.net/a.mp4?Expires=1732400000&Signature=abcdefgh&Key-Pair-Id=K2', 'https://d111.cloudfront.net/a.mp4?Policy=x&Signature=abcdefgh&Key-Pair-Id=K2',
  'https://acct.blob.core.windows.net/c/a.png?sv=2022-11-02&se=2026-11-25T00%3A00%3A00Z&sig=abc', 'https://acct.blob.core.windows.net/c/a.png?se=x&sig=abc',
  'https://scontent.xx.fbcdn.net/v/a.jpg?oh=00_AbC&oe=6745D2A1', 'https://cdn.example/a.mp4?expires=1732400000&signature=0123456789abcdef', 'https://cdn.example/a.mp4?exp=6745d2a1&token=0123456789',
  'https://cdn.example/a.mp4?e=1732400000&s=0123456789abcdef', 'https://cdn.example/a.mp4?e=1732400000&s=short', 'https://cdn.example/a.mp4?valid_until=1732400000000&hdnts=0123456789',
  'https://fastly.picsum.photos/id/237/400/300.jpg?hmac=32RuLp2fb9I2fzPP3U', 'https://preview.redd.it/abc.gif?width=640&format=mp4&s=0123456789abcdef',
  'https://media.giphy.com/media/JIX9t2j0ZTN9S/giphy.gif', 'https://example.com/a.gif?e=hello&s=0123456789abcdef', 'not a url', '',
];
out.expiring = EXP.map((u) => ({ url: u, output: S.isExpiringMediaUrl(u) }));

// ── page media ──
const page = (rel) => fs.readFileSync(path.join(fx, rel), 'utf8');
out.page_media = [
  ['media/klipy-page.bin', 'https://klipy.com/gifs/livvy-dunne'], ['live/tenor-gif.html', 'https://tenor.com/view/x-3162456205570563299'], ['tenor-view.html', 'https://tenor.com/view/x-1'],
  ['medal-clip.html', 'https://medal.tv/clips/x'], ['streamable-moo.html', 'https://streamable.com/moo'], ['imgur-page.html', 'https://imgur.com/x'], ['live/wikipedia-cat.html', 'https://en.wikipedia.org/wiki/Cat'],
  ['bbc-article.html', 'https://www.bbc.com/news/x'], ['live/reddit-post-page.html', 'https://www.reddit.com/r/aww/comments/1y332n4/x/'],
].map(([rel, u]) => ({ fixture: rel, url: u, output: PM.pageMedia(page(rel), u) }));
const HAND = [
  '<meta property="og:video" content="https://www.youtube.com/embed/abc"><meta property="og:video:type" content="text/html">',
  '<meta name="twitter:player:stream" content="https://cdn.a.example/v.mp4">',
  '<meta name="twitter:player:stream" content="https://cdn.a.example/v"><meta name="twitter:player:stream:content_type" content="video/mp4; codecs=avc1">',
  '<script type="application/ld+json">{"@type":"VideoObject","contentUrl":"https://cdn.a.example/c.webm"}</script>',
  '<script type="application/ld+json">[{"@graph":[{"@type":["ImageObject"],"contentUrl":"https://a.example/x.gif"}]}]</script>',
  '<meta property="og:video" content="http://cdn.a.example/v.mp4">',
  '<meta property="og:video" content="/rel/v.mov"><meta property="og:video:width" content="640"><meta property="og:video:height" content="0360">',
  '<meta property="og:video" content="https://a.example/v.mp4"><meta property="og:video:secure_url" content="https://a.example/v.mp4"><meta property="og:video:type" content="video/x-m4v"><meta property="og:video:width" content="1280"><meta property="og:video:height" content="720">',
  '<meta property="og:video" content="https://a.example/v1.swf"><meta property="og:video:type" content="application/x-shockwave-flash"><meta property="og:video" content="https://a.example/v2.mp4">',
  '<meta property="og:image" content="https://a.example/p.jpg">', '<meta property="og:image" content="https://a.example/p.gif">',
  '<meta property="og:image" content="https://a.example/p.webp"><meta property="og:image:type" content="image/webp"><meta property="og:image" content="https://a.example/p2"><meta property="og:image:type" content="image/gif"><meta property="og:image:width" content="10"><meta property="og:image:height" content="20">',
  '<meta name="twitter:image" content="https://a.example/t.GIF"><meta name="twitter:image:width" content="99999">',
  '<meta property="og:image:secure_url" content="https://a.example/s.gif">',
];
out.page_media_hand = HAND.map((h) => ({ html: h, url: 'https://a.example/page', output: PM.pageMedia(h, 'https://a.example/page') }));
out.gif_page_hosts = ['www.tenor.com', 'klipy.com', 'media.klipy.com', 'example.com', 'notklipy.com', 'gyazo.com', 'i.imgur.com', 'WWW.GIPHY.COM', 'giphy.com.evil.example'].map((h) => ({ host: h, output: PM.isGifPageHost(h) }));
out.klipy_pages = ['https://klipy.com/gifs/livvy-dunne', 'https://www.klipy.com/stickers/x', 'https://klipy.com/clips/y', 'https://klipy.com/memes/z', 'https://klipy.com/', 'https://static2.klipy.com/a.gif',
  'http://klipy.com/gifs/x', 'https://notklipy.com/gifs/x', 'https://klipy.com/gifs', 'https://KLIPY.com/Gifs/X', 'https://klipy.com/9gifs/x'].map((u) => ({ url: u, output: PM.isKlipyPageUrl(u) }));

// ── same site ──
const SITES = [['https://example.com/page', 'https://cdn.example.com/a.mp4'], ['https://www.bbc.co.uk/x', 'https://ichef.bbci.co.uk/a.jpg'], ['https://www.bbc.co.uk/x', 'https://media.bbc.co.uk/a.jpg'],
  ['https://a.example/', 'https://b.example/'], ['https://a.github.io/', 'https://b.github.io/'], ['https://x.com.au/a', 'https://cdn.x.com.au/b'], ['https://localhost/a', 'https://localhost/b'],
  ['https://example.com./a', 'https://EXAMPLE.com/b'], ['not a url', 'https://a.example/'], ['https://a.example/', '']];
out.same_site = SITES.map(([a, b]) => ({ a, b, output: SS.isSameSite(a, b) }));
out.site_of = ['www.bbc.co.uk', 'a.b.example.com', 'example.com', 'x.com.au', 'x.co', 'a.ne.jp', 'a.b.or.kr', 'localhost', 'A.EXAMPLE.COM.', ''].map((h) => ({ host: h, output: SS.siteOf(h) }));

fs.writeFileSync(outPath, JSON.stringify(out, null, 1) + '\n');
console.log('wrote', outPath, Object.fromEntries(Object.entries(out).map(([k, v]) => [k, Array.isArray(v) ? v.length : 1])));
