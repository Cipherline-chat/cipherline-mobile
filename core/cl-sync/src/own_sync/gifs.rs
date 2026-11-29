//! `gif_library` (magic `CLGIF1`) — the saved-GIF library across your devices (desktop
//! `utils/gifLibrarySync.ts`, `gifLibraryTransport.ts`, `services/gifLibrarySyncService.ts`,
//! `docs/klipy-client-contract.md` §7).
//!
//! The library is an LWW element set over GIF ids: an id in `entries` is in the library at
//! `ledger[id]`; an id in `ledger` but not in `entries` is a TOMBSTONE; an id in neither was
//! never seen. Payload: `{"v":1,"writtenAt":ms,"entries":[…],"ledger":{id:at},"keys":{id:b64},"files":{id:b64}}`.
//!
//! Two kinds of entry share it:
//!
//! - **KLIPY references** (`source:"klipy"`, `fileName:"klipy-ref"`, a validated `klipy` object).
//!   Metadata only. They never get a `keys`/`files` entry, and receiving one writes NOTHING to disk
//!   (KLIPY's terms forbid keeping copies of their media). Native store: the engine setting
//!   `gif.saved` (`klipy.rs`). A "reference" whose `klipy` object fails validation, and a
//!   `source:"klipy"` entry that carries a real file (a byte copy), are refused together with their
//!   ledger stamp — a stamp with no entry behind it would read as a tombstone and delete a GIF
//!   elsewhere.
//! - **Local GIF files** (`source:"local"`). `files[id]` is the sealed file exactly as desktop keeps
//!   it on disk (`IV ‖ AES-256-GCM ‖ tag`) and `keys[id]` its key. Native store: `own_gifs` (key in
//!   the database) + `<media_dir>/own/gifs/<id>.enc` (ciphertext).
//!
//! Ordering rules (desktop's, and why): bytes are written BEFORE the merged metadata is persisted,
//! a GIF whose bytes or key failed to arrive is dropped from the merge entirely (and from the
//! ledger, so a failed download is never published as a deletion), and bytes are deleted LAST.
use std::collections::{BTreeMap, BTreeSet};

use cl_crypto::encoding::{b64, from_b64, hex};
use cl_store::own::{self, GifRow};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::files;
use super::saves::timestamp;
use super::slot::is_safe_sync_id;
use super::{Applied, Built, OwnSlot, SlotKind};
use crate::engine::{Engine, EngineEvent};
use crate::klipy;
use crate::{Result, SyncError};

pub const SLOT: &str = "gif_library";
pub const MAGIC: &str = "CLGIF1";
pub const PAYLOAD_VERSION: u64 = 1;
/// `fileName` of a KLIPY reference: a sentinel, never a path.
pub const KLIPY_REF_FILENAME: &str = "klipy-ref";
/// Tombstones older than this are forgotten (desktop `GIF_LEDGER_TTL_MS`, 30 days).
pub const LEDGER_TTL_MS: i64 = 30 * 24 * 60 * 60 * 1000;
/// Largest GIF file this build keeps or accepts (sealed size). Desktop has no cap of its own.
pub const MAX_FILE_BYTES: usize = 32 * 1024 * 1024;
/// Entries and ledger rows read from one snapshot.
pub const MAX_ENTRIES: usize = 5000;
const SUB: &str = "gifs";
const SETTING_SAVED: &str = "gif.saved";

/// One library entry, in desktop's `FavoriteGif` shape.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GifEntry {
    pub id: String,
    pub source: String,
    #[serde(rename = "fileName")]
    pub file_name: String,
    #[serde(rename = "mimeType")]
    pub mime_type: String,
    #[serde(rename = "addedAt")]
    pub added_at: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Present only on a KLIPY reference (`klipy::ref_json` shape).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub klipy: Option<Value>,
    #[serde(rename = "contentHash", skip_serializing_if = "Option::is_none")]
    pub content_hash: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct GifState {
    pub entries: Vec<GifEntry>,
    pub ledger: BTreeMap<String, i64>,
}

impl GifEntry {
    pub fn is_klipy_ref(&self) -> bool {
        self.source == "klipy" && self.file_name == KLIPY_REF_FILENAME && self.klipy.as_ref().is_some_and(|k| klipy::parse_ref(k).is_some())
    }
}

/// Desktop `isValidEntry` (a well-formed entry), plus cleaning of the optional fields. `None` =
/// malformed. Does not decide whether the entry may SYNC — see [`is_syncable`].
pub fn entry_from_json(v: &Value) -> Option<GifEntry> {
    let o = v.as_object()?;
    let id = o.get("id")?.as_str().filter(|s| !s.is_empty())?.to_owned();
    let file_name = o.get("fileName")?.as_str().filter(|s| !s.is_empty())?.to_owned();
    let mime_type = o.get("mimeType")?.as_str()?.to_owned();
    // Any finite number (a negative birth time is odd but not malformed).
    let added_at = o.get("addedAt")?.as_f64().filter(|f| f.is_finite() && f.abs() <= 9_007_199_254_740_991.0)?.floor() as i64;
    let source = o.get("source").and_then(Value::as_str).unwrap_or("").to_owned();
    let label = o.get("label").and_then(Value::as_str).filter(|l| l.chars().count() <= 200).map(str::to_owned);
    let content_hash = o.get("contentHash").and_then(Value::as_str).filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))).map(str::to_owned);
    // A reference keeps only what `klipy::parse_ref` validated, re-emitted in canonical form.
    let klipy = o.get("klipy").and_then(klipy::parse_ref).map(|g| klipy::ref_json(&g));
    Some(GifEntry { id, source, file_name, mime_type, added_at, label, klipy, content_hash })
}

