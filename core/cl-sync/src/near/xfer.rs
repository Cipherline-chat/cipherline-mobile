//! The transfer adapters (contract section 6 / 10) between `cl_near::transfer` and the backup record plan.
//!
//! * **Sender**: [`Prepared`] builds the SAME records the backup writer builds (`backup::plan`: `meta`, `dm:<conv>:<YYYY-MM>`,
//!   `ch:<channel>:<YYYY-MM>`, `gif:` / `emoji:` / `sound:` blobs, attachments) and hashes them, so the total size is known before
//!   anything is sent. An attachment is split into parts of at most 16 MiB (`att:<id>:<n>:<m>`), so a dropped connection costs one
//!   part, not a multi-gigabyte restart. **Contract 11.15:** once `K_xfer` exists, [`Prepared::source`] plans a backup container v4
//!   under that RAW 32-byte key (`cl_crypto::backup_v4`, transfer profile): the transfer's records are `cl4:header`, `cl4:index`, then
//!   one sealed container frame per logical record, in that order; concatenated in container order they ARE a valid container.
//!   Nothing about the key is sent.
//! * **Receiver**: records land durably, one file each (the sealed frames, as sent), with a progress file
//!   (`cl_near::transfer::FileStore`) and `K_xfer` kept in the device store next to it, so a killed app can still apply what it holds.
//!   When `done` is acknowledged, [`apply`] opens the spooled frames as a container ([`SpoolSource`]) and merges everything through
//!   the existing account-bound path (`history_vault::import_vault`, one transaction), writes attachment parts out as the media cache,
//!   and finishes exactly like a backup restore (`restore_finish`). The key and the spool are wiped on completion, discard or expiry.
use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use cl_near::conn::{Conn, ConnConfig};
use cl_crypto::backup_container::{ByteSource, ContainerError};
use cl_crypto::backup_v4::{open_v4_raw, seal_record_frame, OpenedV4, XferLayout, XferRecordFacts};
use cl_near::transfer::{self, FileRecordSink, FileStore, Manifest, PersistedState, Progress, RecordMeta, RecordSource, ReceiverStore, TransferOptions, TransferOpts};
use cl_near::NearError;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::backup::plan::{merge_buckets, plan_from_vault, Source};
use crate::backup::restore::BlobSink;
use crate::engine::Engine;
use crate::history_vault::{export_vault, import_vault, ExportError};
use crate::{Result, SyncError};

use super::prox::LanReady;
use super::{Ctx, DoneSummary, NResult, Paused, Phase, TransferProgress};

fn st(m: impl Into<String>) -> SyncError { SyncError::State(m.into()) }
fn hexs(b: &[u8]) -> String { cl_crypto::encoding::hex(b) }
fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 { return None; }
    (0..s.len() / 2).map(|i| u8::from_str_radix(s.get(2 * i..2 * i + 2)?, 16).ok()).collect()
}

/// Container version of the records (`cl_crypto::backup_v4`).
pub const CONTAINER_VERSION: u32 = 4;

/// The transfer unit (contract 11.15 as the desktop host implements it): a part of at most `part_bytes` (16 MiB) of ONE backup container v4
/// file under the raw key. Manifest ids are `part:<number, 6 digits>`; the manifest lists them in SEND order: the parts holding the header,
/// then the parts holding the index, then the rest. The record ids inside the container are the ordinary backup ones.
pub fn part_id(n: u64) -> String { format!("part:{n:06}") }

/// The part number an id names (`part:000007` -> 7).
pub fn part_number(id: &str) -> Option<u64> { id.strip_prefix("part:")?.parse().ok() }

#[derive(Clone)]
enum Rec {
    Bytes(Arc<Vec<u8>>),
    Part { path: PathBuf, start: u64, len: u64 },
}

#[derive(Clone)]
struct Item {
    /// `sha256` is over the PLAINTEXT (it goes into the container index); the manifest's hash is over the sealed frame.
    meta: RecordMeta,
    rec: Rec,
    attachment: bool,
}

/// Everything the sender could send, hashed. Built once per approval sheet (blocking: reads and hashes attachment files).
/// The key-dependent part (sealing) happens in [`Prepared::source`], once `K_xfer` exists.
#[derive(Clone)]
pub struct Prepared {
    items: Vec<Item>,
    pub total_bytes: u64,
    /// Without attachment parts.
    pub text_bytes: u64,
    pub record_count: u32,
    /// History messages in the transfer (direct and channel), for the approval sheet.
    pub messages: u32,
    /// Distinct attachments that would be included, and their total bytes.
    pub attachments: u32,
    pub attachment_bytes: u64,
    sender_device: String,
    user_id: String,
    salt: [u8; 16],
    created_at: String,
}

/// Messages in the vault JSON: every array element under `history` / `channelHistory` (conversation -> messages).
fn count_messages(vault: &[u8]) -> u32 {
    fn n(v: &Value) -> u32 {
        match v { Value::Array(a) => a.len() as u32, Value::Object(o) => o.values().map(n).sum(), _ => 0 }
    }
    let Ok(v) = serde_json::from_slice::<Value>(vault) else { return 0 };
    ["history", "channelHistory"].iter().filter_map(|k| v.get(k)).map(n).sum()
}

fn hash_file_part(path: &Path, start: u64, len: u64) -> std::io::Result<String> {
    let mut f = std::fs::File::open(path)?;
    f.seek(SeekFrom::Start(start))?;
    let mut h = Sha256::new();
    let mut left = len;
    let mut buf = vec![0u8; 256 * 1024];
    while left > 0 {
        let take = left.min(buf.len() as u64) as usize;
        let n = f.read(&mut buf[..take])?;
        if n == 0 { return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "file shrank")); }
        h.update(&buf[..n]);
        left -= n as u64;
    }
    Ok(hexs(&h.finalize()))
}

/// `att:<id>` for an attachment that fits one record (what the desktop writes), else `att:<id>:<n>:<m>` (1-based part n of m).
pub fn att_part_id(att_id: &str, n: u32, m: u32) -> String { if m == 1 { format!("att:{att_id}") } else { format!("att:{att_id}:{n}:{m}") } }

