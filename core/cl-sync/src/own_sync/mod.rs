//! Own-device sync — the personal data that follows one account between ITS devices, exactly as
//! the desktop client does it (`utils/ownSlotSync.ts` and the four services built on it).
//!
//! Each dataset is one opaque, client-encrypted snapshot in its own slot of the `/v1/history`
//! store. The server holds the bytes and can read none of them: the body is AES-256-GCM under a
//! fresh content key, and that key travels in a v3 E2EE envelope wrapped to this account's other
//! devices (`slot.rs`). Slots implemented here:
//!
//! | slot             | magic    | content                                                   | module     |
//! |------------------|----------|-----------------------------------------------------------|------------|
//! | `personal_saves` | `CLSAV1` | DM/group personal pins + channel "Save for me" (LWW)      | `saves`    |
//! | `gif_library`    | `CLGIF1` | saved GIFs: KLIPY references (metadata only) + GIF files   | `gifs`     |
//! | `personal_emojis`| `CLEMJ1` | My Emojis (+ the entrance sound, carried through opaquely) | `emojis`   |
//! | `profile_notes`  | `CLNOT1` | private notes on people (LWW + tombstones)                | `notes`    |
//!
//! | `achievements`   | `CLACH1` | per-device achievement counters + unlocks (a CRDT)         | `achievements` |
//! | `server_rail`    | `CLRAIL1`| the server rail: order + folders (whole-layout LWW)       | `rail`     |
//! | `card_styles`    | `CLSTY1` | "My styles" message-card library (per-item LWW + tombstones) | `card_styles` |
//! | `themes`         | `CLTHM1` | custom app-theme library (per-item LWW + tombstones)      | `themes`   |
//! | `mutes`          | `CLMUT1` | every mute: channel/category/server/DM/group (LWW + tombstones) | `mutes` |
//! | `personal_stickers` | `CLSTK1` | My stickers library (the My Emojis shape, 512 KiB cap)    | `stickers` |
//!
//! Desktop's cadence is mirrored: pull when the account connects and when the app returns to the
//! foreground (at most once a minute); publish a few seconds after a LOCAL change (debounced);
//! and republish without a local change only for an anti-entropy reason (`slot::republish_reason`),
//! at most once per 10 minutes per slot. Every pull is one metadata probe; the blob is downloaded
//! only when its revision changed. Everything is best-effort and never blocks local use: a failure
//! is a `Diagnostic`, and the local state is always already correct before sync runs.
pub(crate) mod files;
pub mod achievements;
/// `card_styles` (`CLSTY1`): the "My styles" message-card library.
pub mod card_styles;
pub mod emojis;
pub mod stickers;
pub mod gifs;
pub mod notes;
/// `server_rail` (`CLRAIL1`): the server rail layout, whole-layout LWW.
pub mod rail;
pub mod saves;
pub mod slot;
/// `themes` (`CLTHM1`): the custom app-theme library (app_theme).
pub mod themes;
/// `mutes` (`CLMUT1`): every notification mute, per-id LWW + tombstones (docs/specs/mute-sync.md).
pub mod mutes;
mod transport;

use std::future::Future;
use std::sync::Mutex;

use cl_crypto::blob;
use cl_crypto::encoding::b64;
use cl_crypto::envelope::{self, RecipientDevice, SenderIdentity};
use cl_net::api::now_ms;
use cl_store::repo;
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{json, Value};

use crate::engine::{Engine, EngineEvent};
use crate::{Result, SyncError};
use slot::{envelope_recipient_ids, is_own_sender, parse_frame, republish_reason, OwnIdentity, SenderClaim, SlotView, ANTI_ENTROPY_MIN_GAP_MS};

/// The slots this build syncs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnSlot {
    Saves,
    Gifs,
    Emojis,
    Notes,
    Achievements,
    Rail,
    CardStyles,
    Themes,
    Mutes,
    /// My stickers (`personal_stickers`, CLSTK1). Appended last so every earlier slot keeps its index.
    Stickers,
}

impl OwnSlot {
    pub const ALL: [OwnSlot; 10] = [OwnSlot::Saves, OwnSlot::Gifs, OwnSlot::Emojis, OwnSlot::Notes, OwnSlot::Achievements, OwnSlot::Rail, OwnSlot::CardStyles, OwnSlot::Themes, OwnSlot::Mutes, OwnSlot::Stickers];

    /// The slot a server `own_slot:changed {slot}` frame names, if this build syncs it.
    pub fn from_name(name: &str) -> Option<OwnSlot> {
        OwnSlot::ALL.into_iter().find(|s| s.name() == name)
    }

    /// The server's slot name (`apps/api/src/history/backup-slots.ts`).
    pub fn name(self) -> &'static str {
        match self {
            OwnSlot::Saves => saves::Saves::SLOT,
            OwnSlot::Gifs => gifs::Gifs::SLOT,
            OwnSlot::Emojis => emojis::Emojis::SLOT,
            OwnSlot::Notes => notes::Notes::SLOT,
            OwnSlot::Achievements => achievements::Achievements::SLOT,
            OwnSlot::Rail => rail::Rail::SLOT,
            OwnSlot::CardStyles => card_styles::CardStyles::SLOT,
            OwnSlot::Themes => themes::Themes::SLOT,
            OwnSlot::Mutes => mutes::Mutes::SLOT,
            OwnSlot::Stickers => stickers::Stickers::SLOT,
        }
    }

    fn index(self) -> usize {
        self as usize
    }

    /// Desktop's publish debounce per slot (3 s for saves and notes, 4 s for GIFs and emojis).
    fn debounce_ms(self) -> u64 {
        match self {
            OwnSlot::Saves | OwnSlot::Notes | OwnSlot::Achievements | OwnSlot::Rail | OwnSlot::CardStyles | OwnSlot::Themes | OwnSlot::Mutes => 3_000,
            OwnSlot::Gifs | OwnSlot::Emojis | OwnSlot::Stickers => 4_000,
        }
    }
}