/// May this entry travel between devices (desktop `isSyncableGifEntry`)? A KLIPY reference may; a
/// KLIPY byte copy never; a file-backed entry (`local`, and the legacy `tenor`) may. Anything
/// else is refused rather than guessed at.
pub fn is_syncable(e: &GifEntry) -> bool {
    match e.source.as_str() {
        "klipy" => e.is_klipy_ref(),
        "local" | "tenor" => e.file_name != KLIPY_REF_FILENAME,
        _ => false,
    }
}

// ── merge (desktop mergeGifLibraries) ──────────────────────────────────────────────────────

/// Newest first, id as the deterministic tiebreak: two devices must converge on the IDENTICAL
/// array, not merely the same set.
fn sort_entries(entries: &mut [GifEntry]) {
    entries.sort_by(|a, b| b.added_at.cmp(&a.added_at).then_with(|| a.id.cmp(&b.id)));
}

/// The effective timestamp for an id on one side. The `addedAt` fallback is load-bearing: a device
/// that has never synced has an empty ledger, and without it every GIF it imported would lose to
/// any remote tombstone — silently deleting the user's imports the first time sync turns on.
fn ts_for(s: &GifState, id: &str, present: Option<&GifEntry>) -> Option<i64> {
    s.ledger.get(id).copied().or(present.map(|e| e.added_at))
}

pub fn merge_libraries(local: &GifState, remote: &GifState) -> GifState {
    let l: BTreeMap<&str, &GifEntry> = local.entries.iter().map(|e| (e.id.as_str(), e)).collect();
    let r: BTreeMap<&str, &GifEntry> = remote.entries.iter().map(|e| (e.id.as_str(), e)).collect();
    let ids: BTreeSet<&str> = l.keys().copied().chain(r.keys().copied()).chain(local.ledger.keys().map(String::as_str)).chain(remote.ledger.keys().map(String::as_str)).collect();
    let mut entries = Vec::new();
    let mut ledger = BTreeMap::new();
    for id in ids {
        let (le, re) = (l.get(id).copied(), r.get(id).copied());
        let (lat, rat) = (ts_for(local, id, le), ts_for(remote, id, re));
        // A side that has never heard of this id cannot outvote one that has.
        let local_wins = match (lat, rat) {
            (None, None) => continue,
            (None, Some(_)) => false,
            (Some(_), None) => true,
            (Some(a), Some(b)) if a != b => a > b,
            // Exact tie: keep the GIF rather than honour the tombstone.
            _ => le.is_some(),
        };
        if let Some(at) = lat.into_iter().chain(rat).max() {
            ledger.insert(id.to_owned(), at);
        }
        if let Some(kept) = if local_wins { le } else { re } {
            entries.push(kept.clone());
        }
    }
    sort_entries(&mut entries);
    GifState { entries, ledger }
}

/// Desktop `sameState`: cosmetic differences other platforms may carry differently are checked
/// field by field exactly as desktop does (id, addedAt, label, fileName, mimeType + the ledger).
pub fn same_state(a: &GifState, b: &GifState) -> bool {
    a.ledger == b.ledger
        && a.entries.len() == b.entries.len()
        && a.entries.iter().zip(&b.entries).all(|(x, y)| x.id == y.id && x.added_at == y.added_at && x.label == y.label && x.file_name == y.file_name && x.mime_type == y.mime_type)
}

/// What anti-entropy compares: which ids are live, when each was added, and every ledger stamp.
/// Deliberately NOT label/fileName/mimeType — another platform may carry those differently, and a
/// cosmetic difference must not read as "the slot is behind" or two devices would republish at
/// each other forever.
fn shape(s: &GifState) -> (Vec<(String, i64)>, Vec<(String, i64)>) {
    let c = merge_libraries(&GifState::default(), s);
    (c.entries.iter().map(|e| (e.id.clone(), e.added_at)).collect(), c.ledger.into_iter().collect())
}

/// Drop tombstones older than `max_age_ms`; stamps of GIFs still in the library are never dropped.
pub fn prune_ledger(s: &GifState, now: i64, max_age_ms: i64) -> GifState {
    let live: BTreeSet<&str> = s.entries.iter().map(|e| e.id.as_str()).collect();
    GifState { entries: s.entries.clone(), ledger: s.ledger.iter().filter(|(id, at)| live.contains(id.as_str()) || now - **at < max_age_ms).map(|(k, v)| (k.clone(), *v)).collect() }
}

/// A LOCAL op must beat whatever the ledger holds for the id, even on a clock that runs behind
/// (desktop `localGifOp`): the stamp is `max(now, last + 1)`.
pub fn local_stamp(ledger: &BTreeMap<String, i64>, id: &str, now: i64) -> i64 {
    match ledger.get(id) {
        Some(&last) if last >= now => last + 1,
        _ => now,
    }
}

// ── payload ────────────────────────────────────────────────────────────────────────────────

/// A decoded, sanitized snapshot: what may be merged, plus the bytes that came with it.
pub struct GifRemote {
    pub state: GifState,
    keys: BTreeMap<String, String>,
    files: BTreeMap<String, String>,
}