fn parse_att_part(id: &str) -> Option<(&str, u32, u32)> {
    let rest = id.strip_prefix("att:")?;
    if !rest.is_empty() && !rest.contains(':') && rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') { return Some((rest, 1, 1)); }
    let mut it = rest.rsplitn(3, ':');
    let m: u32 = it.next()?.parse().ok()?;
    let n: u32 = it.next()?.parse().ok()?;
    let aid = it.next()?;
    (n >= 1 && n <= m && !aid.is_empty() && aid.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')).then_some((aid, n, m))
}

impl Engine {
    /// Build and hash the records for a transfer (blocking). `part_bytes` caps one attachment record.
    pub(crate) fn near_prepare(&self, part_bytes: u64) -> Result<Prepared> {
        let (Some(me), Some(device)) = (self.user_id(), self.device_id()) else { return Err(st("Sign in first.")) };
        let exported = {
            let s = self.store.lock().unwrap();
            export_vault(s.conn(), &me, &device, None, cl_net::api::now_ms()).map_err(|e| match e {
                ExportError::TooLarge => st("There is too much history to transfer in one go yet."),
                ExportError::Store(se) => SyncError::Store(se),
            })?
        };
        let (extra, blobs) = self.backup_extras();
        let messages = count_messages(&exported.plaintext);
        let plan = plan_from_vault(&exported.plaintext, &me, Some(&Value::Object(extra).to_string())).map_err(|e| st(e.to_string()))?;
        drop(exported);
        let mut items: Vec<Item> = vec![];
        for spec in &plan.specs {
            let Source::Bytes(b) = &spec.source else { continue };
            items.push(Item { meta: RecordMeta { id: spec.id.clone(), bytes: b.len() as u64, sha256: hexs(&Sha256::digest(b)), optional: false }, rec: Rec::Bytes(Arc::new(b.clone())), attachment: false });
        }
        for (id, path) in blobs {
            let Ok(md) = std::fs::metadata(&path) else { continue };
            if md.len() == 0 { continue; }
            let Ok(bytes) = std::fs::read(&path) else { continue };
            items.push(Item { meta: RecordMeta { id, bytes: bytes.len() as u64, sha256: hexs(&Sha256::digest(&bytes)), optional: false }, rec: Rec::Bytes(Arc::new(bytes)), attachment: false });
        }
        for (aid, _size) in &plan.attachments {
            let Some(path) = self.media_path(aid).filter(|p| p.is_file()) else { continue };
            let Ok(len) = std::fs::metadata(&path).map(|m| m.len()) else { continue };
            if len == 0 { continue; }
            let m = len.div_ceil(part_bytes.max(1)) as u32;
            for n in 1..=m {
                let (start, plen) = ((u64::from(n) - 1) * part_bytes, part_bytes.min(len - (u64::from(n) - 1) * part_bytes));
                let Ok(sha) = hash_file_part(&path, start, plen) else { break };
                items.push(Item { meta: RecordMeta { id: att_part_id(aid, n, m), bytes: plen, sha256: sha, optional: true }, rec: Rec::Part { path: path.clone(), start, len: plen }, attachment: true });
            }
        }
        let attachment_bytes: u64 = items.iter().filter(|i| i.attachment).map(|i| i.meta.bytes).sum();
        let attachments = items.iter().filter(|i| i.attachment).filter_map(|i| parse_att_part(&i.meta.id)).map(|(a, _, _)| a).collect::<std::collections::BTreeSet<_>>().len() as u32;
        let total: u64 = items.iter().map(|i| i.meta.bytes).sum();
        let text: u64 = items.iter().filter(|i| !i.attachment).map(|i| i.meta.bytes).sum();
        let mut salt = [0u8; 16];
        rand_core::RngCore::fill_bytes(&mut rand_core::OsRng, &mut salt);
        Ok(Prepared { record_count: items.len() as u32, messages, attachments, attachment_bytes, total_bytes: total, text_bytes: text, items, sender_device: device, user_id: me, salt, created_at: crate::link::iso_now() })
    }
}

/// What an unsolicited offer's sheet needs, WITHOUT sealing anything: counts and sizes only (L3, security round). Nothing is hashed, no
/// attachment file is read (only its length is looked at), and nothing of the export is kept after the counts are taken.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Estimate { pub record_count: u32, pub messages: u32, pub attachments: u32, pub attachment_bytes: u64, pub total_bytes: u64, pub text_bytes: u64 }

impl Engine {
    /// The counts `near_prepare` would produce, from the same export but with no hashing and no attachment reads (blocking).
    pub(crate) fn near_estimate(&self, part_bytes: u64) -> Result<Estimate> {
        let (Some(me), Some(device)) = (self.user_id(), self.device_id()) else { return Err(st("Sign in first.")) };
        let exported = {
            let s = self.store.lock().unwrap();
            export_vault(s.conn(), &me, &device, None, cl_net::api::now_ms()).map_err(|e| match e {
                ExportError::TooLarge => st("There is too much history to transfer in one go yet."),
                ExportError::Store(se) => SyncError::Store(se),
            })?
        };
        let (extra, blobs) = self.backup_extras();
        let messages = count_messages(&exported.plaintext);
        let plan = plan_from_vault(&exported.plaintext, &me, Some(&Value::Object(extra).to_string())).map_err(|e| st(e.to_string()))?;
        drop(exported);
        let mut e = Estimate { messages, ..Default::default() };
        for spec in &plan.specs {
            if let Source::Bytes(b) = &spec.source { e.record_count += 1; e.text_bytes += b.len() as u64; }
        }
        for (_, path) in blobs {
            let Ok(md) = std::fs::metadata(&path) else { continue };
            if md.len() == 0 { continue; }
            e.record_count += 1;
            e.text_bytes += md.len();
        }
        for (aid, _size) in &plan.attachments {
            let Some(path) = self.media_path(aid).filter(|p| p.is_file()) else { continue };
            let Ok(len) = std::fs::metadata(&path).map(|m| m.len()) else { continue };
            if len == 0 { continue; }
            e.attachments += 1;
            e.attachment_bytes += len;
            e.record_count += len.div_ceil(part_bytes.max(1)) as u32;
        }
        e.total_bytes = e.text_bytes + e.attachment_bytes;
        Ok(e)
    }
}

impl Item {
    /// The record's plaintext bytes (reads the attachment part from disk).
    fn plaintext(&self) -> std::io::Result<std::borrow::Cow<'_, [u8]>> {
        match &self.rec {
            Rec::Bytes(b) => Ok(std::borrow::Cow::Borrowed(b.as_slice())),
            Rec::Part { path, start, len } => {
                let mut f = std::fs::File::open(path)?;
                f.seek(SeekFrom::Start(*start))?;
                let mut v = vec![0u8; *len as usize];
                f.read_exact(&mut v)?;
                Ok(std::borrow::Cow::Owned(v))
            }
        }
    }
}

