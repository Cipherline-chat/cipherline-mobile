// Generates test-vectors/link-embeds.json from the DESKTOP sources (ece717be4) so the Rust port is checked
// against the real implementation, not a re-reading of it. Run: node --experimental-strip-types gen.mjs <out>
import * as L from './link-embeds.ts';
import * as P from './providerLinks.ts';
import * as PL from './players.ts';
import * as Y from './youtubeLink.ts';
import * as C from './clip-links.ts';
import fs from 'node:fs';
import * as W from './webCardStyle.ts';
import * as M from './mediaSize.ts';
import * as DP from './designPure.ts';

const KEY = 'A'.repeat(43) + '=';
const NONCE = 'B'.repeat(16);
const ID = '0b3c7a9e-1f2d-4c5b-8a6e-9d0f1e2a3b4c';
const thumbAtt = { mime: 'image/webp', width: 640, height: 335, attachment_id: ID, file_key_b64: KEY, file_nonce_b64: NONCE, byte_size: 40000 };
const att = (n) => ({ mime: 'image/webp', width: 640, height: 480, attachment_id: `0B3C7A9E-1f2d-4c5b-8a6e-9d0f1e2a3b4${n}`, file_key_b64: KEY, file_nonce_b64: NONCE, byte_size: 40000 });
const inl = (n) => ({ mime: 'image/png', width: 10, height: 10, inline_b64: Buffer.from('x'.repeat(n)).toString('base64') });
const card = (url, extra = {}) => ({ url, kind: 'card', title: 'A page', ...extra });
const TWEET = 'https://x.com/jack/status/20';
const post = (extra = {}) => ({ url: TWEET, kind: 'post', author: 'jack', author_handle: '@jack', description: 'just setting up my twttr', ...extra });