fn string_map(v: Option<&Value>) -> BTreeMap<String, String> {
    v.and_then(Value::as_object)
        .map(|o| o.iter().filter(|(k, _)| !k.is_empty()).filter_map(|(k, v)| v.as_str().filter(|s| !s.is_empty()).map(|s| (k.clone(), s.to_owned()))).collect())
        .unwrap_or_default()
}

/// Desktop `parseSnapshotPayload` followed by the pull-side filter: malformed entries are dropped,
/// then entries with an unsafe id or that may not sync are REFUSED together with their ledger
/// stamp. Never trusts a field.
pub fn decode_payload(json: &str) -> Result<GifRemote> {
    let v: Value = serde_json::from_str(json).map_err(|_| SyncError::State("GIF snapshot payload is not valid JSON".into()))?;
    let Some(o) = v.as_object() else { return Err(SyncError::State("GIF snapshot payload is not an object".into())) };
    let parsed: Vec<GifEntry> = o.get("entries").and_then(Value::as_array).into_iter().flatten().take(MAX_ENTRIES).filter_map(entry_from_json).collect();
    let refused: BTreeSet<String> = parsed.iter().filter(|e| !is_safe_sync_id(&e.id) || !is_syncable(e)).map(|e| e.id.clone()).collect();
    let mut ledger = BTreeMap::new();
    for (id, at) in o.get("ledger").and_then(Value::as_object).into_iter().flatten().take(MAX_ENTRIES) {
        if let (true, false, Some(at)) = (is_safe_sync_id(id), refused.contains(id), timestamp(at)) {
            ledger.insert(id.clone(), at);
        }
    }
    let mut seen = BTreeSet::new();
    let mut entries: Vec<GifEntry> = parsed.into_iter().filter(|e| !refused.contains(&e.id) && seen.insert(e.id.clone())).collect();
    sort_entries(&mut entries);
    Ok(GifRemote { state: GifState { entries, ledger }, keys: string_map(o.get("keys")), files: string_map(o.get("files")) })
}

pub fn build_payload(entries: &[GifEntry], ledger: &BTreeMap<String, i64>, keys: &BTreeMap<String, String>, files: &BTreeMap<String, String>, now: i64) -> String {
    json!({ "v": PAYLOAD_VERSION, "writtenAt": now, "entries": entries, "ledger": ledger, "keys": keys, "files": files }).to_string()
}

// ── native storage ─────────────────────────────────────────────────────────────────────────

fn row_entry(r: &GifRow) -> GifEntry {
    GifEntry { id: r.id.clone(), source: r.source.clone(), file_name: r.file_name.clone(), mime_type: r.mime.clone(), added_at: r.added_at, label: r.label.clone(), klipy: None, content_hash: r.content_hash.clone() }
}

/// The KLIPY references in the `gif.saved` setting, as library entries.
fn klipy_entries(setting: Option<String>) -> Vec<GifEntry> {
    let list: Vec<Value> = setting.and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default();
    list.iter().filter_map(entry_from_json).filter(GifEntry::is_klipy_ref).collect()
}

fn klipy_setting_json(entries: &[GifEntry]) -> String {
    Value::Array(entries.iter().filter(|e| e.is_klipy_ref()).map(|e| serde_json::to_value(e).expect("entry serialises")).collect()).to_string()
}

impl Engine {
    fn gif_state(&self) -> Result<GifState> {
        let klipy = klipy_entries(self.setting(SETTING_SAVED));
        let (rows, ledger) = self.with_read(|s| -> cl_store::Result<_> { Ok((own::gifs_all(s.conn())?, own::gif_ledger_all(s.conn())?)) })?;
        let mut entries: Vec<GifEntry> = klipy.into_iter().chain(rows.iter().map(row_entry)).collect();
        sort_entries(&mut entries);
        Ok(GifState { entries, ledger: ledger.into_iter().collect() })
    }

    /// Stamp a LOCAL change to one entry in the ledger and queue a publish.
    pub(crate) fn gif_local_change(&self, id: &str) {
        let now = cl_net::api::now_ms();
        let _ = self.with_store(|s| -> cl_store::Result<()> {
            let led = own::gif_ledger_all(s.conn())?.into_iter().collect::<BTreeMap<_, _>>();
            own::gif_ledger_put(s.conn(), id, local_stamp(&led, id, now))
        });
        self.emit(EngineEvent::OwnDataChanged(SLOT.to_owned()));
        self.own_sync_changed(OwnSlot::Gifs);
    }

    /// Ids of every saved KLIPY reference with this slug (synced duplicates included): removing a
    /// favourite removes them all (desktop `sameKlipyGifIds`).
    pub(crate) fn klipy_ids_for_slug(&self, slug: &str) -> Vec<String> {
        klipy_entries(self.setting(SETTING_SAVED)).into_iter().filter(|e| e.klipy.as_ref().and_then(|k| k.get("slug")).and_then(Value::as_str) == Some(slug)).map(|e| e.id).collect()
    }
}

/// Plain image magic: a saved GIF file must at least look like an image we can show.
fn sniff_image(b: &[u8]) -> Option<&'static str> {
    if b.len() >= 6 && (b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a")) { return Some("image/gif"); }
    if b.starts_with(&[0x89, b'P', b'N', b'G']) { return Some("image/png"); }
    if b.len() >= 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP" { return Some("image/webp"); }
    if b.starts_with(&[0xff, 0xd8, 0xff]) { return Some("image/jpeg"); }
    None
}

