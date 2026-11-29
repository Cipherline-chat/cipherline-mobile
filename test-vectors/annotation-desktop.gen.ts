// Runs DESKTOP's own annotation code (read-only native-ref worktree) and records what it produces / accepts.
import { encode, decode, chunkSnapshot, type AnnotMsg } from '@desk/utils/annotationCodec';
import { annotationStore } from '@desk/utils/annotationStore';
import { applyRemote, snapshotOf, diffLocalForWire } from '@desk/utils/annotationTransport';
import * as fs from 'fs';

const ROOM = '0b7f6d1e-room';
const TRACK = '6a3c2e10-aaaa-4bbb-8ccc-1234567890ab|screen_share';
const te = new TextEncoder(), td = new TextDecoder();
const out: any = { encoded: [], decoded: [], snapshots: [], notes: [] };

const msgs: AnnotMsg[] = [
  { t: 'stroke.begin', room: ROOM, track: TRACK, id: 'lz1x-3-ab12', tool: 'laser', color: '#FF6B5E', width: 4, p: { x: 0.123456789, y: 0.5 } },
  { t: 'stroke.append', room: ROOM, track: TRACK, id: 'lz1x-3-ab12', pts: [{ x: 0, y: 1 }, { x: 0.3333333333333333, y: 0.6666666666666666 }, { x: 1e-7, y: 0.25 }] },
  { t: 'stroke.end', room: ROOM, track: TRACK, id: 'lz1x-3-ab12' },
  { t: 'grant.request', room: ROOM, track: TRACK },
  { t: 'grant.grant', room: ROOM, track: TRACK, identity: 'b2c3d4e5-0000-4000-8000-000000000001' },
  { t: 'grant.deny', room: ROOM, track: TRACK, identity: 'b2c3d4e5-0000-4000-8000-000000000001' },
  { t: 'grant.revoke', room: ROOM, track: TRACK, identity: 'b2c3d4e5-0000-4000-8000-000000000001' },
  { t: 'grant.list', room: ROOM, track: TRACK, identities: ['b2c3d4e5-0000-4000-8000-000000000001', 'ñandú-ü'] },
  { t: 'snapshot.request', room: ROOM, track: TRACK },
];
for (const m of msgs) out.encoded.push({ t: m.t, json: td.decode(encode(m)) });

// Desktop's sender diff for a real stroke drawn by a grantee.
annotationStore.reset();
const me = 'b2c3d4e5-0000-4000-8000-000000000001';
annotationStore.setGrantList(TRACK, [me]);
let prev = annotationStore.getState();
const id = annotationStore.beginStroke(TRACK, me, { x: 0.2, y: 0.2 }, { id: 'abc-1-zz' })!;
annotationStore.appendPoints(TRACK, id, [{ x: 0.21, y: 0.22 }, { x: 0.3, y: 0.35 }]);
annotationStore.endStroke(TRACK, id);
const sent = new Map();
out.diff = diffLocalForWire(prev, annotationStore.getState(), me, ROOM, sent).map(m => td.decode(encode(m)));