impl Prepared {
    /// Plan the container under the raw key `xfer_key` (contract 11.15) and hash every part of it for the manifest. The container is
    /// virtual: nothing is written to disk, each record is sealed on demand (deterministic IV, so the bytes are the same every time).
    /// Blocking: it reads and seals every attachment once, one record in memory at a time. Call it from `spawn_blocking`.
    pub fn source_blocking(&self, include_attachments: bool, xfer_key: &[u8; 32], part: u64) -> NResult<PlanSource> {
        let part = part.max(64);
        let items: Vec<Item> = self.items.iter().filter(|i| include_attachments || !i.attachment).cloned().collect();
        let facts: Vec<XferRecordFacts> = items.iter().map(|i| XferRecordFacts { id: i.meta.id.clone(), size: i.meta.bytes, hash: i.meta.sha256.clone() }).collect();
        let layout = XferLayout::plan(xfer_key, self.salt, &self.user_id, &self.created_at, "near-transfer", &facts).map_err(|e| NearError::Storage(e.to_string()))?;
        let total = layout.total;
        let parts = total.div_ceil(part).max(1);
        // hash the container part by part by streaming it once (header, every frame, index)
        let mut hashes: Vec<(u64, String)> = Vec::with_capacity(parts as usize);
        {
            let (mut h, mut cur) = (Sha256::new(), 0u64);
            let mut feed = |mut b: &[u8]| {
                while !b.is_empty() {
                    let take = ((part - cur) as usize).min(b.len());
                    h.update(&b[..take]);
                    cur += take as u64;
                    b = &b[take..];
                    if cur == part { hashes.push((cur, hexs(&std::mem::take(&mut h).finalize()))); cur = 0; }
                }
            };
            feed(&layout.header);
            for i in &items {
                let plain = i.plaintext().map_err(|e| NearError::Storage(format!("source: {e}")))?;
                feed(&seal_record_frame(xfer_key, &i.meta.id, &plain));
            }
            feed(&layout.index_frame);
            if cur > 0 { hashes.push((cur, hexs(&h.finalize()))); }
        }
        // send order: the part(s) holding the header (part 0), those holding the index, then the rest
        let first_index_part = layout.index_offset / part;
        let mut order: Vec<u64> = vec![0];
        order.extend((first_index_part..parts).filter(|p| *p != 0));
        order.extend(1..first_index_part.min(parts));
        let metas: Vec<RecordMeta> = order.iter().map(|n| RecordMeta { id: part_id(*n), bytes: hashes[*n as usize].0, sha256: hashes[*n as usize].1.clone(), optional: false }).collect();
        let manifest = Manifest::new(CONTAINER_VERSION, metas, TransferOptions { include_attachments, range_from: None, range_to: None }, &self.sender_device)?;
        let mut offsets = Vec::with_capacity(items.len());
        offsets.extend(layout.offsets.iter().copied());
        Ok(PlanSource { manifest, items, header: layout.header, index_frame: layout.index_frame, index_offset: layout.index_offset, offsets, part, order, key: zeroize::Zeroizing::new(*xfer_key), cache: None })
    }

    /// [`Self::source_blocking`] on the blocking pool.
    pub async fn source(&self, include_attachments: bool, xfer_key: [u8; 32], part: u64) -> NResult<PlanSource> {
        let me = self.clone();
        tokio::task::spawn_blocking(move || me.source_blocking(include_attachments, &xfer_key, part)).await.map_err(|_| NearError::Storage("the transfer could not be prepared".into()))?
    }
}

pub struct PlanSource {
    manifest: Manifest,
    items: Vec<Item>,
    header: Vec<u8>,
    index_frame: Vec<u8>,
    index_offset: u64,
    /// Container offset of each item's frame.
    offsets: Vec<u64>,
    part: u64,
    /// Manifest position -> part number.
    order: Vec<u64>,
    key: zeroize::Zeroizing<[u8; 32]>,
    /// The sealed frame being read (deterministic, so re-sealing after a reconnect gives the identical bytes).
    cache: Option<(usize, Vec<u8>)>,
}

impl PlanSource {
    fn frame(&mut self, i: usize) -> std::io::Result<&Vec<u8>> {
        if self.cache.as_ref().map(|(k, _)| *k) != Some(i) {
            let plain = self.items[i].plaintext()?;
            self.cache = Some((i, seal_record_frame(&self.key, &self.items[i].meta.id, &plain)));
        }
        Ok(&self.cache.as_ref().expect("just set").1)
    }

    /// Append container bytes `[start, start + len)` to `out`.
    fn container_read(&mut self, start: u64, len: u64, out: &mut Vec<u8>) -> std::io::Result<()> {
        let end = start + len;
        let mut at = start;
        while at < end {
            if at < self.header.len() as u64 {
                let upto = end.min(self.header.len() as u64);
                out.extend_from_slice(&self.header[at as usize..upto as usize]);
                at = upto;
            } else if at >= self.index_offset {
                let upto = end.min(self.index_offset + self.index_frame.len() as u64);
                out.extend_from_slice(&self.index_frame[(at - self.index_offset) as usize..(upto - self.index_offset) as usize]);
                at = upto;
            } else {
                // the item whose frame holds `at`
                let i = self.offsets.partition_point(|o| *o <= at) - 1;
                let fstart = self.offsets[i];
                let frame = self.frame(i)?;
                let upto = end.min(fstart + frame.len() as u64);
                out.extend_from_slice(&frame[(at - fstart) as usize..(upto - fstart) as usize]);
                at = upto;
            }
        }
        Ok(())
    }
}