const singles = [
  card('https://a.example/'),
  { url: 'https://a.example/', kind: 'card', title: '<b>Hi</b>‮\u0000 there', description: 'x'.repeat(1000), color: 'red', site: '  Site  ' },
  { url: 'https://a.example/', kind: 'card', title: 't', color: '#ABC' },
  { url: 'https://a.example/', kind: 'card', title: 't', color: ' #A1b2C3 ' },
  { url: 'https://a.example/', kind: 'card', title: 't', color: '#a1b2c3d4' },
  { url: 'https://medal.tv/clips/abcd', kind: 'video', title: 't', media: { url: 'https://cdn.medal.tv/a.mp4', mime: 'video/mp4', width: 1280, height: 720, duration_s: 24.15 } },
  { url: 'https://medal.tv/clips/abcd', kind: 'video', title: 't', media: { url: 'https://cdn.medal.tv/a.mp4', mime: 'video/mp4', duration_s: 24 } },
  { url: 'https://medal.tv/clips/abcd', kind: 'video', title: 't', media: { url: 'https://cdn.medal.tv/a.mp4', mime: 'video/mp4', duration_s: 12.345, width: 5 } },
  { url: 'https://medal.tv/clips/abcd', kind: 'video', title: 't', media: { url: 'https://cdn.medal.tv/a.mp4', mime: 'video/mp4', duration_s: 0.004 } },
  { url: 'https://medal.tv/clips/abcd', kind: 'video', title: 't', media: { url: 'https://CDN.Medal.tv/a b.mp4?x=1#y', mime: 'video/mp4' } },
  { url: 'https://medal.tv/clips/abcd', kind: 'video', title: 't', media: { url: 'https://cdn.medal.tv:443/a.mp4', mime: 'video/mp4' } },
  { url: 'https://medal.tv/clips/abcd', kind: 'video', title: 't', media: { url: 'https://cdn.medal.tv:8443/a.mp4', mime: 'video/mp4' } },
  { url: 'https://medal.tv/clips/abcd', kind: 'video', title: 't', media: { url: 'https://cdn.medal.tv/a.gif', mime: 'image/gif', loop: true, no_audio: true } },
  ...[{ url: 'http://cdn.medal.tv/a.mp4', mime: 'video/mp4' }, { url: 'javascript:alert(1)', mime: 'video/mp4' }, { url: 'https://cdn.medal.tv/a.mp4', mime: 'text/html' }, { url: 'https://u:p@cdn.medal.tv/a.mp4', mime: 'video/mp4' }]
    .map((media) => ({ url: 'https://medal.tv/clips/abcd', kind: 'video', title: 't', media })),
  { url: 'https://a.example/', kind: 'card', title: 't', media: { url: 'https://a.example/a.mp4', mime: 'video/mp4' } },
  { url: 'https://youtu.be/jNQXAC9IVRw', kind: 'player', player: { provider: 'youtube', id: 'jNQXAC9IVRw', start_s: 5 } },
  { url: 'https://youtu.be/jNQXAC9IVRw', kind: 'player', player: { provider: 'youtube', id: 'jNQXAC9IVRw', start_s: 5.5 } },
  { url: 'https://x.example/', kind: 'player', player: { provider: 'evil', id: 'jNQXAC9IVRw' } },
  { url: 'https://x.example/', kind: 'player', player: { provider: 'youtube', id: '"><script>' } },
  { url: 'https://youtu.be/jNQXAC9IVRw', kind: 'player', player: { provider: 'youtube', id: 'jNQXAC9IVRw', src: 'https://evil.example/' } },
  { url: 'https://a.example/', kind: 'card' },
  { url: 'https://a.example/', kind: 'card', site: 'only a site' },
  { url: 'https://a.example/', kind: 'card', title: 't', thumb: thumbAtt },
  { url: 'https://a.example/', kind: 'card', title: 't', thumb: { ...thumbAtt, byte_size: 150 * 1024 + 1 } },
  { url: 'https://a.example/', kind: 'card', title: 't', thumb: { ...thumbAtt, attachment_id: '../../etc' } },
  { url: 'https://a.example/', kind: 'card', title: 't', thumb: { ...thumbAtt, file_key_b64: 'short' } },
  { url: 'https://a.example/', kind: 'card', title: 't', thumb: { ...thumbAtt, mime: 'image/svg+xml' } },
  { url: 'https://a.example/', kind: 'card', title: 't', thumb: { ...thumbAtt, width: 0 } },
  { url: 'https://a.example/', kind: 'card', title: 't', thumb: { ...thumbAtt, width: 99999 } },
  { url: 'https://a.example/', kind: 'card', title: 't', thumb: { ...thumbAtt, width: 64.0 } },
  { url: 'https://a.example/', kind: 'card', title: 't', thumb: { ...thumbAtt, width: 64.5 } },
  { url: 'https://a.example/', kind: 'card', thumb: inl(100) },
  { url: 'https://a.example/', kind: 'card', thumb: inl(15) },
  { url: 'https://a.example/', kind: 'card', thumb: inl(16) },
  { url: 'https://a.example/', kind: 'card', thumb: inl(12 * 1024 + 3) },
  { url: 'https://a.example/', kind: 'card', thumb: { mime: 'image/webp', width: 10, height: 10, inline_b64: 'not base64!!' } },
  { url: 'https://a.example/', kind: 'card', thumb: { ...thumbAtt, inline_b64: inl(100).inline_b64 } },
  { url: 'https://a.example/', kind: 'card', thumb: { mime: 'image/png', width: 1, height: 1, inline_b64: inl(100).inline_b64, attachment_id: null } },
  { url: 'https://a.example/', kind: 'card', title: 't', author_handle: '@h', published_at: '2026-02-31T00:00Z', author_icon: att(1) },
  { url: 'https://a.example/', kind: 'card', title: 't', published_at: '2026-11-12T24:00Z' },
  { url: 'https://a.example/', kind: 'card', title: 't', published_at: '2026-11-12T04:22:27.5Z' },
  { url: 'https://a.example/', kind: 'card', title: 't', published_at: '2004-12-31T23:59:59Z' },
  { url: 'https://a.example/', kind: 'card', title: 't', published_at: '2005-01-01T00:00Z' },
  { url: 'https://a.example/', kind: 'card', title: 't', published_at: '2026-11-12T23:60Z' },
  { url: 'https://a.example/', kind: 'image', title: 't', image_large: true, media: { url: 'https://a.example/a.png', mime: 'image/png', width: 10, height: 0 } },
  { url: 'https://a.example/', kind: 'video', author_handle: '@nope', title: 't' },
  { url: 'https://clips.twitch.tv/Abc-def_1', kind: 'player', title: 't', player: { provider: 'twitch', id: 'clip:Abc-def_1' } },
  { url: 'https://clips.twitch.tv/Abc-def_1', kind: 'player', title: 't', player: { provider: 'twitch', id: 'clip:../x' } },
  { url: 'https://clips.twitch.tv/Abc-def_1', kind: 'player', title: 't', player: { provider: 'twitch', id: 'clip:Abc-def_1', src: 'https://evil.example/', start_s: 5 } },
  post({ published_at: '2006-03-21T20:50:14.000Z', author_icon: att(1), images: [att(2), att(3)], nsfw: true, spoiler: true, score: -3, comments: 7,
    media: { url: 'https://video.twimg.com/tweet_video/a.mp4', mime: 'video/mp4', loop: true, no_audio: true } }),
  post({ description: 'w '.repeat(600) }),
  { url: 'https://a.example/', kind: 'card', description: 'w '.repeat(600) },
  post({ published_at: 'yesterday', author_icon: { mime: 'image/svg+xml', width: 1, height: 1, inline_b64: 'AAAA' }, images: [att(1), { bad: 1 }, 'x', att(2), att(3), att(4), att(5)],
    nsfw: 'yes', score: 1.5, comments: -1, media: { url: 'http://video.twimg.com/a.mp4', mime: 'video/mp4' } }),
  post({ published_at: '2999-01-01T00:00:00Z' }),
  { url: TWEET, kind: 'post', images: [att(1)] },
  { url: TWEET, kind: 'post', author: 'jack' },
  { url: TWEET, kind: 'post', description: ' '.repeat(1500) + 'late text' },
  { url: 'https://a.example/', kind: 'card', title: 't', images: [att(1)], nsfw: true, score: 4 },
  { url: 'https://a.example/', kind: 'card', title: 'é'.repeat(300), description: '😀'.repeat(400), author: 'a‏⁦b 　c', tag: '\u0085x\u009fy' },
  { url: 'https://a.example/', kind: 'card', title: ' '.repeat(2000) + 'hidden' },
  { url: 'https://a.example/', kind: 'card', title: 'abc   ' + ' '.repeat(10) + 'd'.repeat(300) },
  { url: 'https://a.example/' + 'p'.repeat(2040), kind: 'card', title: 't' },
  { url: 'https://a.example/' + 'é'.repeat(1020), kind: 'card', title: 't' },
  { url: 5, kind: 'card', title: 't' },
  { url: 'https://a.example/', kind: 'nope', title: 't' },
  null, 7, 'x', [],
];