/// Window-focus pulls are rate-limited to one a minute (desktop `FOCUS_MIN_GAP_MS`).
const FOCUS_MIN_GAP_MS: i64 = 60_000;
/// The largest slot blob this build will download (the container is held in memory twice while
/// it is decrypted). Desktop has no cap of its own; the server's body limit is the real bound.
pub const MAX_SLOT_BYTES: usize = 192 * 1024 * 1024;

// ── what a slot kind provides to the shared driver ─────────────────────────────────────────

/// The result of merging a downloaded snapshot into local state.
pub(crate) struct Applied<S> {
    /// Local state changed (the UI should re-read).
    pub changed: bool,
    /// The slot's content as published (kept in the view for anti-entropy).
    pub view_state: S,
}

/// A snapshot ready to encrypt.
pub(crate) struct Built<S> {
    pub payload_json: String,
    /// What was published (becomes the view).
    pub state: S,
}

pub(crate) trait SlotKind {
    const SLOT: &'static str;
    const MAGIC: &'static str;
    /// The part of the content anti-entropy compares (`Serialize` so a view can be persisted).
    type State: Clone + Serialize + DeserializeOwned + Send + 'static;
    type Remote: Send + 'static;

    /// The local state as a publish WOULD carry it (already filtered to what is publishable).
    fn local(e: &Engine) -> Result<Self::State>;
    fn is_empty(s: &Self::State) -> bool;
    fn merge(a: &Self::State, b: &Self::State) -> Self::State;
    fn same(a: &Self::State, b: &Self::State) -> bool;
    /// Validate and sanitize a decrypted payload. Untrusted: it came off the wire.
    fn decode(json: &str) -> Result<Self::Remote>;
    /// Materialise the remote into local storage (merge + persist). Blocking.
    fn apply(e: &Engine, remote: Self::Remote) -> Result<Applied<Self::State>>;
    /// Build the payload to publish. `None` = nothing to say. Blocking.
    fn build(e: &Engine, now: i64) -> Result<Option<Built<Self::State>>>;
    /// A reason to download although the slot revision is unchanged (e.g. emoji bytes were lost).
    fn needs_repair(_e: &Engine) -> bool {
        false
    }
}

/// Everything that touches the network. The real one is `Engine` (`transport.rs`); tests plug in
/// an in-memory server.
pub(crate) trait Transport: Send + Sync {
    /// The slot's `updated_at`, or `None` when it has never been written / the server has no such slot.
    fn slot_meta(&self, slot: &str) -> impl Future<Output = Result<Option<String>>> + Send;
    fn slot_download(&self, slot: &str) -> impl Future<Output = Result<Option<Vec<u8>>>> + Send;
    fn slot_upload(&self, slot: &str, bytes: Vec<u8>) -> impl Future<Output = Result<()>> + Send;
    /// This account's devices and identity keys (claims no prekeys); `None` when the lookup failed.
    fn own_identities(&self) -> impl Future<Output = Result<Option<Vec<OwnIdentity>>>> + Send;
    /// Wrap material for this account's OTHER devices. Claims one-time prekeys: only call on a publish.
    fn own_devices(&self) -> impl Future<Output = Result<Vec<RecipientDevice>>> + Send;
}

// ── persisted bookkeeping ──────────────────────────────────────────────────────────────────

fn view_key(slot: &str) -> String {
    format!("own_sync:view:{slot}")
}
fn key_cache_key(slot: &str) -> String {
    format!("own_sync:key:{slot}")
}

fn load_view<K: SlotKind>(e: &Engine) -> Option<SlotView<K::State>> {
    let raw = e.meta(&view_key(K::SLOT)).ok().flatten()?;
    serde_json::from_str(&raw).ok()
}

fn save_view<K: SlotKind>(e: &Engine, view: Option<&SlotView<K::State>>) {
    let _ = e.with_store(|s| match view.and_then(|v| serde_json::to_string(v).ok()) {
        Some(j) => repo::meta_set(s.conn(), &view_key(K::SLOT), &j),
        None => repo::meta_delete(s.conn(), &view_key(K::SLOT)),
    });
}

// ── envelope: wrap and unwrap the content key ──────────────────────────────────────────────

/// A content key we already opened, keyed by the envelope's ephemeral key. A snapshot's key
/// envelope can be opened ONCE (its one-time prekey is burned and its ephemeral key joins the
/// replay ledger), so without this a crash between opening and applying would leave the snapshot
/// unreadable on this device until another device republished it.
struct CachedKey {
    eph: String,
    key_b64: String,
    sender_device: Option<String>,
}