// Accept / reject parity on raw payloads.
const raw: [string, string][] = [
  ['ok begin', JSON.stringify(msgs[0])],
  ['ok integral float seq', `{"t":"snapshot","room":"${ROOM}","track":"${TRACK}","seq":2.0,"part":0,"of":1,"strokes":[]}`],
  ['ok extra top-level key', `{"t":"grant.request","room":"${ROOM}","track":"${TRACK}","zz":1}`],
  ['ok point extra key', `{"t":"stroke.append","room":"${ROOM}","track":"${TRACK}","id":"a","pts":[{"x":0.5,"y":0.5,"p":1}]}`],
  ['ok dup key last wins', `{"t":"grant.request","t":"grant.request","room":"x","room":"${ROOM}","track":"${TRACK}"}`],
  ['bad dup key last wins', `{"t":"grant.request","room":"${ROOM}","room":"x","track":"${TRACK}"}`],
  ['bad pen', `{"t":"stroke.begin","room":"${ROOM}","track":"${TRACK}","id":"a","tool":"pen","color":"#000000","width":4,"p":{"x":0,"y":0}}`],
  ['bad width 24.5', `{"t":"stroke.begin","room":"${ROOM}","track":"${TRACK}","id":"a","tool":"laser","color":"#000000","width":24.5,"p":{"x":0,"y":0}}`],
  ['ok width 1.5', `{"t":"stroke.begin","room":"${ROOM}","track":"${TRACK}","id":"a","tool":"laser","color":"#abcdef","width":1.5,"p":{"x":0,"y":0}}`],
  ['bad id slash', `{"t":"stroke.end","room":"${ROOM}","track":"${TRACK}","id":"a/b"}`],
  ['bad id 65', `{"t":"stroke.end","room":"${ROOM}","track":"${TRACK}","id":"${'a'.repeat(65)}"}`],
  ['ok id 64', `{"t":"stroke.end","room":"${ROOM}","track":"${TRACK}","id":"${'a'.repeat(64)}"}`],
  ['bad identity tab', `{"t":"grant.grant","room":"${ROOM}","track":"${TRACK}","identity":"bob\\t"}`],
  ['bad identity nbsp', `{"t":"grant.grant","room":"${ROOM}","track":"${TRACK}","identity":"\\u00a0bob"}`],
  ['bad identity bom', `{"t":"grant.grant","room":"${ROOM}","track":"${TRACK}","identity":"\\ufeffbob"}`],
  ['ok identity 128 utf16', `{"t":"grant.grant","room":"${ROOM}","track":"${TRACK}","identity":"${'é'.repeat(128)}"}`],
  ['bad identity 129 utf16', `{"t":"grant.grant","room":"${ROOM}","track":"${TRACK}","identity":"${'é'.repeat(129)}"}`],
  ['ok identity emoji 64 (128 units)', `{"t":"grant.grant","room":"${ROOM}","track":"${TRACK}","identity":"${'😀'.repeat(64)}"}`],
  ['bad identity emoji 65 (130 units)', `{"t":"grant.grant","room":"${ROOM}","track":"${TRACK}","identity":"${'😀'.repeat(65)}"}`],
  ['bad seq negative', `{"t":"snapshot","room":"${ROOM}","track":"${TRACK}","seq":-1,"part":0,"of":1,"strokes":[]}`],
  ['bad of 0', `{"t":"snapshot","room":"${ROOM}","track":"${TRACK}","seq":1,"part":0,"of":0,"strokes":[]}`],
  ['bad strokes not array', `{"t":"snapshot","room":"${ROOM}","track":"${TRACK}","seq":1,"part":0,"of":1,"strokes":{}}`],
  ['bad 65 identities', JSON.stringify({ t: 'grant.list', room: ROOM, track: TRACK, identities: Array.from({ length: 65 }, (_, i) => 'u' + i) })],
  ['ok 64 identities', JSON.stringify({ t: 'grant.list', room: ROOM, track: TRACK, identities: Array.from({ length: 64 }, (_, i) => 'u' + i) })],
  ['bad point 1.0000001', `{"t":"stroke.append","room":"${ROOM}","track":"${TRACK}","id":"a","pts":[{"x":1.0000001,"y":0}]}`],
  ['bad point array', `{"t":"stroke.append","room":"${ROOM}","track":"${TRACK}","id":"a","pts":[[0.5,0.5]]}`],
  ['bad track no pipe', `{"t":"grant.request","room":"${ROOM}","track":"abc"}`],
  ['bad track 193', `{"t":"grant.request","room":"${ROOM}","track":"a|${'x'.repeat(191)}"}`],
  ['ok track 192', `{"t":"grant.request","room":"${ROOM}","track":"a|${'x'.repeat(190)}"}`],
  ['bad root string', `"hello"`],
  ['bad root null', `null`],
  ['bad colour lower 3', `{"t":"stroke.begin","room":"${ROOM}","track":"${TRACK}","id":"a","tool":"laser","color":"#fff","width":4,"p":{"x":0,"y":0}}`],
  ['bad done string', `{"t":"snapshot","room":"${ROOM}","track":"${TRACK}","seq":1,"part":0,"of":1,"strokes":[{"id":"a","by":"bob","tool":"laser","color":"#000000","width":1,"points":[{"x":0,"y":0}],"done":"yes"}]}`],
];
for (const [label, s] of raw) {
  const d = decode(te.encode(s), ROOM);
  out.decoded.push({ label, payload: s, accepted: d !== null, reencoded: d ? td.decode(encode(d)) : null });
}

// Snapshot chunking of a big state, as desktop would send it.
// Same key order as desktop's snapshotOf (id, by, tool, color, width, points, done).
const big = Array.from({ length: 25 }, (_, i) => ({ id: `s${i}`, by: me, tool: 'laser' as const, color: '#25E0C8', width: 4,
  points: Array.from({ length: 50 }, (_, j) => ({ x: ((i * 13 + j * 7) % 1000) / 1000, y: ((i * 31 + j * 3) % 1000) / 1000 })), done: i % 2 === 0 }));
const parts = chunkSnapshot(ROOM, TRACK, 9, big, [me]);
out.snapshots.push({ label: 'big state', parts: parts.map(p => td.decode(encode(p))) });

// The desktop bug: a snapshot carrying a GRANTEE's stroke (namespaced store id) is rejected by desktop's own decoder.
annotationStore.reset();
applyRemote({ t: 'grant.list', room: ROOM, track: TRACK, identities: [me] } as AnnotMsg, TRACK.split('|')[0], 'owner-x');
annotationStore.setGrantList(TRACK, [me]);
applyRemote({ t: 'stroke.begin', room: ROOM, track: TRACK, id: 'abc-1-zz', tool: 'laser', color: '#25E0C8', width: 4, p: { x: 0.5, y: 0.5 } }, me, TRACK.split('|')[0]);
const ownerSnap = chunkSnapshot(ROOM, TRACK, 1, snapshotOf(TRACK), [me]);
out.desktopSnapshotBug = { wireStrokeIds: snapshotOf(TRACK).map(s => s.id), json: td.decode(encode(ownerSnap[0])), decodesOnDesktop: decode(encode(ownerSnap[0]), ROOM) !== null };
fs.writeFileSync(process.argv[2], JSON.stringify(out, null, 1));
console.log('wrote', process.argv[2], 'bug decodes on desktop:', out.desktopSnapshotBug.decodesOnDesktop, out.desktopSnapshotBug.wireStrokeIds);