const out = { singles: [], lists: [], edits: [], reports: [], attachment_ids: [], providers: [], youtube: [], clips: [], players: [] };
for (const s of singles) out.singles.push({ input: s, output: L.sanitizeLinkEmbed(s) ?? null });

const fat = Array.from({ length: 5 }, (_, i) => `https://a.example/${i}`);
const many = Array.from({ length: 6 }, (_, i) => `https://a.example/${i + 1}`);
const lists = [
  { raw: [card('https://b.example/x'), card('https://news.example/a')], urls: ['https://news.example/a', 'https://b.example/x'] },
  { raw: [card('https://phish.example/login', { title: 'Your bank' }), card('https://news.example/a')], urls: ['https://news.example/a', 'https://b.example/x'] },
  { raw: [...many.map((x) => card(x)), card(many[0])], urls: many },
  { raw: fat.map((x) => card(x, { title: 't'.repeat(256), description: 'd'.repeat(350), author: 'a'.repeat(120), site: 's'.repeat(80) })), urls: fat },
  { raw: fat.map((x) => card(x, { title: 'é'.repeat(256), description: 'd'.repeat(350), author: 'a'.repeat(120), site: 's'.repeat(80) })), urls: fat },
  { raw: fat.map((x) => card(x, { title: 't'.repeat(256), description: 'd'.repeat(300), thumb: thumbAtt, color: '#abcdef', author_handle: '@x', published_at: '2020-01-01T00:00Z' })), urls: fat },
  { raw: [post({ author_icon: inl(12000), images: [inl(12000), inl(12000), inl(12000), inl(12000)] })], urls: [TWEET] },
  { raw: [post({ url: 'https://x.com/elonmusk/status/1' })], urls: [TWEET] },
  { raw: [null, 7, 'x', [], { url: 5 }], urls: ['https://a.example/'] },
  { raw: [card('https://a.example/')], urls: [] },
  { raw: 'x', urls: ['https://a.example/'] },
  { raw: Array.from({ length: 20 }, (_, i) => i < 16 ? null : card('https://a.example/')), urls: ['https://a.example/'] },
];
for (const l of lists) out.lists.push({ ...l, output: L.sanitizeLinkEmbeds(l.raw, l.urls) });