fn load_cached_key(e: &Engine, slot: &str) -> Option<CachedKey> {
    let v: Value = serde_json::from_str(&e.meta(&key_cache_key(slot)).ok().flatten()?).ok()?;
    Some(CachedKey {
        eph: v.get("eph")?.as_str()?.to_owned(),
        key_b64: v.get("k")?.as_str()?.to_owned(),
        sender_device: v.get("sd").and_then(Value::as_str).map(str::to_owned),
    })
}

fn store_cached_key(e: &Engine, slot: &str, c: &CachedKey) {
    let j = json!({ "eph": c.eph, "k": c.key_b64, "sd": c.sender_device }).to_string();
    let _ = e.with_store(|s| repo::meta_set(s.conn(), &key_cache_key(slot), &j));
}

/// Open the slot's key envelope with this device's prekeys and check that one of OUR devices wrote
/// it. Returns `(content key b64, sender device)`.
async fn unwrap_key<T: Transport>(e: &Engine, t: &T, slot: &str, envelope_b64: &str) -> Result<(String, Option<String>)> {
    let eph = envelope::peek_eph_key(envelope_b64).map_err(|e| SyncError::Crypto(e.to_string()))?;
    if let Some(c) = load_cached_key(e, slot).filter(|c| c.eph == eph) {
        return Ok((c.key_b64, c.sender_device));
    }
    let (Some(me), Some(my_device)) = (e.user_id(), e.device_id()) else { return Err(SyncError::State("not signed in".into())) };
    // Identities FIRST: the envelope can be opened once, so failing before it leaves it untouched
    // for the next attempt.
    let identities = t.own_identities().await?.ok_or_else(|| SyncError::State("could not list this account's devices".into()))?;
    if e.with_store(|s| repo::eph_seen(s.conn(), &eph)).unwrap_or(false) {
        return Err(SyncError::Crypto("this snapshot's key envelope was already opened".into()));
    }
    let dec = e.open_envelope(envelope_b64, &my_device).map_err(|er| SyncError::Crypto(er.to_string()))?;
    let _ = e.with_store(|s| -> cl_store::Result<()> {
        repo::eph_mark(s.conn(), &dec.eph_key_b64, now_ms())?;
        if let Some(id) = dec.otp_consumed {
            repo::delete_prekey(s.conn(), "otp", id)?;
        }
        Ok(())
    });
    let claim = SenderClaim { user_id: dec.sender_user_id.clone(), device_id: dec.sender_device_id.clone(), identity_pub_b64: Some(dec.sender_identity_pub_b64.clone()) };
    if !is_own_sender(&claim, &me, &identities) {
        return Err(SyncError::Crypto("snapshot was not written by one of this account's devices".into()));
    }
    let content: Value = serde_json::from_str(&dec.content_json).map_err(|_| SyncError::Crypto("key envelope content".into()))?;
    let key_b64 = content.get("k").and_then(Value::as_str).filter(|k| !k.is_empty()).ok_or_else(|| SyncError::Crypto("no key in envelope".into()))?.to_owned();
    store_cached_key(e, slot, &CachedKey { eph, key_b64: key_b64.clone(), sender_device: dec.sender_device_id.clone() });
    Ok((key_b64, dec.sender_device_id))
}

fn decrypt_body(key_b64: &str, body: &[u8]) -> Result<String> {
    let key = blob::file_key_from_b64(key_b64).map_err(|e| SyncError::Crypto(e.to_string()))?;
    let plain = blob::decrypt_with_key(key.as_ref(), body).map_err(|e| SyncError::Crypto(e.to_string()))?;
    String::from_utf8(plain.to_vec()).map_err(|_| SyncError::Crypto("snapshot is not UTF-8".into()))
}

// ── the driver: pull, then publish when there is a reason ──────────────────────────────────

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RunOutcome {
    pub pulled: bool,
    pub applied: bool,
    pub published: bool,
    /// A publish was attempted and failed: the caller keeps the change pending and retries.
    pub publish_failed: bool,
}

fn slot_index(name: &str) -> Option<usize> {
    OwnSlot::ALL.into_iter().find(|s| s.name() == name).map(OwnSlot::index)
}

/// Probe the slot; if it changed, download, verify, decrypt and merge. Never publishes.
/// Returns whether local state changed.
async fn pull<K: SlotKind, T: Transport>(e: &Engine, t: &T) -> Result<bool> {
    let view = load_view::<K>(e);
    let Some(updated_at) = t.slot_meta(K::SLOT).await? else {
        save_view::<K>(e, None);
        return Ok(false);
    };
    if view.as_ref().is_some_and(|v| v.updated_at == updated_at) && !K::needs_repair(e) {
        return Ok(false);
    }
    let idx = slot_index(K::SLOT);
    if let Some(i) = idx {
        let b = e.own_sync.pull_backoff.lock().unwrap();
        if b[i].revision == updated_at && own_clock_ms() < b[i].until_ms {
            return Ok(false);
        }
    }
    match pull_snapshot::<K, T>(e, t, updated_at.clone()).await {
        Ok(changed) => {
            if let Some(i) = idx { e.own_sync.pull_backoff.lock().unwrap()[i] = PullBackoff::default(); }
            Ok(changed)
        }
        Err(err) => {
            if let Some(i) = idx {
                let mut all = e.own_sync.pull_backoff.lock().unwrap();
                let b = &mut all[i];
                if b.revision != updated_at { *b = PullBackoff { revision: updated_at, ..PullBackoff::default() }; }
                b.until_ms = own_clock_ms() + PULL_BACKOFF_MS[(b.streak as usize).min(PULL_BACKOFF_MS.len() - 1)];
                b.streak = b.streak.saturating_add(1);
            }
            Err(err)
        }
    }
}