impl RecordSource for PlanSource {
    fn manifest(&self) -> &Manifest { &self.manifest }
    fn read_chunk(&mut self, index: u32, offset: u64, max: usize, out: &mut Vec<u8>) -> std::io::Result<()> {
        let meta = self.manifest.records.get(index as usize).ok_or_else(|| std::io::Error::other("no such record"))?;
        if offset >= meta.bytes { return Ok(()); }
        let n = (meta.bytes - offset).min(max as u64);
        let number = *self.order.get(index as usize).ok_or_else(|| std::io::Error::other("no such record"))?;
        self.container_read(number * self.part + offset, n, out)
    }
}

// ── the receiver's durable spool ────────────────────────────────────────────────────────────

const KEY_META: &str = "near_xfer_key";
const PAUSED_META: &str = "near_xfer_paused";

/// The receiver's durable spool: one file per record (the sealed frames), a progress file, and `K_xfer` in the device store.
pub struct Spool {
    pub dir: PathBuf,
    engine: Arc<Engine>,
}

impl Spool {
    /// A handle on the spool directory (no I/O).
    pub fn at(engine: &Arc<Engine>, dir: PathBuf) -> Self { Self { dir, engine: engine.clone() } }
    pub fn open(engine: &Arc<Engine>, dir: PathBuf) -> std::io::Result<Self> {
        std::fs::create_dir_all(dir.join("rec"))?;
        Ok(Self::at(engine, dir))
    }
    pub fn sink(&self) -> std::io::Result<FileRecordSink> { FileRecordSink::new(self.dir.join("rec")) }
    pub fn store(&self) -> FileStore { FileStore::new(self.dir.join("progress.json")) }

    /// `K_xfer` of the session this spool belongs to (kept in the device store, never next to the files).
    fn key(&self) -> Option<zeroize::Zeroizing<[u8; 32]>> {
        let hex = self.engine.meta(KEY_META).ok().flatten()?;
        let raw = unhex(&hex)?;
        <[u8; 32]>::try_from(raw.as_slice()).ok().map(zeroize::Zeroizing::new)
    }

    /// A connection of session key `key` is about to deliver records. A spool sealed under another session's key can never resume
    /// (the new sender's frames differ), so it is wiped first; then the key is persisted BEFORE any record is committed.
    pub fn begin(&self, key: &[u8; 32]) -> std::io::Result<()> {
        let same = self.key().is_some_and(|k| *k == *key);
        if !same {
            let _ = std::fs::remove_dir_all(&self.dir);
            std::fs::create_dir_all(self.dir.join("rec"))?;
            let hex = hexs(key);
            self.engine.with_store(|s| cl_store::repo::meta_set(s.conn(), KEY_META, &hex)).map_err(|e| std::io::Error::other(e.to_string()))?;
        }
        Ok(())
    }

    /// Verified parts are held and, through them, the container opens and its settings record reads: "Keep what arrived" can apply something.
    pub fn keepable(&self) -> Option<TransferProgress> {
        let p: PersistedState = self.store().load().ok().flatten()?;
        let key = self.key()?;
        let src = SpoolSource::new(&p.manifest, self.dir.join("rec"), &p.received).ok()?;
        let opened = open_v4_raw(&src, &key).ok()?;
        opened.read_bytes(&src, "meta").ok()?;
        self.progress()
    }

    /// Wipe the spool and the key: completion, discard or expiry.
    pub fn clear(&self) {
        let _ = std::fs::remove_dir_all(&self.dir);
        self.engine.with_store(|s| { let _ = cl_store::repo::meta_delete(s.conn(), KEY_META); let _ = cl_store::repo::meta_delete(s.conn(), PAUSED_META); });
    }

    /// Wipe the spool and the key when nothing has touched them for `ttl` (a transfer nobody came back to), or when a key is left with no
    /// spool at all. Returns whether it wiped.
    pub fn expire_if_stale(&self, ttl: Duration) -> bool {
        let age = std::fs::metadata(self.dir.join("progress.json")).or_else(|_| std::fs::metadata(&self.dir)).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        let stale = match age { Some(a) => a >= ttl, None => self.key().is_some() };
        if stale && (age.is_some() || self.key().is_some()) { self.clear(); }
        stale
    }

    /// The persisted paused flag (contract 11.9): survives a restart so the UI can tell paused from interrupted.
    pub fn paused(&self) -> bool { self.engine.meta(PAUSED_META).ok().flatten().is_some() }

    /// What an interrupted or paused incoming transfer already holds (for a "paused, resume" row in Settings), or `None`.
    /// The container's two fixed records are not counted.
    pub fn progress(&self) -> Option<TransferProgress> {
        let p: PersistedState = self.store().load().ok().flatten()?;
        let done: u64 = p.received.iter().filter_map(|i| p.manifest.records.get(*i as usize)).map(|r| r.bytes).sum();
        Some(TransferProgress { sending: false, bytes_done: done, bytes_total: p.manifest.total_bytes, records_done: p.received.len() as u32, records_total: p.manifest.record_count, reconnecting: false, paused: self.paused() })
    }
}

impl Engine {
    /// The spool directory of the (single) incoming transfer slot.
    pub(crate) fn near_spool_dir(&self, work_dir: &Option<PathBuf>) -> PathBuf {
        let base = work_dir.clone().or_else(|| self.cfg.media_dir.as_ref().and_then(|m| m.parent().map(|p| p.join("near_xfer")))).unwrap_or_else(|| std::env::temp_dir().join("cipherline-near-xfer"));
        base.join("incoming")
    }

    /// The incoming-transfer spool for the configured work directory.
    pub(crate) fn near_spool(&self) -> Spool {
        let work = self.near.configured.lock().unwrap().as_ref().and_then(|(_, c)| c.work_dir.clone());
        Spool::at(&self.arc(), self.near_spool_dir(&work))
    }

    /// Contract 11.15: the key and the spool do not outlive `NearTuning::spool_ttl` (called at app start and whenever the spool is read).
    pub(crate) fn near_expire_spool(&self) {
        let ttl = self.near.configured.lock().unwrap().as_ref().map(|(_, c)| c.tune.spool_ttl).unwrap_or(Duration::from_secs(24 * 3600));
        self.near_spool().expire_if_stale(ttl);
    }