const base = { type: 'text', text: 'https://a.example/', embeds: [card('https://a.example/')] };
for (const e of [{ type: 'edit', embeds: [card('https://a.example/', { title: 'new' })] }, { type: 'edit', embeds: null }, { type: 'edit', embeds: [] }, { type: 'edit', text: 'x' }, { type: 'edit', embeds: 'junk' }, { type: 'edit', embeds: Array.from({ length: 20 }, (_, i) => card(`https://a.example/${i}`)) }]) {
  out.edits.push({ content: base, edit: e, output: L.withEditEmbeds(base, e) });
}
const rich = L.sanitizeLinkEmbed(post({ author_icon: att(1), images: [att(2), att(2), att(3), inl(100)], thumb: att(4), published_at: '2020-01-01T00:00Z', tag: 'Game', nsfw: true, spoiler: true, media: { url: 'https://video.twimg.com/a.mp4', mime: 'video/mp4' }, site: 'X' }));
const yt = L.sanitizeLinkEmbed({ url: 'https://youtu.be/jNQXAC9IVRw', kind: 'player', title: 'Me at the zoo', author: 'jawed', thumb: inl(100), player: { provider: 'youtube', id: 'jNQXAC9IVRw' } });
out.reports.push({ embeds: [rich], output: L.linkEmbedsReportText([rich]) });
out.reports.push({ embeds: [yt, rich], output: L.linkEmbedsReportText([yt, rich]) });
out.attachment_ids.push({ embeds: [rich, { thumb: { attachment_id: 'bad' } }, card('https://a.example/', { thumb: thumbAtt })], output: L.linkEmbedAttachmentIds([rich, { thumb: { attachment_id: 'bad' } }, card('https://a.example/', { thumb: thumbAtt })]) });

const PTABLE = [
  'https://clips.twitch.tv/DifficultBumblingHornetPeteZaroll-kszkMZEotS107MhR', 'https://www.twitch.tv/shroud/clip/AbcDef-123?filter=clips', 'https://m.twitch.tv/clip/AbcDef-123',
  'https://www.twitch.tv/videos/2931745878', 'https://www.twitch.tv/shroud', 'https://www.twitch.tv/Shroud', 'https://www.twitch.tv/directory', 'https://clips.twitch.tv/embed', 'http://www.twitch.tv/shroud',
  'https://www.twitch.tv/shroud/v/123', 'https://go.twitch.tv/videos/1', 'https://twitch.tv:443/shroud',
  'https://x.com/elonmusk/status/1585341984679469056', 'https://twitter.com/jack/status/20/photo/1', 'https://mobile.twitter.com/i/web/status/20', 'https://x.com/i/status/20',
  'https://fxtwitter.com/jack/status/20', 'https://x.com/jack/status/20/likes', 'https://x.com/jack/statuses/20', 'https://X.com/jack/status/20?s=46',
  'https://www.tiktok.com/@scout2015/video/6718335390845095173', 'https://vm.tiktok.com/ZMabcdEF/', 'https://www.tiktok.com/t/ZTabc123/', 'https://www.tiktok.com/embed/v2/6718335390845095173',
  'https://www.tiktok.com/@x/photo/6718335390845095173', 'https://m.tiktok.com/v/6718335390845095173.html',
  'https://www.reddit.com/r/aww/comments/90bu6w/heat_index/', 'https://old.reddit.com/comments/90bu6w', 'https://redd.it/90bu6w', 'https://www.reddit.com/r/aww/s/AbCdEf1234', 'https://www.reddit.com/r/aww/',
  'https://www.reddit.com/r/aww/comments/90BU6W/x/y/z', 'https://user:pw@x.com/jack/status/20', 'not a url', '',
];
for (const u of PTABLE) out.providers.push({ url: u, twitch: P.twitchRefOf(u), x: P.xStatusRefOf(u), tiktok: P.tikTokRefOf(u), reddit: P.redditRefOf(u), reddit_canonical: P.redditRefOf(u) ? P.redditCanonicalUrl(P.redditRefOf(u)) : null });