/// The download-and-merge half of [`pull`] (the revision probe already said the slot changed).
async fn pull_snapshot<K: SlotKind, T: Transport>(e: &Engine, t: &T, updated_at: String) -> Result<bool> {
    let Some(bytes) = t.slot_download(K::SLOT).await?.filter(|b| !b.is_empty()) else {
        save_view::<K>(e, None);
        return Ok(false);
    };
    let (envelope_b64, body) = parse_frame(K::MAGIC, &bytes).map_err(|er| SyncError::State(er.to_string()))?;
    let recipients = envelope_recipient_ids(&envelope_b64);
    let (key_b64, publisher) = match unwrap_key(e, t, K::SLOT, &envelope_b64).await {
        Ok(k) => k,
        Err(err) => {
            // Not addressed to this device yet (it is newer than the snapshot), not written by one
            // of our devices, or the device list was unreachable. Nothing to merge — and this
            // device must not republish over a slot it never read.
            e.emit(EngineEvent::Diagnostic(format!("own-sync {}: snapshot not readable here ({err})", K::SLOT)));
            save_view::<K>(e, Some(&SlotView { updated_at, recipients, publisher: None, state: None }));
            return Ok(false);
        }
    };
    let plain = decrypt_body(&key_b64, body)?;
    let remote = K::decode(&plain)?;
    let eng = e.arc();
    let applied = tokio::task::spawn_blocking(move || K::apply(&eng, remote)).await.map_err(|_| SyncError::State("sync task failed".into()))??;
    save_view::<K>(e, Some(&SlotView { updated_at, recipients, publisher, state: Some(applied.view_state) }));
    if applied.changed {
        e.emit(EngineEvent::OwnDataChanged(K::SLOT.to_owned()));
    }
    Ok(applied.changed)
}

/// Publish the local data wrapped to this account's other devices. `false` when there is nobody
/// to publish to (a single-device account does not upload a blob nobody can read).
async fn publish<K: SlotKind, T: Transport>(e: &Engine, t: &T) -> Result<bool> {
    let (Some(me), Some(my_device)) = (e.user_id(), e.device_id()) else { return Ok(false) };
    // Non-claiming check first: the prekey bundle below spends a one-time prekey per device.
    if let Some(ids) = t.own_identities().await? {
        if !ids.iter().any(|d| d.device_id != my_device) {
            return Ok(false);
        }
    }
    let devices: Vec<RecipientDevice> = t.own_devices().await?.into_iter().filter(|d| d.device_id != my_device && !d.spk_pub_b64.is_empty()).collect();
    if devices.is_empty() {
        return Ok(false);
    }
    let eng = e.arc();
    let now = now_ms();
    let Some(built) = tokio::task::spawn_blocking(move || K::build(&eng, now)).await.map_err(|_| SyncError::State("sync task failed".into()))?? else { return Ok(false) };

    let key = blob::generate_file_key();
    let body = blob::encrypt_with_key(key.as_ref(), built.payload_json.as_bytes()).map_err(|er| SyncError::Crypto(er.to_string()))?;
    let identity = e.identity()?;
    let identity_pub = b64(identity.verifying_key().as_bytes());
    let sender = SenderIdentity { signing_key: &identity, identity_pub_b64: &identity_pub, user_id: &me, device_id: Some(&my_device) };
    let key_json = json!({ "k": b64(key.as_ref()) }).to_string();
    let enc = envelope::encrypt_for_devices(&key_json, &sender, &devices, None).map_err(|er| SyncError::Crypto(er.to_string()))?;
    t.slot_upload(K::SLOT, slot::frame(K::MAGIC, &enc.envelope_b64, &body)).await?;

    // Our own upload is now the slot: record it so the next probe does not download what we wrote.
    if let Some(updated_at) = t.slot_meta(K::SLOT).await? {
        save_view::<K>(e, Some(&SlotView { updated_at, recipients: envelope_recipient_ids(&enc.envelope_b64), publisher: Some(my_device), state: Some(built.state) }));
    }
    Ok(true)
}