/// Clamp a sender-controlled MIME to the image types a saved GIF can be (desktop `sanitizeMime`).
fn safe_mime(m: &str) -> &'static str {
    match m.to_ascii_lowercase().split(';').next().unwrap_or("").trim() {
        "image/gif" => "image/gif",
        "image/png" => "image/png",
        "image/webp" => "image/webp",
        "image/jpeg" => "image/jpeg",
        "image/apng" => "image/apng",
        "image/avif" => "image/avif",
        _ => "application/octet-stream",
    }
}

pub struct Gifs;

impl SlotKind for Gifs {
    const SLOT: &'static str = SLOT;
    const MAGIC: &'static str = MAGIC;
    type State = GifState;
    type Remote = GifRemote;

    /// The library as a publish would carry it: syncable entries only, minus file-backed ones whose
    /// bytes cannot be read here (so a GIF that can never be published does not make the slot look
    /// perpetually behind).
    fn local(e: &Engine) -> Result<GifState> {
        let s = e.gif_state()?;
        let drop: BTreeSet<String> = s.entries.iter().filter(|g| !is_syncable(g) || (!g.is_klipy_ref() && !files::has_file(e, SUB, &g.id))).map(|g| g.id.clone()).collect();
        Ok(GifState { entries: s.entries.into_iter().filter(|g| !drop.contains(&g.id)).collect(), ledger: s.ledger.into_iter().filter(|(id, _)| !drop.contains(id)).collect() })
    }
    fn is_empty(s: &GifState) -> bool {
        s.entries.is_empty() && s.ledger.is_empty()
    }
    fn merge(a: &GifState, b: &GifState) -> GifState {
        merge_libraries(a, b)
    }
    fn same(a: &GifState, b: &GifState) -> bool {
        shape(a) == shape(b)
    }
    fn decode(json: &str) -> Result<GifRemote> {
        decode_payload(json)
    }

    fn apply(e: &Engine, remote: GifRemote) -> Result<Applied<GifState>> {
        let _edit = e.own_edit_guard();
        let view_state = remote.state.clone();
        let local = e.gif_state()?;
        let have: BTreeSet<&str> = local.entries.iter().map(|g| g.id.as_str()).collect();

        // Materialise the bytes for everything this device does not already hold. Anything that
        // fails is excluded from the merge so metadata never outruns the files behind it.
        let mut usable = Vec::new();
        let mut failed = BTreeSet::new();
        let mut incoming: BTreeMap<String, String> = BTreeMap::new(); // id → key, for new file-backed entries
        for entry in &remote.state.entries {
            if have.contains(entry.id.as_str()) || entry.is_klipy_ref() {
                usable.push(entry.clone());
                continue;
            }
            // A KLIPY reference is metadata only: nothing to materialise and nothing to write.
            let (Some(key), Some(file)) = (remote.keys.get(&entry.id), remote.files.get(&entry.id)) else {
                failed.insert(entry.id.clone());
                continue;
            };
            let stored = file.len() <= MAX_FILE_BYTES / 3 * 4 + 8 && from_b64(file).is_ok_and(|sealed| {
                // The sealed file must open with the key it came with, and hold an image.
                sealed.len() <= MAX_FILE_BYTES && files::open_sealed(&sealed, key).is_ok_and(|plain| !plain.is_empty() && sniff_image(&plain).is_some()) && files::write_sealed(e, SUB, &entry.id, &sealed).is_ok()
            });
            if stored {
                incoming.insert(entry.id.clone(), key.clone());
                usable.push(entry.clone());
            } else {
                failed.insert(entry.id.clone());
            }
        }
        // An id the remote LISTED but we could not materialise is dropped from the ledger too:
        // keeping its stamp with no entry behind it is indistinguishable from a tombstone, and the
        // failed download would be republished as a real deletion on every other device.
        let remote_ledger: BTreeMap<String, i64> = remote.state.ledger.iter().filter(|(id, _)| !failed.contains(*id)).map(|(k, v)| (k.clone(), *v)).collect();
        let merged = merge_libraries(&local, &GifState { entries: usable, ledger: remote_ledger });
        let merged = prune_ledger(&merged, cl_net::api::now_ms(), LEDGER_TTL_MS);
        if same_state(&merged, &local) && merged.ledger == local.ledger {
            // Nothing changed; any bytes written for an entry the merge then discarded are orphans.
            for id in incoming.keys() {
                files::remove(e, SUB, id);
            }
            return Ok(Applied { changed: false, view_state });
        }

        let kept: BTreeSet<&str> = merged.entries.iter().map(|g| g.id.as_str()).collect();
        let removed: Vec<String> = local.entries.iter().filter(|g| !kept.contains(g.id.as_str()) && !g.is_klipy_ref()).map(|g| g.id.clone()).collect();
        {
            let mut store = e.store.lock().unwrap();
            store.tx(|c| {
                for g in merged.entries.iter().filter(|g| !g.is_klipy_ref()) {
                    if let Some(key) = incoming.get(&g.id) {
                        own::gif_put(c, &GifRow { id: g.id.clone(), source: g.source.clone(), file_name: g.file_name.clone(), mime: safe_mime(&g.mime_type).to_owned(), added_at: g.added_at, label: g.label.clone(), content_hash: g.content_hash.clone(), key_b64: key.clone() })?;
                    }
                }
                for id in &removed {
                    own::gif_delete(c, id)?;
                }
                // The ledger is replaced wholesale: the merge result is authoritative.
                for (id, _) in own::gif_ledger_all(c)? {
                    if !merged.ledger.contains_key(&id) {
                        own::gif_ledger_delete(c, &id)?;
                    }
                }
                for (id, at) in &merged.ledger {
                    own::gif_ledger_put(c, id, *at)?;
                }
                let json = klipy_setting_json(&merged.entries);
                repo_setting(c, &json)
            })?;
        }
        // Only now drop the bytes for GIFs the merge removed.
        for id in &removed {
            files::remove(e, SUB, id);
        }
        // Bytes written for entries the merge did not keep are orphans too.
        for id in incoming.keys().filter(|id| !kept.contains(id.as_str())) {
            files::remove(e, SUB, id);
        }
        Ok(Applied { changed: true, view_state })
    }

