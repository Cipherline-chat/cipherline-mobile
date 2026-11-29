#!/usr/bin/env node
// Backup container oracle driven by the REAL desktop TypeScript.
//   gen  <outdir>                      write desktop-made v4 containers + expected values
//   read <file> <password> <userId>    open a file with desktop's reader, apply desktop's account check,
//                                       verify every record, print a JSON summary
// Run:  CIPHERLINE_MONOREPO=<monorepo checkout> node run.mjs backup-v4.mjs gen out/
import { DESKTOP } from './lib/helpers.mjs';
import { readFileSync, writeFileSync, mkdirSync } from 'node:fs';
import path from 'node:path';
import { pathToFileURL } from 'node:url';

const imp = (rel) => import(pathToFileURL(path.join(DESKTOP, 'src', rel)).href);
const bc = await imp('utils/backupContainer.ts');
const rec = await imp('services/backupRecords.ts');

const [, , mode, ...args] = process.argv;
const PASSWORD = process.env.BK_PASSWORD || 'correct horse battery staple 7!';
const USER = process.env.BK_USER || '11111111-1111-4111-8111-111111111111';

if (mode === 'gen') {
  const out = args[0];
  mkdirSync(out, { recursive: true });
  const history = {
    'cccccccc-cccc-4ccc-8ccc-cccccccccc01': [
      { id: 'm1', content: { type: 'text', text: 'hello from desktop' }, sender_user_id: USER, sender_device_id: 'dev-a', timestamp: '2026-09-30T23:59:59.000Z' },
      { id: 'm2', content: { type: 'text', text: 'second, october' }, sender_user_id: 'u2', sender_device_id: 'dev-b', timestamp: '2026-10-01T00:00:01.000Z', reactions: { '👍': [USER] } },
    ],
  };
  const channelHistory = {
    'dddddddd-dddd-4ddd-8ddd-dddddddddd01': [
      { id: 'c1', content: { type: 'text', text: 'channel message' }, sender_user_id: 'u2', sender_device_id: 'dev-b', timestamp: '2026-10-02T10:00:00.000Z', conversation_id: 'dddddddd-dddd-4ddd-8ddd-dddddddddd01' },
    ],
  };
  const meta = {
    version: 4, userId: USER, deviceId: 'dev-a',
    topics: [{ conversation_id: 'cccccccc-cccc-4ccc-8ccc-cccccccccc01', type: 'dm', title: 'bob', other_user_id: 'u2', created_at: '2026-09-01T00:00:00.000Z' }],
    userStatus: { status: 'dnd', text: 'busy' },
    pinnedMessages: { 'cccccccc-cccc-4ccc-8ccc-cccccccccc01': ['m1'] },
  };
  const specs1 = await rec.specsFromVault({ meta, history, channelHistory });
  const km = await bc.ContainerWriter.newKey(PASSWORD);
  const mem = new bc.MemoryContainer();
  const w1 = await bc.ContainerWriter.create(PASSWORD, mem, { keyMaterial: km });
  await rec.writeBackupRecords({ userId: USER, fingerprint: '', records: specs1, attachmentIds: [], attachmentSizeHints: {} }, { fresh: w1 });
  const fp1 = await rec.fingerprintFromSpecs(specs1);
  const f1 = await w1.finish({ userId: USER, fingerprint: fp1 });
  const gen1 = mem.bytes();
  writeFileSync(path.join(out, 'desktop-v4-gen1.enc'), gen1);

  // generation 2: one new message in October (changes ONE bucket), rest carried
  history['cccccccc-cccc-4ccc-8ccc-cccccccccc01'].push({ id: 'm3', content: { type: 'text', text: 'third, october' }, sender_user_id: USER, sender_device_id: 'dev-a', timestamp: '2026-10-05T10:00:00.000Z' });
  const specs2 = await rec.specsFromVault({ meta, history, channelHistory });
  const opened = await bc.openContainer(bc.memorySource(gen1), PASSWORD);
  const mem2 = new bc.MemoryContainer(gen1);
  const w2 = bc.ContainerWriter.resume(opened, mem2);
  const r2 = await rec.writeBackupRecords({ userId: USER, fingerprint: '', records: specs2, attachmentIds: [], attachmentSizeHints: {} }, { update: w2 });
  const f2 = await w2.finish({ userId: USER, fingerprint: await rec.fingerprintFromSpecs(specs2) });
  writeFileSync(path.join(out, 'desktop-v4-gen2.enc'), mem2.bytes());
  writeFileSync(path.join(out, 'desktop-v4.json'), JSON.stringify({
    password: PASSWORD, userId: USER,
    gen1: { index: f1.index, bytes: f1.bytes, deadBytes: f1.deadBytes },
    gen2: { index: f2.index, bytes: f2.bytes, deadBytes: f2.deadBytes, updated: r2.updatedRecords, carried: r2.carriedRecords },
    history: history, channelHistory, meta,
  }, null, 2));
  console.log('wrote', out, 'gen1 records', f1.index.records.map(r => r.id).join(','), 'gen2 updated', r2.updatedRecords, 'carried', r2.carriedRecords);
} else if (mode === 'genblobs') {
  // A desktop-shaped backup that carries every blob kind: an emoji (sealed .enc + key + library), a saved GIF,
  // an attachment (raw E2EE ciphertext, key in the message), a custom sound, and settings in `kv`.
  const out = args[0];
  mkdirSync(out, { recursive: true });
  const { createHash, webcrypto, randomBytes } = await import('node:crypto');
  const png = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==', 'base64');
  const seal = async (plain) => { const key = randomBytes(32); const iv = randomBytes(12);
    const k = await webcrypto.subtle.importKey('raw', key, 'AES-GCM', false, ['encrypt']);
    const ct = Buffer.from(await webcrypto.subtle.encrypt({ name: 'AES-GCM', iv }, k, plain));
    return { key: key.toString('base64'), sealed: Buffer.concat([iv, ct]), iv }; };
  const emojiId = 'p_' + createHash('sha256').update(png).digest('hex').slice(0, 32);
  const e = await seal(png);
  const g = await seal(png);
  const gifId = 'gif-backup-1';
  const att = await seal(png);
  const attId = 'att-backup-1';
  const now = Date.now();
  const history = { 'cccccccc-cccc-4ccc-8ccc-cccccccccc01': [
    { id: 'm1', content: { type: 'text', text: 'hello from desktop', client_msg_id: 'm1' }, sender_user_id: 'u2', sender_device_id: 'dev-b', timestamp: '2026-10-01T10:00:00.000Z' },
    { id: 'm2', content: { type: 'attachment', client_msg_id: 'm2', attachment_id: attId, filename: 'pixel.png', mime: 'image/png', byte_size: png.length, file_key_b64: att.key, file_nonce_b64: att.iv.toString('base64'), enc_alg: 'aes256gcm', chunk_size: 0 }, sender_user_id: 'u2', sender_device_id: 'dev-b', timestamp: '2026-10-02T10:00:00.000Z' } ] };
  const meta = {
    version: 4, userId: USER, deviceId: 'dev-a',
    topics: [{ conversation_id: 'cccccccc-cccc-4ccc-8ccc-cccccccccc01', type: 'dm', title: 'bob', other_user_id: 'u2', created_at: '2026-09-01T00:00:00.000Z' }],
    kv: { 'cipherline_notif_global_prefs_{uid}': JSON.stringify({ desktop_notifications_enabled: true, sounds_enabled: false, master_volume: 0.3, keywords: ['lunch'], show_preview: 'hidden' }),
          'cipherline_privacy_settings': JSON.stringify({ showTypingIndicators: false, imageAutoLoad: 'never' }) },
    voiceSettings: { noiseSuppression: true, noiseSuppressionMode: 'strong', micVolume: 150 },
    gifFavorites: [{ id: gifId, source: 'local', fileName: 'pixel.png', mimeType: 'image/png', addedAt: now, label: 'pixel' }], gifKeys: { [gifId]: g.key }, gifLedger: {},
    emojiLibrary: { entries: [{ id: emojiId, name: 'pixel', mime: 'image/png', animated: false, size: png.length, order: 1, at: now, addedAt: now }], tombstones: {} },
    emojiIndex: { [emojiId]: { s: png.length, m: 'image/png', a: 0, n: 'pixel' } }, emojiKeys: { [emojiId]: e.key },
  };
  const loaders = { gif: async () => new Uint8Array(g.sealed), emoji: async () => new Uint8Array(e.sealed), attachment: async () => new Uint8Array(att.sealed.subarray(12)), sound: async () => new Uint8Array(Buffer.from('RIFF....WAVEfake')) };
  const specs = await rec.specsFromVault({ meta, history, channelHistory: {}, gifIds: [gifId], emojiIds: [emojiId], attachmentIds: [attId], sounds: [{ name: 'ding.wav', file: 'ding.wav' }], loaders });
  const mem = new bc.MemoryContainer();
  const w = await bc.ContainerWriter.create(PASSWORD, mem);
  await rec.writeBackupRecords({ userId: USER, fingerprint: '', records: specs, attachmentIds: [attId], attachmentSizeHints: {} }, { fresh: w });
  const f = await w.finish({ userId: USER, fingerprint: await rec.fingerprintFromSpecs(specs) });
  writeFileSync(path.join(out, 'desktop-blobs.enc'), mem.bytes());
  console.log('wrote blobs backup', f.index.records.map(r => r.id).join(','));
} else if (mode === 'read') {
  const [file, password, userId] = args;
  const bytes = new Uint8Array(readFileSync(file));
  const c = await bc.openContainer(bc.memorySource(bytes), password);
  const summary = { version: c.version, userId: c.index.userId, generation: c.index.generation, records: {} };
  if (c.index.userId !== userId) { console.log(JSON.stringify({ ...summary, rejected: 'different account' })); process.exit(3); }
  for (const r of c.index.records) {
    const b = await c.readBytes(r.id); // verifies AAD + sealed hash
    summary.records[r.id] = r.id.startsWith('meta') || r.id.startsWith('dm:') || r.id.startsWith('ch:') ? JSON.parse(new TextDecoder().decode(b)) : { bytes: b.length };
  }
  console.log(JSON.stringify(summary));
} else { console.error('usage'); process.exit(1); }