/// One sync of one slot: pull first (publishing without merging would overwrite the slot with a
/// view that never saw the other devices' changes), then publish when `dirty`, or when the
/// anti-entropy check finds a reason (and `anti_entropy_ok`: it is rate-limited by the caller).
pub(crate) async fn sync_slot<K: SlotKind, T: Transport>(e: &Engine, t: &T, dirty: bool, anti_entropy_ok: bool) -> RunOutcome {
    let mut out = RunOutcome::default();
    // card_styles (contract §4): an API without the slot (400) suspends this slot for 30 minutes, silently;
    // a dirty change stays pending and is retried after that.
    if (K::SLOT == card_styles::SLOT || K::SLOT == themes::SLOT || K::SLOT == mutes::SLOT || K::SLOT == stickers::SLOT) && transport::slot_unavailable(K::SLOT, own_clock_ms()) {
        out.publish_failed = dirty;
        return out;
    }
    match pull::<K, T>(e, t).await {
        Ok(changed) => {
            out.pulled = true;
            out.applied = changed;
        }
        Err(err) => e.emit(EngineEvent::Diagnostic(format!("own-sync {}: pull failed ({err})", K::SLOT))),
    }

    let mut do_publish = dirty;
    if !do_publish && out.pulled && anti_entropy_ok {
        let check = async {
            let local = K::local(e)?;
            let own: Option<Vec<String>> = t.own_identities().await?.map(|v| v.into_iter().map(|d| d.device_id).collect());
            let view = load_view::<K>(e);
            let my_device = e.device_id().unwrap_or_default();
            Ok::<_, SyncError>(republish_reason(view.as_ref(), &local, K::is_empty, K::merge, K::same, own.as_deref(), &my_device))
        };
        match check.await {
            Ok(r) => do_publish = r != slot::RepublishReason::None,
            Err(err) => e.emit(EngineEvent::Diagnostic(format!("own-sync {}: anti-entropy check failed ({err})", K::SLOT))),
        }
    }
    // A LOCAL change is published even when the pull failed: gating it on the pull would deadlock
    // an account on a slot nobody can read. Replacing a slot this device did not see is safe under
    // LWW — what it lacked is still on the device that has it, whose anti-entropy republishes it.
    // card_styles: a pull that just met an API without the slot publishes nothing either (a publish would claim
    // the other devices' one-time prekeys for an upload the server refuses).
    if do_publish && (K::SLOT == card_styles::SLOT || K::SLOT == themes::SLOT || K::SLOT == mutes::SLOT || K::SLOT == stickers::SLOT) && transport::slot_unavailable(K::SLOT, own_clock_ms()) {
        out.publish_failed = dirty;
        return out;
    }
    if do_publish {
        match publish::<K, T>(e, t).await {
            Ok(p) => out.published = p,
            Err(err) => {
                out.publish_failed = true;
                e.emit(EngineEvent::Diagnostic(format!("own-sync {}: publish failed ({err})", K::SLOT)));
            }
        }
    }
    out
}

/// The scheduler's clock (rate limits, gaps). Wall-clock time; in tests it also advances with
/// Tokio's paused clock so a test can "wait" ten minutes without waiting.
#[cfg(not(test))]
fn own_clock_ms() -> i64 {
    now_ms()
}
#[cfg(test)]
fn own_clock_ms() -> i64 {
    // One process-wide anchor (wall ms + a std Instant). Each test runs on its own paused runtime whose Instant starts at a
    // different real time, so the reading is the SIGNED distance of tokio's (paused) now from the anchor. (The earlier
    // `BASE.elapsed()` saturated to 0 whenever another test's runtime had set BASE later than this one's clock, so the
    // virtual time of a test silently stopped counting under parallel load.)
    static ANCHOR: std::sync::OnceLock<(i64, std::time::Instant)> = std::sync::OnceLock::new();
    let (wall0, a0) = *ANCHOR.get_or_init(|| (now_ms(), std::time::Instant::now()));
    let t = tokio::time::Instant::now().into_std();
    let delta = if t >= a0 { t.duration_since(a0).as_millis() as i64 } else { -(a0.duration_since(t).as_millis() as i64) };
    wall0 + delta
}

/// Per-slot scheduling state: single flight, the dirty flag, the debounce generation.
#[derive(Default, Clone, Copy)]
struct SlotRt {
    in_flight: bool,
    again: bool,
    /// A request that arrived during a run was forced (an explicit "sync now"): the next pass is too.
    force_again: bool,
    dirty: bool,
    debounce_gen: u64,
    retry_gen: u64,
    /// Consecutive failed publishes (drives the retry back-off); a success or a new edit resets it.
    fail_streak: u32,
    last_anti_entropy_ms: i64,
}

/// A failed publish (or a run that could not start) is retried by itself: 15 s, 30 s, 1 min, 2 min,
/// then every 5 min — only while the app is in the foreground. Desktop leaves a failed publish
/// dirty until the next focus/poll; with no periodic trigger that would be "until the next edit".
const RETRY_MS: [u64; 5] = [15_000, 30_000, 60_000, 120_000, 300_000];
/// Foreground-only pull poll (desktop's `server_rail` hook: `POLL_MS = 5 * 60_000`). One metadata
/// GET per slot, and nothing at all while the app is in the background.
pub(crate) const POLL_MS: u64 = 5 * 60_000;
/// Desktop `SOON_MIN_GAP_MS` (`usePersonalSavesSync`): channel switch / pinned panel.
pub(crate) const SURFACE_SAVES_GAP_MS: i64 = 30_000;
/// GIF picker open: desktop has no gap; this only folds a double open into one probe.
pub(crate) const SURFACE_GIFS_GAP_MS: i64 = 5_000;
/// A burst of `own_slot:changed` nudges for one slot is one run a second.
pub(crate) const NUDGE_MIN_GAP_MS: i64 = 1_000;

/// After a snapshot download or decode fails (the slot probe worked, so the network is up), the next attempts at the SAME revision wait:
/// 1 min, 2, 5, 15, 30, then hourly. Without it a snapshot this build cannot read ("response is larger than allowed", a bad frame) was
/// re-downloaded on every focus, poll tick, nudge and picker open, failing identically each time (crash report 9d57c1bb: seven in a row).
/// A new revision (another device wrote the slot), an explicit "sync now", and a success all reset it.
pub(crate) const PULL_BACKOFF_MS: [i64; 6] = [60_000, 120_000, 300_000, 900_000, 1_800_000, 3_600_000];

#[derive(Default, Clone)]
struct PullBackoff {
    streak: u32,
    until_ms: i64,
    /// The slot revision (`updated_at`) the failures were for.
    revision: String,
}