const YTABLE = ['https://www.youtube.com/watch?v=dQw4w9WgXcQ', 'https://youtube.com/watch?v=dQw4w9WgXcQ&t=42s', 'https://m.youtube.com/watch?feature=share&v=dQw4w9WgXcQ',
  'https://music.youtube.com/watch?v=dQw4w9WgXcQ&t=1h2m3s', 'https://youtu.be/dQw4w9WgXcQ?t=30', 'https://www.youtube.com/shorts/dQw4w9WgXcQ?si=x', 'https://youtube.com/live/dQw4w9WgXcQ',
  'https://www.youtube.com/embed/dQw4w9WgXcQ?start=90', 'http://youtu.be/dQw4w9WgXcQ#t=5', 'https://youtu.be/dQw4w9WgXcQ#t=1m', 'https://youtu.be/dQw4w9WgXcQ?t=999999999',
  'https://youtu.be/dQw4w9WgXcQ?t=0', 'https://youtu.be/dQw4w9WgXcQ?t=1m30', 'https://evil.com/watch?v=dQw4w9WgXcQ', 'https://user@youtube.com/watch?v=dQw4w9WgXcQ', 'https://youtu.be/short',
  'https://www.youtube.com/watch?v=dQw4w9WgXcQ&v=xxxxxxxxxxx', 'https://www.youtube.com/watch?t=5&v=dQw4w9WgXcQ&start=7', 'ftp://youtu.be/dQw4w9WgXcQ'];
for (const u of YTABLE) out.youtube.push({ url: u, output: Y.parseYouTubeLink(u) });

const CTABLE = ['https://medal.tv/games/valorant/clips/nYiYMMGqugp5N9XWt', 'https://medal.tv/games/valorant/clips/nYiYMMGqugp5N9XWt/slug?x=1#t', 'https://www.medal.tv/clips/abcd',
  'https://medal.tv/de/games/fortnite/clip/abc_d-1234', 'https://medal.tv/games/valorant', 'http://medal.tv/clips/abcdef', 'https://medal.tv:444/clips/abcdef', 'https://streamable.com/moo',
  'https://streamable.com/e/moo', 'https://streamable.com/login', 'https://streamable.com/toolongidentifier', 'https://i.imgur.com/A61SaA1.gifv', 'https://i.imgur.com/A61SaA1.mp4', 'https://imgur.com/A61SaA1',
  'https://imgur.com/upload', 'https://imgur.com/gallery/x', 'https://tenor.com/view/aww-yeah-get-over-here-gif-27631439', 'https://tenor.com/en-GB/view/x-gif-12345', 'https://tenor.com/view/no-number',
  'https://giphy.com/gifs/cat-funny-JIX9t2j0ZTN9S', 'https://giphy.com/embed/JIX9t2j0ZTN9S', 'https://giphy.com/clips/x-y-z', 'https://www.youtube.com/watch?v=dQw4w9WgXcQ', 'https://example.com/video.mp4',
  'https://example.com/VIDEO.MOV?x=1', 'http://example.com/video.mp4', 'javascript:alert(1)', ''];
for (const u of CTABLE) out.clips.push({ url: u, clip: C.clipLinkOf(u), direct_video: (() => { try { return /\.(mp4|m4v|webm|mov)$/i.test(new URL(u).pathname) && !!(new URL(u).protocol === 'https:' && !new URL(u).username && !new URL(u).password && !new URL(u).port); } catch { return false; } })() });
const HOSTS = ['cdn.medal.tv', 'medal.tv', 'evil.tv', 'cdn-cf-east.streamable.com', 'streamable.com', 'i.imgur.com', 'imgur.com', 'media.tenor.com', 'media1.tenor.com', 'c.tenor.com', 'mediax.tenor.com', 'media.giphy.com', 'media2.giphy.com', 'i.giphy.com', 'media22.giphy.com', 'CDN.MEDAL.TV'];
out.media_hosts = [];
for (const p of ['medal', 'streamable', 'imgur', 'tenor', 'giphy']) for (const h of HOSTS) out.media_hosts.push({ provider: p, host: h, media: C.mediaHostAllowed(p, h), page: C.pageHostAllowed(p, h) });