    /// Tests: the manifest of the spool on disk.
    #[cfg(test)]
    pub(crate) fn near_spool_state(&self) -> Option<(Manifest, Vec<u32>)> { self.near_spool().store().load().ok().flatten().map(|p| (p.manifest, p.received)) }

    /// Persist (or clear) the paused flag on either side of a transfer.
    pub(crate) fn near_set_paused(&self, on: bool) {
        self.with_store(|s| { let _ = if on { cl_store::repo::meta_set(s.conn(), PAUSED_META, "1") } else { cl_store::repo::meta_delete(s.conn(), PAUSED_META) }; });
    }
}

/// The spooled parts seen as the container file they form: part `n` of the manifest sits at `n * part`. A part that has not arrived (or is
/// not in `held`) reads as an error, so a partial spool opens and yields every record that lies fully inside the parts it holds.
pub struct SpoolSource {
    rec_dir: PathBuf,
    part: u64,
    total: u64,
    /// Part number -> manifest index, for the parts that are held.
    held: BTreeMap<u64, usize>,
}

impl SpoolSource {
    pub fn new(manifest: &Manifest, rec_dir: PathBuf, held: &[u32]) -> std::result::Result<Self, String> {
        let bad = || "This transfer is not in a format this version understands.".to_owned();
        let r = &manifest.records;
        let part = r.iter().map(|m| m.bytes).max().ok_or_else(bad)?;
        let mut by_number: BTreeMap<u64, usize> = BTreeMap::new();
        for (i, m) in r.iter().enumerate() { if by_number.insert(part_number(&m.id).ok_or_else(bad)?, i).is_some() { return Err(bad()); } }
        // numbers 0..n-1, every part full-size except the last
        let n = by_number.len() as u64;
        if by_number.keys().copied().ne(0..n) || part == 0 { return Err(bad()); }
        for (num, i) in &by_number { if r[*i].bytes != part && *num != n - 1 { return Err(bad()); } }
        let held = held.iter().filter_map(|i| r.get(*i as usize).and_then(|m| part_number(&m.id)).map(|num| (num, by_number[&num]))).collect();
        Ok(Self { rec_dir, part, total: manifest.total_bytes, held })
    }
}

impl SpoolSource {
    /// Every part that the byte range touches is held.
    pub fn covers(&self, offset: u64, len: u64) -> bool {
        len > 0 && (offset / self.part..=(offset + len - 1) / self.part).all(|n| self.held.contains_key(&n))
    }
}

impl ByteSource for SpoolSource {
    fn size(&self) -> std::result::Result<u64, ContainerError> { Ok(self.total) }
    fn read(&self, offset: u64, len: usize) -> std::result::Result<Vec<u8>, ContainerError> {
        let end = offset.checked_add(len as u64).filter(|e| *e <= self.total).ok_or_else(|| ContainerError::InvalidInput("Read is out of range".into()))?;
        let mut out = Vec::with_capacity(len);
        let mut at = offset;
        while at < end {
            let num = at / self.part;
            let idx = self.held.get(&num).ok_or_else(|| ContainerError::Io("part not held".into()))?;
            let mut f = std::fs::File::open(self.rec_dir.join(format!("{idx}.rec"))).map_err(|x| ContainerError::Io(format!("part not held: {x}")))?;
            let within = at - num * self.part;
            let upto = end.min((num + 1) * self.part);
            f.seek(SeekFrom::Start(within)).map_err(|x| ContainerError::Io(x.to_string()))?;
            let start = out.len();
            out.resize(start + (upto - at) as usize, 0);
            f.read_exact(&mut out[start..]).map_err(|x| ContainerError::Io(x.to_string()))?;
            at = upto;
        }
        Ok(out)
    }
}

// ── running a transfer with reconnects, pauses and resumes ─────────────────────────────────

fn retryable(e: &NearError) -> bool {
    matches!(e, NearError::Io(_) | NearError::Timeout(_) | NearError::Transport(_) | NearError::Tls(_) | NearError::PeerAbort(_) | NearError::HashMismatch(_) | NearError::ManifestChanged)
}

/// Pause / resume from the session task (the person's command) into the transfer loop (contract 11.9). One per transfer.
#[derive(Clone, Default)]
pub(crate) struct PauseCtl(Arc<PauseInner>);

#[derive(Default)]
struct PauseInner {
    wanted: std::sync::atomic::AtomicBool,
    notify: tokio::sync::Notify,
    current: std::sync::Mutex<Option<transfer::CancelToken>>,
}

impl PauseCtl {
    /// Ask for a pause: the running connection sends `abort { reason: "paused" }` and closes; the loop waits for [`Self::resume`].
    pub fn pause(&self) {
        self.0.wanted.store(true, std::sync::atomic::Ordering::SeqCst);
        if let Some(t) = self.0.current.lock().unwrap().as_ref() { t.pause(); }
        self.0.notify.notify_waiters();
    }
    pub fn resume(&self) {
        self.0.wanted.store(false, std::sync::atomic::Ordering::SeqCst);
        self.0.notify.notify_waiters();
    }
    fn wanted(&self) -> bool { self.0.wanted.load(std::sync::atomic::Ordering::SeqCst) }
    fn attach(&self, t: &transfer::CancelToken) {
        *self.0.current.lock().unwrap() = Some(t.clone());
        if self.wanted() { t.pause(); }
    }
    async fn until_resumed(&self) {
        loop {
            let n = self.0.notify.notified();
            tokio::pin!(n);
            n.as_mut().enable();
            if !self.wanted() { return; }
            n.await;
        }
    }
    async fn until_wanted(&self) {
        loop {
            let n = self.0.notify.notified();
            tokio::pin!(n);
            n.as_mut().enable();
            if self.wanted() { return; }
            n.await;
        }
    }
}

/// Forward the session-wide cancel into one connection's token for as long as the guard lives.
struct Forward(tokio::task::JoinHandle<()>);
impl Forward {
    fn new(session: &transfer::CancelToken, attempt: &transfer::CancelToken) -> Self {
        let (s, a) = (session.clone(), attempt.clone());
        Self(tokio::spawn(async move { s.cancelled().await; a.cancel(); }))
    }
}
impl Drop for Forward { fn drop(&mut self) { self.0.abort(); } }