#[derive(Default)]
pub(crate) struct OwnSyncState {
    slots: Mutex<[SlotRt; 10]>,
    pull_backoff: Mutex<[PullBackoff; 10]>,
    last_focus_ms: std::sync::atomic::AtomicI64,
    /// The last time every slot was pulled (any trigger): the poll skips a tick that follows one.
    last_pull_ms: std::sync::atomic::AtomicI64,
    /// The app is in the foreground (`set_attention`/`nudge`): gates the poll and the retries.
    pub(crate) foreground: std::sync::atomic::AtomicBool,
    /// Which poll loop is current; a newer one (or a sign-out) makes older ones stand down.
    poll_gen: std::sync::atomic::AtomicU64,
    /// Per slot: when its last run started (any trigger). The surface-open gap rules read it.
    last_run_ms: [std::sync::atomic::AtomicI64; 10],
    /// Per slot: a trailing nudge run is already scheduled (a burst of `own_slot:changed` frames is ONE trailing run).
    nudge_trailing: [std::sync::atomic::AtomicBool; 10],
    /// The host's runtime. Platform calls (FFI) arrive on threads that are not inside it, and a
    /// debounce timer that cannot be armed there loses the wake-up for that edit.
    runtime: Mutex<Option<tokio::runtime::Handle>>,
    /// Woken whenever a slot's run finishes (`sync_own_now` waits on it).
    idle: tokio::sync::Notify,
    /// Serialises a user's edit of a multi-step dataset (GIF library, My Emojis) against an adopt of
    /// a remote snapshot into it: each is a read-merge-write that the other would clobber.
    edit_lock: Mutex<()>,
    #[cfg(test)]
    pub(crate) test_net: Mutex<Option<std::sync::Arc<tests::Net>>>,
}

impl OwnSyncState {
    /// Sign-out: no slot stays in flight, dirty or debounced for the next account.
    pub(crate) fn reset(&self) {
        use std::sync::atomic::Ordering::Relaxed;
        let mut g = self.slots.lock().unwrap();
        for s in g.iter_mut() {
            // pending debounce/retry timers see a new generation and stand down
            *s = SlotRt { debounce_gen: s.debounce_gen + 1, retry_gen: s.retry_gen + 1, ..Default::default() };
        }
        self.last_focus_ms.store(0, Relaxed);
        self.last_pull_ms.store(0, Relaxed);
        self.poll_gen.fetch_add(1, Relaxed);
        drop(g);
        self.idle.notify_waiters();
    }

    fn any_dirty(&self) -> bool {
        self.slots.lock().unwrap().iter().any(|s| s.dirty)
    }
}

impl Engine {
    fn own_ready(&self) -> bool {
        self.is_signed_in() && self.device_id().is_some() && self.identity().is_ok()
    }

    /// Give own-device sync the host's runtime. A local edit arrives on whatever thread the UI
    /// called in on (a uniffi call is not inside Tokio); without this its debounce timer cannot
    /// be armed and the edit waits for the next connect/foreground to be published.
    pub fn set_runtime_handle(&self, h: tokio::runtime::Handle) {
        *self.own_sync.runtime.lock().unwrap() = Some(h);
    }

    /// Held for the whole read-modify-write of a GIF/emoji edit and of an adopt into those datasets.
    pub(crate) fn own_edit_guard(&self) -> std::sync::MutexGuard<'_, ()> {
        self.own_sync.edit_lock.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub(crate) fn own_rt(&self) -> Option<tokio::runtime::Handle> {
        tokio::runtime::Handle::try_current().ok().or_else(|| self.own_sync.runtime.lock().unwrap().clone())
    }

    /// A local change to `slot`'s data happened: publish it a few seconds from now (a burst of
    /// changes uploads once). Without any runtime (unit tests that drive `sync_own_now`) the flag
    /// alone is set, and the next sync of any kind publishes it.
    pub fn own_sync_changed(&self, slot: OwnSlot) {
        let gen = {
            let mut rt = self.own_sync.slots.lock().unwrap();
            let s = &mut rt[slot.index()];
            s.dirty = true;
            s.fail_streak = 0;
            s.debounce_gen += 1;
            s.debounce_gen
        };
        self.arm_own_timer(slot, slot.debounce_ms(), gen, false);
    }