    fn build(e: &Engine, now: i64) -> Result<Option<Built<GifState>>> {
        let s = e.gif_state()?;
        let rows: BTreeMap<String, GifRow> = e.with_store(|st| own::gifs_all(st.conn()))?.into_iter().map(|r| (r.id.clone(), r)).collect();
        let mut keys = BTreeMap::new();
        let mut files_b64 = BTreeMap::new();
        let mut entries = Vec::new();
        let mut dropped = BTreeSet::new();
        for g in &s.entries {
            if !is_syncable(g) {
                dropped.insert(g.id.clone());
                continue;
            }
            if g.is_klipy_ref() {
                // References travel as metadata: no key, no bytes, nothing read.
                entries.push(g.clone());
                continue;
            }
            let sealed = rows.get(&g.id).and_then(|r| files::read_sealed(e, SUB, &g.id).ok().map(|b| (r, b)));
            match sealed {
                Some((r, bytes)) if !bytes.is_empty() && bytes.len() <= MAX_FILE_BYTES => {
                    keys.insert(g.id.clone(), r.key_b64.clone());
                    files_b64.insert(g.id.clone(), b64(&bytes));
                    entries.push(g.clone());
                }
                // Unreadable here: say nothing about it, not even a stamp a reader would take for a deletion.
                _ => {
                    dropped.insert(g.id.clone());
                }
            }
        }
        let ledger: BTreeMap<String, i64> = s.ledger.into_iter().filter(|(id, _)| !dropped.contains(id)).collect();
        let state = GifState { entries, ledger };
        Ok(Some(Built { payload_json: build_payload(&state.entries, &state.ledger, &keys, &files_b64, now), state }))
    }
}

/// Write the `gif.saved` setting inside a transaction (the same key/format `Engine::set_setting` uses).
fn repo_setting(c: &cl_store::rusqlite::Connection, json: &str) -> cl_store::Result<()> {
    cl_store::repo::meta_set(c, &format!("setting:{SETTING_SAVED}"), json)
}

/// A saved GIF file, as the apps list it.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedGifFile {
    pub id: String,
    pub mime: String,
    pub label: Option<String>,
    pub added_at: i64,
}

impl Engine {
    /// The saved GIF FILES (KLIPY references are `saved_gifs`), newest first.
    pub fn saved_gif_files(&self) -> Vec<SavedGifFile> {
        let mut v: Vec<SavedGifFile> = self.with_read(|s| own::gifs_all(s.conn())).unwrap_or_default().into_iter().map(|r| SavedGifFile { id: r.id, mime: r.mime, label: r.label, added_at: r.added_at }).collect();
        v.sort_by(|a, b| b.added_at.cmp(&a.added_at).then_with(|| a.id.cmp(&b.id)));
        v
    }

    /// Save an image file as a GIF: sealed on this device under its own key, never uploaded in the
    /// clear. Saving the same bytes twice returns the existing entry (desktop dedupes by content hash).
    pub fn add_saved_gif_file(&self, bytes: &[u8], label: Option<&str>) -> Result<SavedGifFile> {
        if bytes.is_empty() {
            return Err(SyncError::State("That file is empty.".into()));
        }
        if bytes.len() > MAX_FILE_BYTES - 64 {
            return Err(SyncError::State("That GIF is too large to save.".into()));
        }
        let mime = sniff_image(bytes).ok_or_else(|| SyncError::State("That doesn't look like an image or GIF.".into()))?;
        let _edit = self.own_edit_guard();
        let hash = hex(&Sha256::digest(bytes));
        if let Some(r) = self.with_store(|s| own::gifs_all(s.conn()))?.into_iter().find(|r| r.content_hash.as_deref() == Some(hash.as_str())) {
            return Ok(SavedGifFile { id: r.id, mime: r.mime, label: r.label, added_at: r.added_at });
        }
        let id = cl_crypto::channel::random_uuid();
        let key = files::seal_new(self, SUB, &id, bytes)?;
        let now = cl_net::api::now_ms();
        let label = label.map(|l| l.trim().chars().take(200).collect::<String>()).filter(|l| !l.is_empty());
        let row = GifRow { id: id.clone(), source: "local".into(), file_name: format!("{id}.enc"), mime: mime.into(), added_at: now, label: label.clone(), content_hash: Some(hash), key_b64: key };
        if let Err(err) = self.with_store(|s| own::gif_put(s.conn(), &row)) {
            files::remove(self, SUB, &id);
            return Err(err.into());
        }
        self.gif_local_change(&id);
        Ok(SavedGifFile { id, mime: mime.into(), label, added_at: now })
    }