fn progress_fn(ctx: &Ctx, sending: bool) -> Arc<dyn Fn(Progress) + Send + Sync> {
    let ctx = ctx.clone();
    let last = std::sync::Mutex::new(std::time::Instant::now() - Duration::from_secs(1));
    Arc::new(move |p: Progress| {
        let done = p.records_done == p.records_total;
        {
            let mut l = last.lock().unwrap();
            if !done && l.elapsed() < Duration::from_millis(100) { return; }
            *l = std::time::Instant::now();
        }
        let (rd, rt) = (p.records_done, p.records_total);
        ctx.publish(move |s| {
            if s.phase == Phase::TransferPaused && s.paused.is_none() { s.phase = Phase::Transferring; }
            s.paused = None;
            s.transfer = Some(TransferProgress { sending, bytes_done: p.bytes_done, bytes_total: p.bytes_total, records_done: rd, records_total: rt, reconnecting: false, paused: false });
        });
    })
}

fn set_reconnecting(ctx: &Ctx, on: bool) {
    ctx.publish(move |s| { if let Some(t) = s.transfer.as_mut() { t.reconnecting = on; } if on && s.phase == Phase::Transferring { s.phase = Phase::TransferPaused; } });
}

/// The transfer is paused (by this side or by the peer): persist the flag and say so.
fn announce_pause(ctx: &Ctx, by: Paused) {
    ctx.engine.near_set_paused(true);
    // The phase only moves while the transfer IS the screen; on the new device it can still be waiting for the account confirmation,
    // so consumers read `paused` (set in every phase), not just the phase.
    ctx.publish(move |s| { if s.phase == Phase::Transferring { s.phase = Phase::TransferPaused; } s.paused = Some(by); if let Some(t) = s.transfer.as_mut() { t.reconnecting = false; t.paused = true; } });
}

fn announce_resume(ctx: &Ctx) {
    ctx.engine.near_set_paused(false);
    ctx.publish(move |s| { if s.phase == Phase::TransferPaused { s.phase = Phase::Transferring; } s.paused = None; if let Some(t) = s.transfer.as_mut() { t.reconnecting = true; t.paused = false; } });
}

/// How a paused transfer gets its next connection.
enum AfterPause { Reconnect, Gone(NearError) }

/// Wait out a pause. Paused by this side: wait for the person's resume. Paused by the peer: keep trying to reconnect (the peer resumes
/// by connecting, or by accepting) until it does. The person can also pause (or cancel) meanwhile. Capped by `NearTuning::pause_cap`.
async fn wait_paused(ctx: &Ctx, endpoint: &super::prox::LanEndpoint, pause: &PauseCtl, cancel: &transfer::CancelToken, by_peer: bool) -> (AfterPause, Option<LanConn>) {
    let cap = ctx.cfg.tune.pause_cap;
    let deadline = tokio::time::Instant::now() + cap;
    let mut by_peer = by_peer;
    announce_pause(ctx, if by_peer { Paused::Peer } else { Paused::Me });
    loop {
        if by_peer && !pause.wanted() {
            tokio::select! {
                biased;
                _ = cancel.cancelled() => return (AfterPause::Gone(NearError::Cancelled), None),
                _ = pause.until_wanted() => { by_peer = false; announce_pause(ctx, Paused::Me); }
                _ = tokio::time::sleep_until(deadline) => return (AfterPause::Gone(NearError::Timeout("paused too long")), None),
                r = endpoint.reconnect() => match r {
                    Ok(c) => { if super::debug_on() { eprintln!("[xfer] paused by peer: reconnected (listener={})", endpoint.is_listener()); } announce_resume(ctx); return (AfterPause::Reconnect, Some(c)); }
                    Err(e) => { if super::debug_on() { eprintln!("[xfer] paused by peer: reconnect failed {e:?}"); } tokio::time::sleep(Duration::from_millis(400)).await; }
                },
            }
        } else {
            tokio::select! {
                biased;
                _ = cancel.cancelled() => return (AfterPause::Gone(NearError::Cancelled), None),
                _ = pause.until_resumed() => { if super::debug_on() { eprintln!("[xfer] resumed by me (listener={})", endpoint.is_listener()); } announce_resume(ctx); return (AfterPause::Reconnect, None); }
                _ = tokio::time::sleep_until(deadline) => return (AfterPause::Gone(NearError::Timeout("paused too long")), None),
            }
        }
    }
}

use cl_near::lan::LanConn;

/// Send `source` over `ready`'s connection; on a drop, reconnect through the kept endpoint and resend only what the receiver lacks.
/// A pause (either side's) ends the connection with `abort { reason: "paused" }` and waits for the resume.
pub(crate) async fn send_with_resume(ctx: &Ctx, ready: LanReady, source: &mut PlanSource, cancel: &transfer::CancelToken, pause: &PauseCtl) -> NResult<transfer::SendSummary> {
    let tune = ctx.cfg.tune;
    let LanReady { endpoint, conn } = ready;
    let mut next = Some(conn);
    let mut attempt = 0;
    let r = loop {
        let lc = match next.take() {
            Some(c) => c,
            None => match endpoint.reconnect().await {
                Ok(c) => c,
                Err(e) if attempt < tune.resume_attempts && retryable(&e) => { if super::debug_on() { eprintln!("[xfer] reconnect failed (attempt {attempt}): {e:?}"); } attempt += 1; tokio::time::sleep(Duration::from_millis(300)).await; continue; }
                Err(e) => { if super::debug_on() { eprintln!("[xfer] reconnect gave up: {e:?}"); } break Err(e) }
            },
        };
        let proof = lc.proof();
        let token = transfer::CancelToken::new();
        let _fwd = Forward::new(cancel, &token);
        pause.attach(&token);
        let opts = TransferOpts { progress: Some(progress_fn(ctx, true)), cancel: token, step_timeout: tune.step_timeout, ..Default::default() };
        #[cfg(test)]
        let conn = match (super::tests::FLAKY.lock().unwrap().take(), super::tests::SLOW_LINK.lock().unwrap().take()) {
            (Some(limit), _) => Conn::new(cl_near::testutil::FaultyStream::new(lc.stream, limit), ConnConfig::default()),
            (None, Some(per_write)) => Conn::new(cl_near::testutil::ThrottledStream::new(lc.stream, per_write), ConnConfig::default()),
            (None, None) => Conn::new(lc.stream, ConnConfig::default()),
        };
        #[cfg(not(test))]
        let conn = Conn::new(lc.stream, ConnConfig::default());
        let r = transfer::run_sender(conn, &proof, source, &opts).await;
        if super::debug_on() { eprintln!("[xfer] send attempt {attempt} ended: {:?}", r.as_ref().map(|_| "ok")); }
        match r {
            Ok(s) => break Ok(s),
            Err(NearError::Cancelled) => break Err(NearError::Cancelled),
            Err(e @ (NearError::Paused | NearError::PeerPaused)) => {
                drop(_fwd);
                match wait_paused(ctx, &endpoint, pause, cancel, matches!(e, NearError::PeerPaused)).await {
                    (AfterPause::Reconnect, c) => { next = c; }
                    (AfterPause::Gone(e), _) => break Err(e),
                }
            }
            Err(e) if attempt < tune.resume_attempts && retryable(&e) => { attempt += 1; set_reconnecting(ctx, true); }
            Err(e) => break Err(e),
        }
    };
    ctx.engine.near_set_paused(false);
    r
}