const PLAYERS = [
  ['https://clips.twitch.tv/Abc-def_1', { provider: 'twitch', id: 'clip:Abc-def_1' }],
  ['https://clips.twitch.tv/Abc-def_1', { provider: 'twitch', id: 'clip:Other-one' }],
  ['https://www.twitch.tv/videos/2931745878', { provider: 'twitch', id: 'video:2931745878' }],
  ['https://www.twitch.tv/shroud', { provider: 'twitch', id: 'channel:shroud' }],
  ['https://www.twitch.tv/shroud', { provider: 'twitch', id: 'channel:ninja' }],
  ['https://www.tiktok.com/@scout2015/video/6718335390845095173', { provider: 'tiktok', id: '6718335390845095173' }],
  ['https://www.tiktok.com/@scout2015/video/6718335390845095173', { provider: 'tiktok', id: '6718335390845095174' }],
  ['https://vm.tiktok.com/ZMabcdEF/', { provider: 'tiktok', id: '6718335390845095173' }],
  ['https://example.com/', { provider: 'tiktok', id: '6718335390845095173' }],
  ['https://clips.twitch.tv/Abc-def_1', { provider: 'youtube', id: 'jNQXAC9IVRw' }],
];
for (const [u, p] of PLAYERS) {
  const t = PL.trustedPlayer(u, p);
  out.players.push({ url: u, player: p, trusted: !!t, frame: t ? PL.playerFrameSrc(t, 'localhost') : null });
}

// ── 2026-11-23 fixes + page snapshots ──
for (const s of [
  { url: 'https://a.example/x', kind: 'card', site: 'a.example' },
  { url: 'https://a.example/x', kind: 'card', site: 'a.example', author_icon: inl(200) },
  { url: 'https://a.example/x', kind: 'video', site: 'a.example' },
  { url: 'https://a.example/x', kind: 'card' , site: '   ' },
  { url: 'https://a.example/x', kind: 'card', site: 'Snap', thumb: { mime: 'image/webp', width: 1200, height: 675, inline_b64: inl(900).inline_b64 }, image_large: true },
]) out.singles.push({ input: s, output: L.sanitizeLinkEmbed(s) ?? null });
const E = (url, extra = {}) => ({ url, kind: 'card', title: 'T', ...extra });
const base2 = { client_msg_id: 'c1', type: 'text', text: 'see https://a.example/ and https://b.example/', font: 'mono', embeds: [E('https://a.example/')] };
const cases = [
  ['adds one', base2, { ...base2, embeds: [E('https://a.example/'), E('https://b.example/')] }, { type: 'edit', embeds_only: true }],
  ['fills in', base2, { ...base2, embeds: [E('https://a.example/', { title: 'Better', thumb: inl(100) })] }, { type: 'edit', embeds_only: true }],
  ['no flag', base2, { ...base2, embeds: [E('https://a.example/'), E('https://b.example/')] }, { type: 'edit' }],
  ['flag false', base2, { ...base2, embeds: [E('https://a.example/'), E('https://b.example/')] }, { type: 'edit', embeds_only: false }],
  ['text changed', base2, { ...base2, text: 'other https://a.example/', embeds: [E('https://a.example/')] }, { type: 'edit', embeds_only: true }],
  ['font changed', base2, { ...base2, font: 'serif', embeds: [E('https://a.example/'), E('https://b.example/')] }, { type: 'edit', embeds_only: true }],
  ['drops one', { ...base2, embeds: [E('https://a.example/'), E('https://b.example/')] }, { ...base2, embeds: [E('https://b.example/')] }, { type: 'edit', embeds_only: true }],
  ['removes all', base2, (() => { const o = { ...base2 }; delete o.embeds; return o; })(), { type: 'edit', embeds_only: true }],
  ['first preview', (() => { const o = { ...base2 }; delete o.embeds; return o; })(), base2, { type: 'edit', embeds_only: true }],
  ['key order differs', { b: 1, a: { y: 2, x: [1, { q: 1, p: 2 }] }, embeds: [] }, { a: { x: [1, { p: 2, q: 1 }], y: 2 }, b: 1, embeds: [E('https://a.example/')] }, { embeds_only: true }],
  ['array order differs', { a: [1, 2], embeds: [] }, { a: [2, 1], embeds: [E('https://a.example/')] }, { embeds_only: true }],
  ['not objects', null, base2, { embeds_only: true }],
  ['junk embeds', { embeds: [5, { url: 7 }] }, { embeds: [E('https://a.example/')] }, { embeds_only: true }],
  ['null vs absent', { a: null }, { embeds: [E('https://a.example/')] }, { embeds_only: true }],
];
out.embeds_only = cases.map(([name, before, after, edit]) => ({ name, before, after, edit, output: L.isEmbedsOnlyEdit(before, after, edit) }));
const PATHS = ['https://a.example/', 'https://a.example', 'https://a.example/caf%C3%A9', 'https://a.example/a%E2%80%AEb', 'https://a.example/' + 'x'.repeat(200),
  'https://a.example/a%2Fb%3Fc?q=1&r=%26x#frag', 'https://a.example/bad%E2%80', 'https://a.example/sp%20ace?x=%20y', 'https://www.bbc.com/news/articles/cr89x7?at_medium=RSS', 'not a url', 'https://a.example/%F0%9F%98%80/%23tag'];