    /// The decrypted bytes of a saved GIF file, with its MIME type.
    pub fn saved_gif_bytes(&self, id: &str) -> Result<(Vec<u8>, String)> {
        let row = self.with_read(|s| own::gif(s.conn(), id))?.ok_or_else(|| SyncError::State("No such GIF.".into()))?;
        Ok((files::open(self, SUB, id, &row.key_b64)?, row.mime))
    }

    /// Remove a saved GIF file (or a KLIPY reference, by entry id). A tombstone is recorded so the
    /// removal survives a sync; the file is deleted last.
    pub fn remove_saved_gif(&self, id: &str) -> Result<()> {
        let _edit = self.own_edit_guard();
        if let Some(row) = self.with_store(|s| own::gif(s.conn(), id))? {
            self.with_store(|s| own::gif_delete(s.conn(), &row.id))?;
            self.gif_local_change(id);
            files::remove(self, SUB, id);
            return Ok(());
        }
        let ids = klipy_entries(self.setting(SETTING_SAVED)).into_iter().find(|g| g.id == id).and_then(|g| g.klipy).and_then(|k| k.get("slug").and_then(Value::as_str).map(str::to_owned)).map(|slug| self.klipy_ids_for_slug(&slug));
        let Some(ids) = ids else { return Ok(()) };
        let kept: Vec<GifEntry> = klipy_entries(self.setting(SETTING_SAVED)).into_iter().filter(|g| !ids.contains(&g.id)).collect();
        self.set_setting(SETTING_SAVED, Some(&klipy_setting_json(&kept)))?;
        for i in ids {
            self.gif_local_change(&i);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local_entry(id: &str, at: i64) -> GifEntry {
        GifEntry { id: id.into(), source: "local".into(), file_name: format!("{id}.enc"), mime_type: "image/gif".into(), added_at: at, label: None, klipy: None, content_hash: None }
    }
    fn klipy_ref_entry(id: &str, slug: &str, at: i64) -> GifEntry {
        let v = json!({ "id": id, "source": "klipy", "fileName": "klipy-ref", "mimeType": "image/webp", "addedAt": at, "label": "Happy dance",
            "klipy": { "slug": slug, "media": { "url": "https://static1.klipy.com/ii/a/md/b.webp", "width": 498, "height": 480, "mime": "image/webp" }, "title": "Happy dance" } });
        entry_from_json(&v).unwrap()
    }
    fn st(entries: Vec<GifEntry>, ledger: &[(&str, i64)]) -> GifState {
        let mut e = entries;
        sort_entries(&mut e);
        GifState { entries: e, ledger: ledger.iter().map(|(k, v)| ((*k).into(), *v)).collect() }
    }

    #[test]
    fn tombstones_defeat_older_entries_and_newer_entries_defeat_tombstones() {
        let has = st(vec![local_entry("g", 10)], &[("g", 10)]);
        let removed = st(vec![], &[("g", 20)]);
        assert_eq!(merge_libraries(&has, &removed), merge_libraries(&removed, &has));
        assert!(merge_libraries(&has, &removed).entries.is_empty());
        assert_eq!(merge_libraries(&has, &removed).ledger["g"], 20);
        let readded = st(vec![local_entry("g", 30)], &[("g", 30)]);
        assert_eq!(merge_libraries(&removed, &readded).entries.len(), 1);
    }

    #[test]
    fn an_exact_tie_keeps_the_gif() {
        let has = st(vec![local_entry("g", 10)], &[("g", 10)]);
        let removed = st(vec![], &[("g", 10)]);
        assert_eq!(merge_libraries(&has, &removed).entries.len(), 1);
        assert_eq!(merge_libraries(&removed, &has).entries.len(), 1);
    }

    #[test]
    fn imports_from_a_never_synced_device_survive_a_remote_tombstone() {
        // Empty ledger on the importing device: addedAt is the fallback stamp.
        let importer = st(vec![local_entry("g", 100)], &[]);
        let tomb_older = st(vec![], &[("g", 50)]);
        assert_eq!(merge_libraries(&importer, &tomb_older).entries.len(), 1);
        let tomb_newer = st(vec![], &[("g", 150)]);
        assert!(merge_libraries(&importer, &tomb_newer).entries.is_empty());
    }

    #[test]
    fn merge_is_commutative_idempotent_and_orders_newest_first() {
        let a = st(vec![local_entry("a", 1), local_entry("b", 5)], &[("a", 1), ("b", 5)]);
        let b = st(vec![local_entry("c", 9), local_entry("b", 5)], &[("c", 9), ("b", 5), ("a", 4)]);
        let m = merge_libraries(&a, &b);
        assert_eq!(m, merge_libraries(&b, &a));
        assert_eq!(merge_libraries(&m, &m), m);
        assert_eq!(m.entries.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), vec!["c", "b"]);
        assert_eq!(m.ledger["a"], 4, "a's removal at 4 beats its add at 1");
    }

    #[test]
    fn a_local_edit_beats_the_ledger_on_a_slow_clock() {
        let led: BTreeMap<String, i64> = [("g".to_string(), 1000)].into();
        assert_eq!(local_stamp(&led, "g", 10), 1001);
        assert_eq!(local_stamp(&led, "g", 5000), 5000);
        assert_eq!(local_stamp(&led, "other", 10), 10);
    }

    #[test]
    fn old_tombstones_are_forgotten_but_live_stamps_never() {
        let s = st(vec![local_entry("live", 1)], &[("live", 1), ("old", 1), ("fresh", 99)]);
        let p = prune_ledger(&s, 100, 50);
        assert!(p.ledger.contains_key("live") && p.ledger.contains_key("fresh") && !p.ledger.contains_key("old"));
    }

    #[test]
    fn anti_entropy_ignores_cosmetic_differences() {
        let a = st(vec![local_entry("g", 10)], &[("g", 10)]);
        let mut b = a.clone();
        b.entries[0].label = Some("renamed on mobile".into());
        b.entries[0].mime_type = "image/webp".into();
        assert!(Gifs::same(&a, &b));
        assert!(!same_state(&a, &b), "desktop's sameState does see them");
    }

    // ── payloads ──

    fn desktop_snapshot() -> String {
        // The shape desktop's `buildSnapshotPayload` writes: one local GIF with its key and sealed
        // bytes, one KLIPY reference with neither, one tombstone.
        json!({
            "v": 1, "writtenAt": 1790000000000i64,
            "entries": [
                { "id": "0f8fad5b-d9cb-469f-a165-70867728950e", "source": "local", "fileName": "0f8fad5b-d9cb-469f-a165-70867728950e.enc", "mimeType": "image/gif", "addedAt": 1789999999000i64, "label": "cat.gif", "contentHash": "a".repeat(64) },
                { "id": "11111111-1111-4111-8111-111111111111", "source": "klipy", "fileName": "klipy-ref", "mimeType": "image/webp", "addedAt": 1789999998000i64, "label": "Happy dance",
                  "klipy": { "slug": "happy-dance-KLx9", "media": { "url": "https://static1.klipy.com/ii/a/md/b.webp", "width": 498, "height": 480, "mime": "image/webp" }, "title": "Happy dance" } }
            ],
            "ledger": { "0f8fad5b-d9cb-469f-a165-70867728950e": 1789999999000i64, "11111111-1111-4111-8111-111111111111": 1789999998000i64, "22222222-2222-4222-8222-222222222222": 1789999997000i64 },
            "keys": { "0f8fad5b-d9cb-469f-a165-70867728950e": "AAAA" },
            "files": { "0f8fad5b-d9cb-469f-a165-70867728950e": "BBBB" }
        }).to_string()
    }

    #[test]
    fn desktops_snapshot_decodes_and_reencodes_identically() {
        let r = decode_payload(&desktop_snapshot()).unwrap();
        assert_eq!(r.state.entries.len(), 2);
        assert_eq!(r.state.ledger.len(), 3, "the tombstone's stamp is kept");
        assert!(r.state.entries.iter().any(|e| e.is_klipy_ref()));
        assert_eq!(r.keys.len(), 1, "no key for the KLIPY reference");
        assert_eq!(r.files.len(), 1, "no bytes for the KLIPY reference");
        let again = build_payload(&r.state.entries, &r.state.ledger, &r.keys, &r.files, 1790000000000);
        let (a, b): (Value, Value) = (serde_json::from_str(&again).unwrap(), serde_json::from_str(&desktop_snapshot()).unwrap());
        assert_eq!(a["ledger"], b["ledger"]);
        assert_eq!(a["keys"], b["keys"]);
        let mut ae: Vec<Value> = a["entries"].as_array().unwrap().clone();
        let mut be: Vec<Value> = b["entries"].as_array().unwrap().clone();
        ae.sort_by_key(|v| v["id"].to_string());
        be.sort_by_key(|v| v["id"].to_string());
        assert_eq!(ae, be, "entry objects keep desktop's field names and omit absent fields");
    }

    #[test]
    fn klipy_byte_copies_and_bad_references_are_refused_with_their_stamps() {
        let bad = |extra: Value| {
            let mut entries = vec![];
            let mut ledger = serde_json::Map::new();
            for (i, e) in [
                // a KLIPY entry with a REAL file name (a byte copy)
                json!({ "id": "copy", "source": "klipy", "fileName": "abc.enc", "mimeType": "image/gif", "addedAt": 5 }),
                // a reference whose klipy object fails validation (host not allowed)
                json!({ "id": "evilref", "source": "klipy", "fileName": "klipy-ref", "mimeType": "image/gif", "addedAt": 5,
                        "klipy": { "slug": "x", "media": { "url": "https://evil.example/x.gif", "width": 1, "height": 1, "mime": "image/gif" } } }),
                // unsafe ids
                json!({ "id": "../../etc/passwd", "source": "local", "fileName": "x.enc", "mimeType": "image/gif", "addedAt": 5 }),
                // unknown source
                json!({ "id": "odd", "source": "mystery", "fileName": "x.enc", "mimeType": "image/gif", "addedAt": 5 }),
            ].into_iter().enumerate() {
                ledger.insert(e["id"].as_str().unwrap().to_owned(), json!(100 + i));
                entries.push(e);
            }
            json!({ "v": 1, "entries": entries, "ledger": ledger, "keys": extra.clone(), "files": extra }).to_string()
        };
        let r = decode_payload(&bad(json!({}))).unwrap();
        assert!(r.state.entries.is_empty(), "{:?}", r.state.entries);
        assert!(r.state.ledger.is_empty(), "a refusal must not leave a stamp that reads as a tombstone: {:?}", r.state.ledger);
    }

    #[test]
    fn malformed_entries_and_junk_are_dropped_not_repaired() {
        let raw = json!({ "v": 1, "entries": [
            5, null, "x", [], {},
            { "id": "", "fileName": "f", "mimeType": "m", "addedAt": 1 },
            { "id": "a", "fileName": "", "mimeType": "m", "addedAt": 1 },
            { "id": "b", "fileName": "f", "mimeType": 5, "addedAt": 1 },
            { "id": "c", "fileName": "f", "mimeType": "m", "addedAt": "1" },
            { "id": "d", "source": "local", "fileName": "d.enc", "mimeType": "image/gif", "addedAt": 7, "contentHash": "not-hex", "label": 5 }
        ], "ledger": { "d": 7, "neg": -5, "str": "x", "../x": 1 }, "keys": { "d": 5, "": "k" }, "files": [] }).to_string();
        let r = decode_payload(&raw).unwrap();
        assert_eq!(r.state.entries.len(), 1);
        assert_eq!(r.state.entries[0].content_hash, None, "bad hash dropped");
        assert_eq!(r.state.entries[0].label, None);
        assert_eq!(r.state.ledger.keys().cloned().collect::<Vec<_>>(), vec!["d".to_string()]);
        assert!(r.keys.is_empty() && r.files.is_empty());
        for bad in ["", "nope", "[]", "5", "null"] {
            assert!(decode_payload(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn klipy_references_never_carry_or_produce_bytes() {
        let k = klipy_ref_entry("11111111-1111-4111-8111-111111111111", "happy-dance-KLx9", 5);
        assert!(is_syncable(&k) && k.is_klipy_ref());
        assert_eq!(k.file_name, "klipy-ref");
        // Serialises as the contract's §7 object, with the reference and nothing else of weight.
        let j = serde_json::to_value(&k).unwrap();
        assert_eq!(j["source"], "klipy");
        assert!(j["klipy"]["media"]["url"].as_str().unwrap().starts_with("https://static1.klipy.com/"));
        assert!(j.get("contentHash").is_none());
        // Stored in the setting, not in the file table.
        assert!(klipy_setting_json(&[k.clone(), local_entry("l", 1)]).contains("happy-dance-KLx9"));
        assert!(!klipy_setting_json(&[k, local_entry("l", 1)]).contains("\"l\""), "only references go in gif.saved");
    }

    #[test]
    fn mime_is_clamped_to_images() {
        assert_eq!(safe_mime("IMAGE/GIF; charset=x"), "image/gif");
        assert_eq!(safe_mime("text/html"), "application/octet-stream");
        assert_eq!(safe_mime("image/svg+xml"), "application/octet-stream");
        assert_eq!(sniff_image(b"GIF89a....."), Some("image/gif"));
        assert_eq!(sniff_image(b"<svg xmlns=...>"), None);
    }
}

// ── backups (desktop vault `gifFavorites` / `gifKeys` / `gifLedger` + `gif:<id>` records) ─────

impl Engine {
    /// The library as a backup carries it: syncable entries whose sealed file is readable here (KLIPY
    /// references ride as metadata), their keys and ledger, and the files to write as `gif:<id>`.
    pub(crate) fn gif_backup_export(&self) -> Result<(Value, Value, Value, Vec<(String, std::path::PathBuf)>)> {
        let s = self.gif_state()?;
        let rows: BTreeMap<String, GifRow> = self.with_read(|st| own::gifs_all(st.conn()))?.into_iter().map(|r| (r.id.clone(), r)).collect();
        let (mut entries, mut keys, mut blobs, mut dropped) = (Vec::new(), serde_json::Map::new(), Vec::new(), BTreeSet::new());
        for g in &s.entries {
            if !is_syncable(g) { dropped.insert(g.id.clone()); continue; }
            if g.is_klipy_ref() { entries.push(g.clone()); continue; }
            match (rows.get(&g.id), files::file_path(self, SUB, &g.id)) {
                (Some(r), Some(path)) => {
                    keys.insert(g.id.clone(), Value::String(r.key_b64.clone()));
                    blobs.push((format!("gif:{}", g.id), path));
                    entries.push(g.clone());
                }
                _ => { dropped.insert(g.id.clone()); }
            }
        }
        let ledger: BTreeMap<String, i64> = s.ledger.into_iter().filter(|(id, _)| !dropped.contains(id)).collect();
        Ok((json!(entries), json!(ledger), Value::Object(keys), blobs))
    }

    /// Restore a backup's GIF library: the same merge a synced snapshot gets (an entry whose file
    /// does not open with its key is left out). `sealed`: id → the `.enc` bytes from `gif:<id>`.
    pub(crate) fn gif_backup_restore(&self, entries: &Value, ledger: &Value, keys: &Value, sealed: &BTreeMap<String, Vec<u8>>) -> Result<bool> {
        let files_b64: BTreeMap<&String, String> = sealed.iter().map(|(k, v)| (k, b64(v))).collect();
        let payload = json!({ "entries": entries, "ledger": ledger, "keys": keys, "files": files_b64 }).to_string();
        let remote = decode_payload(&payload)?;
        let changed = Gifs::apply(self, remote)?.changed;
        if changed { self.emit(EngineEvent::OwnDataChanged(SLOT.to_owned())); }
        Ok(changed)
    }
}