/// Receive into `spool` over `ready`'s connection with the same reconnect and pause rules. A changed manifest (the sender's history
/// moved on) clears the spool and starts over on the next connection.
pub(crate) async fn receive_with_resume(ctx: &Ctx, ready: LanReady, spool: &Spool, cancel: &transfer::CancelToken, pause: &PauseCtl) -> NResult<transfer::RecvSummary> {
    let tune = ctx.cfg.tune;
    let LanReady { endpoint, conn } = ready;
    // The container key of THIS session goes to the device store before a record is committed (contract 11.15).
    spool.begin(&endpoint.xfer_key()).map_err(|e| NearError::Storage(e.to_string()))?;
    let mut sink = spool.sink()?;
    let mut store = spool.store();
    let mut next = Some(conn);
    let mut attempt = 0;
    let r = loop {
        let lc = match next.take() {
            Some(c) => c,
            None => match endpoint.reconnect().await {
                Ok(c) => c,
                Err(e) if attempt < tune.resume_attempts && retryable(&e) => { if super::debug_on() { eprintln!("[xfer] reconnect failed (attempt {attempt}): {e:?}"); } attempt += 1; tokio::time::sleep(Duration::from_millis(300)).await; continue; }
                Err(e) => { if super::debug_on() { eprintln!("[xfer] reconnect gave up: {e:?}"); } break Err(e) }
            },
        };
        let proof = lc.proof();
        let token = transfer::CancelToken::new();
        let _fwd = Forward::new(cancel, &token);
        pause.attach(&token);
        #[allow(unused_mut)]
        let mut progress = progress_fn(ctx, false);
        #[cfg(test)]
        if let Some(d) = super::tests::SLOW_RECEIVER.lock().unwrap().take().or_else(super::tests::slow_store_from_env) {
            // slow storage on this connection: every chunk and every commit blocks the receiver like an fsync on a loaded device
            let inner = progress.clone();
            progress = Arc::new(move |p: Progress| { std::thread::sleep(d); inner(p) });
        }
        let opts = TransferOpts { progress: Some(progress), cancel: token, step_timeout: tune.step_timeout, ..Default::default() };
        let conn = Conn::new(lc.stream, ConnConfig::default());
        let r = transfer::run_receiver(conn, &proof, &mut sink, &mut store, &opts).await;
        if super::debug_on() { eprintln!("[xfer] recv attempt {attempt} ended: {:?}", r.as_ref().map(|s| s.complete)); }
        match r {
            Ok(s) => break Ok(s),
            Err(NearError::Cancelled) => break Err(NearError::Cancelled),
            Err(e @ (NearError::Paused | NearError::PeerPaused)) => {
                drop(_fwd);
                match wait_paused(ctx, &endpoint, pause, cancel, matches!(e, NearError::PeerPaused)).await {
                    (AfterPause::Reconnect, c) => { next = c; }
                    (AfterPause::Gone(e), _) => break Err(e),
                }
            }
            Err(NearError::ManifestChanged) if attempt < tune.resume_attempts => {
                attempt += 1;
                let _ = store.clear();
                let _ = std::fs::remove_dir_all(spool.dir.join("rec"));
                sink = spool.sink()?;
            }
            Err(e) if attempt < tune.resume_attempts && retryable(&e) => { attempt += 1; set_reconnecting(ctx, true); }
            Err(e) => break Err(e),
        }
    };
    // a paused flag only means something while a transfer is paused; the spool keeps its own record of an interrupted one
    if !matches!(r, Err(NearError::Timeout(_))) || !pause.wanted() { ctx.engine.near_set_paused(false); }
    r
}

// ── applying what arrived ──────────────────────────────────────────────────────────────────