    /// Run `slot` after `delay_ms` unless a newer timer of the same kind superseded this one.
    fn arm_own_timer(&self, slot: OwnSlot, delay_ms: u64, gen: u64, retry: bool) {
        let Some(handle) = self.own_rt() else { return };
        let me = self.me.clone();
        handle.spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
            let Some(e) = me.upgrade() else { return };
            let current = {
                let rt = e.own_sync.slots.lock().unwrap();
                let s = &rt[slot.index()];
                if retry { s.retry_gen == gen } else { s.debounce_gen == gen }
            };
            if current {
                e.run_own_slot(slot, false).await;
            }
        });
    }

    /// A publish failed (or the run could not start with a change pending): try again with back-off,
    /// while the app is in the foreground. In the background the next foreground/connect publishes it.
    fn own_schedule_retry(&self, slot: OwnSlot) {
        let (delay, gen) = {
            let mut rt = self.own_sync.slots.lock().unwrap();
            let s = &mut rt[slot.index()];
            if !s.dirty {
                return;
            }
            let delay = RETRY_MS[(s.fail_streak as usize).min(RETRY_MS.len() - 1)];
            s.fail_streak = s.fail_streak.saturating_add(1);
            s.retry_gen += 1;
            (delay, s.retry_gen)
        };
        if self.own_sync.foreground.load(std::sync::atomic::Ordering::Relaxed) {
            self.arm_own_timer(slot, delay, gen, true);
        }
    }

    /// Pull every slot (and publish what is due). Called when the gateway connects.
    pub(crate) fn spawn_own_sync(&self) {
        if !self.own_ready() {
            return;
        }
        let Some(handle) = self.own_rt() else { return };
        self.own_sync.last_pull_ms.store(own_clock_ms(), std::sync::atomic::Ordering::Relaxed);
        let e = self.arc();
        handle.spawn(async move {
            for slot in OwnSlot::ALL {
                e.run_own_slot(slot, false).await;
            }
        });
    }

    /// The app came to the foreground: pull again, at most once a minute (desktop's focus rule) —
    /// except that an edit still waiting to be published goes out at once.
    pub(crate) fn own_sync_on_foreground(&self) {
        self.own_sync_set_foreground(true);
        let now = own_clock_ms();
        let last = self.own_sync.last_focus_ms.load(std::sync::atomic::Ordering::Relaxed);
        if now - last >= FOCUS_MIN_GAP_MS || self.own_sync.any_dirty() {
            self.own_sync.last_focus_ms.store(now, std::sync::atomic::Ordering::Relaxed);
            self.spawn_own_sync();
        }
    }

    /// A screen that shows own-device data just opened (desktop's "surface" triggers; nothing else on desktop pulls
    /// by surface): `"saves"` = a channel was opened or the Pinned panel expanded (`usePersonalSavesSync.syncSoon`,
    /// at most every 30 s per slot, counted from the slot's last run of ANY kind); `"gifs"` = the GIF picker opened
    /// (`useGifLibrarySync.syncNow`, no gap on desktop; here a 5 s coalesce so a double open is one probe). Anything
    /// else is ignored. Cheap by construction: one `slot meta` probe, the blob only when its revision changed; a run
    /// already in flight absorbs it. Never forced, so the anti-entropy limit still applies to any publish.
    pub fn own_sync_surface(&self, surface: &str) {
        let (slot, gap) = match surface {
            "saves" => (OwnSlot::Saves, SURFACE_SAVES_GAP_MS),
            "gifs" => (OwnSlot::Gifs, SURFACE_GIFS_GAP_MS),
            _ => return,
        };
        if !self.own_ready() {
            return;
        }
        let last = self.own_sync.last_run_ms[slot.index()].load(std::sync::atomic::Ordering::Relaxed);
        if own_clock_ms() - last < gap {
            return;
        }
        let Some(handle) = self.own_rt() else { return };
        // Claim the window now so two quick opens before the task starts are one run.
        self.own_sync.last_run_ms[slot.index()].store(own_clock_ms(), std::sync::atomic::Ordering::Relaxed);
        let e = self.arc();
        handle.spawn(async move { e.run_own_slot(slot, false).await });
    }

    /// The server said another of this account's devices wrote `slot` (`own_slot:changed`, docs/specs/mute-sync.md): pull it now.
    /// One metadata probe, the blob only when its revision differs, so a nudge for a revision this device already holds costs one
    /// small request. Coalesced to one run per second per slot, unforced (never publishes beyond the usual anti-entropy rule), and
    /// ignored for a slot this build does not sync. Works in the background too (a connected phone that is not on screen).
    pub(crate) fn own_sync_on_nudge(&self, slot_name: &str) {
        let Some(slot) = OwnSlot::from_name(slot_name) else { return };
        if !self.own_ready() { return; }
        let now = own_clock_ms();
        let last = self.own_sync.last_run_ms[slot.index()].load(std::sync::atomic::Ordering::Relaxed);
        let Some(handle) = self.own_rt() else { return };
        let e = self.arc();
        if now - last < NUDGE_MIN_GAP_MS {
            // Inside the gap: one trailing run at its end (a second nudge inside the gap lands on the same run: single flight).
            if self.own_sync.nudge_trailing[slot.index()].swap(true, std::sync::atomic::Ordering::SeqCst) { return; }
            let wait = (NUDGE_MIN_GAP_MS - (now - last)) as u64;
            handle.spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(wait)).await;
                e.own_sync.nudge_trailing[slot.index()].store(false, std::sync::atomic::Ordering::SeqCst);
                e.run_own_slot(slot, false).await
            });
            return;
        }
        self.own_sync.last_run_ms[slot.index()].store(now, std::sync::atomic::Ordering::Relaxed);
        handle.spawn(async move { e.run_own_slot(slot, false).await });
    }

    /// Foreground/background (`set_attention`, `nudge`). Foreground starts the 5-minute pull poll;
    /// background stops it (the loop notices at its next tick and ends: no timer outlives the screen).
    pub(crate) fn own_sync_set_foreground(&self, fg: bool) {
        use std::sync::atomic::Ordering::Relaxed;
        let was = self.own_sync.foreground.swap(fg, Relaxed);
        if !fg || was {
            return;
        }
        let gen = self.own_sync.poll_gen.fetch_add(1, Relaxed) + 1;
        let Some(handle) = self.own_rt() else { return };
        let me = self.me.clone();
        handle.spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_millis(POLL_MS)).await;
                let Some(e) = me.upgrade() else { return };
                if e.own_sync.poll_gen.load(Relaxed) != gen || !e.own_sync.foreground.load(Relaxed) {
                    return;
                }
                // Coalesce: a connect/focus pull inside the last half interval already did this.
                if own_clock_ms() - e.own_sync.last_pull_ms.load(Relaxed) >= (POLL_MS / 2) as i64 {
                    e.spawn_own_sync();
                }
            }
        });
    }

    /// Sync every slot now and wait for it: pull, and publish whatever is pending or behind
    /// (the anti-entropy rate limit does not apply to an explicit request). A slot that is already
    /// running is waited for, and then goes round once more, so "synced" is never reported while
    /// the run that was supposed to do the work is still in the air.
    pub async fn sync_own_now(&self) -> Result<()> {
        if !self.own_ready() {
            return Err(SyncError::State("not signed in".into()));
        }
        for slot in OwnSlot::ALL {
            self.run_own_slot(slot, true).await;
        }
        Ok(())
    }

    /// Run one slot against the real server, single-flight (a request during a run makes it loop once more).
    /// A `forced` request waits for the slot to be idle; an unforced one (timers, polls) returns at once.
    pub(crate) async fn run_own_slot(&self, slot: OwnSlot, forced: bool) {
        #[cfg(test)]
        {
            let net = self.own_sync.test_net.lock().unwrap().clone();
            if let Some(net) = net {
                return self.run_own_slot_with(slot, forced, &net).await;
            }
        }
        self.run_own_slot_with(slot, forced, self).await
    }

    pub(crate) async fn run_own_slot_with<T: Transport>(&self, slot: OwnSlot, forced: bool, t: &T) {
        // 0xdead10cc: a suspended process neither pulls nor publishes own-device data (the dirty flag stays; any later sync publishes).
        if self.db_refused() { return; }
        if !self.own_ready() {
            self.own_schedule_retry(slot);
            return;
        }
        let started = {
            let mut rt = self.own_sync.slots.lock().unwrap();
            let s = &mut rt[slot.index()];
            if s.in_flight {
                s.again = true;
                s.force_again |= forced;
                false
            } else {
                s.in_flight = true;
                true
            }
        };
        if !started {
            if forced {
                self.own_wait_idle(slot).await;
            }
            return;
        }
        self.own_sync.last_run_ms[slot.index()].store(own_clock_ms(), std::sync::atomic::Ordering::Relaxed);
        // An explicit "sync now" tries a snapshot that failed before, whatever the back-off says.
        if forced { self.own_sync.pull_backoff.lock().unwrap()[slot.index()] = PullBackoff::default(); }
        loop {
            let (dirty, anti_ok) = {
                let mut rt = self.own_sync.slots.lock().unwrap();
                let s = &mut rt[slot.index()];
                s.again = false;
                let ok = forced || s.force_again || own_clock_ms() - s.last_anti_entropy_ms >= ANTI_ENTROPY_MIN_GAP_MS;
                s.force_again = false;
                let d = s.dirty;
                s.dirty = false;
                (d, ok)
            };
            let out = match slot {
                OwnSlot::Saves => sync_slot::<saves::Saves, T>(self, t, dirty, anti_ok).await,
                OwnSlot::Gifs => sync_slot::<gifs::Gifs, T>(self, t, dirty, anti_ok).await,
                OwnSlot::Emojis => sync_slot::<emojis::Emojis, T>(self, t, dirty, anti_ok).await,
                OwnSlot::Notes => sync_slot::<notes::Notes, T>(self, t, dirty, anti_ok).await,
                OwnSlot::Achievements => sync_slot::<achievements::Achievements, T>(self, t, dirty, anti_ok).await,
                OwnSlot::Rail => sync_slot::<rail::Rail, T>(self, t, dirty, anti_ok).await,
                OwnSlot::CardStyles => sync_slot::<card_styles::CardStyles, T>(self, t, dirty, anti_ok).await,
                OwnSlot::Themes => sync_slot::<themes::Themes, T>(self, t, dirty, anti_ok).await,
                OwnSlot::Mutes => sync_slot::<mutes::Mutes, T>(self, t, dirty, anti_ok).await,
                OwnSlot::Stickers => sync_slot::<stickers::Stickers, T>(self, t, dirty, anti_ok).await,
            };
            let (done, failed) = {
                let mut rt = self.own_sync.slots.lock().unwrap();
                let s = &mut rt[slot.index()];
                // A failed upload stays pending. "Nobody to tell" is not a failure: a single-device
                // account has nothing pending, and a device that appears later is caught by anti-entropy.
                if out.publish_failed {
                    s.dirty = true;
                } else if out.published {
                    s.fail_streak = 0;
                }
                if out.published && !dirty {
                    s.last_anti_entropy_ms = own_clock_ms();
                }
                let done = !s.again;
                if done {
                    s.in_flight = false;
                }
                (done, out.publish_failed)
            };
            if failed {
                self.own_schedule_retry(slot);
            }
            if done {
                self.own_sync.idle.notify_waiters();
                break;
            }
        }
    }

    async fn own_wait_idle(&self, slot: OwnSlot) {
        loop {
            let notified = self.own_sync.idle.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if !self.own_sync.slots.lock().unwrap()[slot.index()].in_flight {
                return;
            }
            notified.await;
        }
    }
}

#[cfg(test)]
mod tests;