out.path_labels = PATHS.map((u) => ({ url: u, output: W.linkPathLabel(u) }));
out.site_letters = ['www.bbc.com', '  8bit.io', 'ünïcode.de', '---', 'WWW.Example.org', 'ß.de', '😀x', '', 'éa'].map((l) => ({ label: l, output: W.siteLetter(l) }));

// ── 2026-11-24 media sizing + always a thumbnail ──
for (const s of [
  { url: 'https://a.example/', kind: 'card', title: 't', thumb: { ...inl(100), designed: true } },
  { url: 'https://a.example/', kind: 'card', title: 't', thumb: { ...thumbAtt, designed: true } },
  { url: 'https://a.example/', kind: 'card', title: 't', thumb: { ...inl(100), designed: 'yes' } },
]) out.singles.push({ input: s, output: L.sanitizeLinkEmbed(s) ?? null });
out.media_boxes = [];
const AS = [NaN, 0, -1, 0.01, 0.3, 0.45, 0.5, 9/16, 0.75, 0.98, 1, 1.02, 4/3, 1.5, 16/9, 1.91, 2.4, 3, 10];
for (const [name, caps] of Object.entries(M.MEDIA_CAPS)) for (const a of AS) for (const minW of [0, 252]) out.media_boxes.push({ caps: name, aspect: Number.isFinite(a) ? a : null, minW, output: M.mediaBox(a, caps, minW) });
for (let a = 0.3; a <= 3; a += 0.037) out.media_boxes.push({ caps: 'expanded', aspect: a, minW: 0, output: M.mediaBox(a, M.MEDIA_CAPS.expanded, 0) });
out.pick_aspect = [
  { provider: 9/16, thumb: { width: 480, height: 360 } },
  { media: { width: 1080, height: 1920 }, thumb: { width: 1280, height: 720 } },
  { media: {}, thumb: { width: 720, height: 720 } },
  { thumb: { width: 1280, height: 720, designed: true }, providerDefault: 9/16 },
  { thumb: { width: 1280, height: 720, designed: true } },
  { providerDefault: 9/16 }, {},
  { media: { width: 0, height: 720 }, thumb: { width: 640, height: 640 } },
  { media: { width: 16000, height: 10 } },
  { media: { width: 10, height: 16000 } },
  { provider: 16/9, media: { width: 1080, height: 1920 } },
].map((i) => ({ input: i, output: M.pickAspect(i) }));
out.design = ['Example.com', 'www.example.com', 'medal', 'twitch', 'tiktok', 'bbc.com', 'cdn.example', 'ünïcode.de', '8bit.io', '—', 'Amazon.com', ''].flatMap((label) =>
  [undefined, '#ff4655', '#ffffff', '#000000', '#fefefe', 'red', '#123456', '#ABCDEF'].map((color) => ({ label, color: color ?? null, letter: DP.designLetter(label), hue: DP.labelHue(label), accent: DP.designAccent({ label, color }) })));

fs.writeFileSync(process.argv[2], JSON.stringify(out, null, 1));
console.log('ok', Object.fromEntries(Object.entries(out).map(([k, v]) => [k, v.length])));