/// Merge a complete spool into this account, in one transaction for the history and the attachments written after it.
pub(crate) async fn apply(engine: &Arc<Engine>, spool: &Spool, partial: bool) -> Result<DoneSummary> {
    let (Some(me), Some(device)) = (engine.user_id(), engine.device_id()) else { return Err(st("Sign in first.")) };
    let Some(state) = spool.store().load().map_err(|e| st(e.to_string()))? else { return Err(st("There is nothing to apply.")) };
    let manifest = state.manifest.clone();
    if !partial && state.received.len() != manifest.record_count as usize { return Err(st("The transfer is not complete.")); }
    let Some(xfer_key) = spool.key() else { return Err(st("The transfer key is gone, so what arrived cannot be opened.")) };
    let received = state.received.clone();
    let media_dir = engine.cfg.media_dir.clone();
    let rec_dir = spool.dir.join("rec");
    let e = engine.clone();
    let (restored, sink) = tokio::task::spawn_blocking(move || -> Result<(crate::backup::restore::Restored, crate::backup::engine_ext::Sink)> {
        // The spooled frames ARE a container sealed under K_xfer (contract 11.15): open it and read every record through it.
        let src = SpoolSource::new(&manifest, rec_dir, &received).map_err(st)?;
        let opened: OpenedV4 = open_v4_raw(&src, &xfer_key).map_err(|x| match x {
            ContainerError::AuthFailed => st("The transfer did not verify, so nothing was applied."),
            other => st(format!("The transfer could not be opened: {other}")),
        })?;
        let read = |i: usize| -> Result<zeroize::Zeroizing<Vec<u8>>> {
            opened.read_bytes(&src, &opened.index.records[i].id).map_err(|x| st(format!("A record failed its check: {x}")))
        };
        let mut meta: Option<serde_json::Map<String, Value>> = None;
        let mut dm: BTreeMap<String, BTreeMap<String, Vec<Value>>> = BTreeMap::new();
        let mut ch: BTreeMap<String, BTreeMap<String, Vec<Value>>> = BTreeMap::new();
        let mut blobs: Vec<(String, String, usize)> = vec![];
        let mut atts: BTreeMap<String, Vec<(u32, u32, usize)>> = BTreeMap::new();
        for (i, r) in opened.index.records.iter().enumerate() {
            // "Keep what arrived" (contract 11.10): only records lying fully inside verified parts; each merges independently.
            if !src.covers(r.offset, r.len) { continue; }
            let (prefix, rest) = r.id.split_once(':').unwrap_or((r.id.as_str(), ""));
            match prefix {
                "meta" if rest.is_empty() => {
                    meta = match serde_json::from_slice(&read(i)?) { Ok(Value::Object(m)) => Some(m), _ => return Err(st("The settings record is damaged.")) };
                }
                "dm" | "ch" => {
                    let (key, bucket) = rest.rsplit_once(':').unwrap_or((rest, ""));
                    let rows: Vec<Value> = match serde_json::from_slice(&read(i)?) { Ok(Value::Array(a)) => a, _ => return Err(st("A message record is damaged.")) };
                    (if prefix == "dm" { &mut dm } else { &mut ch }).entry(key.to_owned()).or_default().insert(bucket.to_owned(), rows);
                }
                "gif" | "emoji" | "sound" => blobs.push((prefix.to_owned(), rest.to_owned(), i)),
                "att" => { if let Some((aid, n, m)) = parse_att_part(&r.id) { atts.entry(aid.to_owned()).or_default().push((n, m, i)); } }
                _ => {}
            }
        }
        let mut meta = meta.ok_or_else(|| st("Nothing usable has arrived yet."))?;
        let mut restored = crate::backup::restore::Restored::default();
        let settings: serde_json::Map<String, Value> = meta.iter()
            .filter(|(k, _)| !["version", "userId", "deviceId", "topics", "retentionSaves", "pinnedMessages", "localChannelPins", "retentionPolicy"].contains(&k.as_str()))
            .map(|(k, v)| (k.clone(), v.clone())).collect();
        restored.settings_json = serde_json::to_string(&Value::Object(settings)).unwrap_or_default();
        restored.meta = meta.clone();
        meta.insert("history".into(), Value::Object(merge_buckets(dm)));
        let channels = merge_buckets(ch);
        if !channels.is_empty() { meta.insert("channelHistory".into(), Value::Object(channels)); }
        let vault = zeroize::Zeroizing::new(serde_json::to_vec(&Value::Object(meta)).map_err(|x| st(x.to_string()))?);
        let mut sink = crate::backup::engine_ext::Sink::new(media_dir.clone());
        {
            let mut s = e.store.lock().unwrap();
            let stats = import_vault(&mut s, &vault, &me, &device, cl_net::api::now_ms()).map_err(|er| match er {
                crate::history_vault::ImportError::Refused(r) => st(match r { crate::history_vault::Refusal::WrongAccount => "This transfer belongs to a different account — refusing to apply it.".to_owned(), other => other.message().to_owned() }),
                crate::history_vault::ImportError::Store(se) => SyncError::Store(se),
            })?;
            restored.messages = stats.messages;
            restored.duplicates = stats.duplicates;
            restored.skipped = stats.skipped;
            restored.conversations = stats.conversations;
        }
        blobs.sort_by_key(|(k, _, _)| k != "sound");
        let meta_for_sink = restored.meta.clone();
        for (kind, key, i) in &blobs {
            match read(*i) {
                Ok(bytes) if sink.blob(kind, key, &bytes, &meta_for_sink) => restored.blobs_applied += 1,
                _ => restored.blob_records_not_applied += 1,
            }
        }
        // Attachments: the parts, in order, become the cached ciphertext (never replacing one this device already holds).
        if let Some(dir) = &media_dir {
            for (aid, mut parts) in atts {
                parts.sort_by_key(|p| p.0);
                if parts.is_empty() || parts.iter().enumerate().any(|(k, p)| p.0 as usize != k + 1 || p.1 as usize != parts.len()) { restored.blob_records_not_applied += 1; continue; }
                let dest = dir.join(format!("{aid}.enc"));
                if dest.is_file() { sink.att_written.push(aid); restored.blobs_applied += 1; continue; }
                std::fs::create_dir_all(dir).map_err(|x| st(x.to_string()))?;
                let tmp = dest.with_extension("tmp");
                let ok = (|| -> Result<()> {
                    let mut out = std::fs::File::create(&tmp).map_err(|x| st(x.to_string()))?;
                    for (_, _, i) in &parts { out.write_all(&read(*i)?).map_err(|x| st(x.to_string()))?; }
                    out.sync_all().map_err(|x| st(x.to_string()))?;
                    std::fs::rename(&tmp, &dest).map_err(|x| st(x.to_string()))
                })();
                if ok.is_ok() { sink.att_written.push(aid); restored.blobs_applied += 1 } else { let _ = std::fs::remove_file(&tmp); restored.blob_records_not_applied += 1 }
            }
        }
        Ok((restored, sink))
    }).await.map_err(|_| st("The transfer task stopped."))??;
    let restored = engine.restore_finish(restored, sink).await.map_err(|e| st(e.to_string()))?;
    spool.clear();
    Ok(DoneSummary { messages: restored.messages, conversations: restored.conversations.len() as u32, no_history: false })
}

/// Write bytes atomically (tests and the cli).
#[allow(dead_code)]
pub(crate) fn write_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(d) = path.parent() { std::fs::create_dir_all(d)?; }
    let mut f = std::fs::File::create(path)?;
    f.write_all(bytes)
}
