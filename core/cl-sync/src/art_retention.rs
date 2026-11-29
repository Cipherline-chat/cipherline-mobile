//! PERMANENT server emojis and stickers (owner 2026-11-26: "these should never delete. Once they're sent it should be like a message").
//!
//! Three things, all on the phone, none needing a server change:
//!  1. RETRY: a list or image that failed to load is *unknown*, never "deleted". Only an authoritative answer settles a list
//!     (`settles`). Unknown retries on desktop's back-off (`retry_delay_ms`: 2s, 8s, 20s, 60s, 120s), one task per server in flight.
//!  2. ARCHIVE: every emoji / sticker row ever seen in a server's list (id, name, the image's key material) is kept in the database
//!     under its id, whatever later lists say, so an item the server later removes still resolves by id from the cached image.
//!     Resolution is by id, not by the open server (`archived`).
//!  3. IMAGE CACHE: a displayed image stays on disk (sealed, app-private) with an LRU size cap. A cache miss is a refetch, never a
//!     deletion; nothing removes an image because a list stopped naming it any more.
//!
//! API dependency: today's prod API hard-deletes the row and its attachment, so an item that was NEVER displayed on this phone before
//! the server deleted it cannot be recovered. Once the monorepo `emoji-sticker-permanent` API is on prod, `art_resolve.rs`
//! (`remote_resolve_by_id` + the batched flush) asks the server by id, retired items included; until then it switches itself off.
use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use cl_store::repo;
use serde::{Deserialize, Serialize};

use crate::engine::Engine;
use crate::server_emoji::ServerEmoji;
use crate::SyncError;

/// Desktop `fetchListWithRetry` back-off.
pub const RETRY_MS: [u64; 5] = [2_000, 8_000, 20_000, 60_000, 120_000];
/// Largest the sealed image cache may grow (emoji <= 256 KiB, sticker <= 512 KiB each) before the least recently used go.
pub const IMAGE_CACHE_CAP_BYTES: u64 = 128 * 1024 * 1024;
/// The archive keeps at most this many rows (a row is a few hundred bytes), least recently seen dropped first.
pub const ARCHIVE_MAX: usize = 6000;
const ARCHIVE_KEY: &str = "server_art_archive_v1";
const IMAGE_SUB: &str = "server_emojis";

/// Delay before try `attempt` (0-based); stays at the last step (120 s) forever after.
pub fn retry_delay_ms(attempt: u32) -> u64 { RETRY_MS[(attempt as usize).min(RETRY_MS.len() - 1)] }

/// Does a failed list fetch settle the list (as "empty / not a member")? Only an authoritative refusal does. Offline, timeout,
/// 429, 5xx, a 401 mid-rotation, a decode error: the list stays UNKNOWN and is retried.
pub fn settles(status: Option<u16>) -> bool { matches!(status, Some(403 | 404)) }

/// One row ever seen, an emoji or a sticker (`kind`: `emoji` | `sticker`).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct ArchiveRow {
    pub id: String,
    pub kind: String,
    pub server_id: String,
    pub name: String,
    pub attachment_id: String,
    pub key_b64: String,
    pub nonce_b64: String,
    pub animated: bool,
    /// Unix seconds this row was last present in a live list.
    pub seen: u64,
}

impl ArchiveRow {
    pub fn from_emoji(e: &ServerEmoji, kind: &str, seen: u64) -> Self {
        Self { id: e.emoji_id.clone(), kind: kind.into(), server_id: e.server_id.clone(), name: e.name.clone(), attachment_id: e.attachment_id.clone(),
            key_b64: e.key_b64.clone(), nonce_b64: e.nonce_b64.clone(), animated: e.animated, seen }
    }
    /// The row as a list row (the image path is shared by emojis and stickers).
    pub fn as_emoji(&self) -> ServerEmoji {
        ServerEmoji { emoji_id: self.id.clone(), server_id: self.server_id.clone(), name: self.name.clone(), attachment_id: self.attachment_id.clone(),
            key_b64: self.key_b64.clone(), nonce_b64: self.nonce_b64.clone(), animated: self.animated }
    }
}

/// Fold `incoming` into the archive: a known id is refreshed (never removed), a new id is added; over `cap` the least recently seen go.
pub fn archive_merge(mut rows: Vec<ArchiveRow>, incoming: &[ArchiveRow], cap: usize) -> Vec<ArchiveRow> {
    for n in incoming {
        match rows.iter_mut().find(|r| r.id == n.id) {
            Some(r) => { let seen = r.seen.max(n.seen); *r = n.clone(); r.seen = seen; }
            None => rows.push(n.clone()),
        }
    }
    if rows.len() > cap {
        rows.sort_by(|a, b| b.seen.cmp(&a.seen));
        rows.truncate(cap);
    }
    rows
}

/// One cached image file, for the LRU plan.
#[derive(Clone, Debug, PartialEq)]
pub struct CacheEntry { pub name: String, pub bytes: u64, pub last_used: u64 }

/// Which files to delete so the cache fits `cap`: least recently used first; nothing while it already fits.
pub fn plan_evictions(entries: &[CacheEntry], cap: u64) -> Vec<String> {
    let mut total: u64 = entries.iter().map(|e| e.bytes).sum();
    if total <= cap { return vec![]; }
    let mut order: Vec<&CacheEntry> = entries.iter().collect();
    order.sort_by(|a, b| a.last_used.cmp(&b.last_used).then_with(|| a.name.cmp(&b.name)));
    let mut out = Vec::new();
    for e in order {
        if total <= cap { break; }
        total = total.saturating_sub(e.bytes);
        out.push(e.name.clone());
    }
    out
}

/// What an id is. `list_loaded`: the server's live list is known; `in_list`: it names the id; `archived`: the archive has the id.
/// Never `Unavailable` while the list is unknown and the id was never archived: that is `Loading`.
pub fn resolve_state(list_loaded: bool, in_list: bool, archived: bool) -> &'static str { resolve_state_with(list_loaded, in_list, archived, false) }

/// As `resolve_state`; `ask_pending`: the id is not known but the server may still resolve it by id (queued in `art_resolve`), which
/// keeps a list-loaded absent id at `loading` until the server answers. Once the server said it is gone, or asking is off: `unavailable`.
pub fn resolve_state_with(list_loaded: bool, in_list: bool, archived: bool, ask_pending: bool) -> &'static str {
    if in_list || archived { "resolved" } else if !list_loaded || ask_pending { "loading" } else { "unavailable" }
}

fn inflight() -> &'static Mutex<HashSet<String>> {
    static S: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    S.get_or_init(Default::default)
}

/// Single-flight guard: `begin` is false when a retry task for `key` is already running.
pub(crate) struct Flight(String);
impl Flight {
    pub(crate) fn begin(key: String) -> Option<Self> {
        inflight().lock().unwrap_or_else(|p| p.into_inner()).insert(key.clone()).then(|| Flight(key))
    }
}
impl Drop for Flight {
    fn drop(&mut self) { inflight().lock().unwrap_or_else(|p| p.into_inner()).remove(&self.0); }
}

fn now_secs() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) }

impl Engine {
    fn archive_rows(&self) -> Vec<ArchiveRow> {
        let raw = self.with_read(|st| repo::meta_get(st.conn(), ARCHIVE_KEY)).ok().flatten();
        raw.and_then(|r| serde_json::from_str(&r).ok()).unwrap_or_default()
    }

    /// Remember every row (never removes one). Called with each live list AND with the list it replaces.
    pub(crate) fn archive_put(&self, kind: &str, rows: &[ServerEmoji]) {
        if rows.is_empty() { return; }
        let t = now_secs();
        let incoming: Vec<ArchiveRow> = rows.iter().filter(|e| !e.key_b64.is_empty() && !e.nonce_b64.is_empty()).map(|e| ArchiveRow::from_emoji(e, kind, t)).collect();
        if incoming.is_empty() { return; }
        let cur = self.archive_rows();
        let next = archive_merge(cur.clone(), &incoming, ARCHIVE_MAX);
        // Skip the write when nothing but `seen` moved (a refresh of an unchanged list is the common case).
        let same = next.len() == cur.len() && next.iter().all(|n| cur.iter().any(|c| ArchiveRow { seen: 0, ..c.clone() } == ArchiveRow { seen: 0, ..n.clone() }));
        if same { return; }
        if let Ok(json) = serde_json::to_string(&next) { let _ = self.with_store(|st| repo::meta_set(st.conn(), ARCHIVE_KEY, &json)); }
    }

    /// The archived row for an id of `kind`, whichever server it came from.
    pub(crate) fn archived(&self, kind: &str, id: &str) -> Option<ArchiveRow> {
        self.archive_rows().into_iter().find(|r| r.id == id && r.kind == kind)
    }

    /// Every archived id of `kind` (one archive read, for batch filtering).
    pub(crate) fn archive_ids(&self, kind: &str) -> HashSet<String> {
        self.archive_rows().into_iter().filter(|r| r.kind == kind).map(|r| r.id).collect()
    }

    /// Keep the sealed image cache under its cap: least recently used files go. Cheap: scans only after >= 8 MiB were written since the last scan.
    pub(crate) fn note_image_written(&self, bytes: usize) {
        use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
        static SINCE: AtomicU64 = AtomicU64::new(0);
        if SINCE.fetch_add(bytes as u64, Relaxed) + (bytes as u64) < 8 * 1024 * 1024 { return; }
        SINCE.store(0, Relaxed);
        let Some(dir) = self.cfg.media_dir.as_ref().map(|d| d.join("own").join(IMAGE_SUB)) else { return };
        let Ok(rd) = std::fs::read_dir(&dir) else { return };
        let entries: Vec<CacheEntry> = rd.flatten().filter_map(|f| {
            let m = f.metadata().ok()?;
            if !m.is_file() || f.path().extension().and_then(|x| x.to_str()) != Some("enc") { return None; }
            let used = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
            Some(CacheEntry { name: f.file_name().to_string_lossy().into_owned(), bytes: m.len(), last_used: used })
        }).collect();
        for name in plan_evictions(&entries, IMAGE_CACHE_CAP_BYTES) { let _ = std::fs::remove_file(dir.join(name)); }
    }

    /// A cache hit counts as a use (the LRU order is the file's modified time).
    pub(crate) fn note_image_used(&self, attachment_id: &str) {
        let Some(dir) = self.cfg.media_dir.as_ref().map(|d| d.join("own").join(IMAGE_SUB)) else { return };
        if let Ok(f) = std::fs::OpenOptions::new().write(true).open(dir.join(format!("{attachment_id}.enc"))) { let _ = f.set_modified(std::time::SystemTime::now()); }
    }

    /// Load a server's emoji list, retrying on desktop's back-off until it is authoritative (one task per server). The UI calls this
    /// when it meets a token whose list is unknown; it returns after the list loaded, was refused for good, or the attempts ran out
    /// (the next token that meets an unknown list starts it again). The list arrives as `OwnDataChanged("server_emojis")`.
    pub async fn ensure_server_emojis(&self, server_id: &str) {
        self.ensure_emoji_list(server_id).await;
        // Ids the loaded list lacks: ask the server by id (batched, debounced, paced; a no-op where the route does not exist).
        self.flush_resolves("emoji", server_id).await;
    }

    async fn ensure_emoji_list(&self, server_id: &str) {
        if self.server_emojis(server_id).is_some() { return; } // already authoritative: do not re-GET the list per token
        let Some(_g) = Flight::begin(format!("emoji:{server_id}")) else { return };
        for attempt in 0..RETRY_MS.len() as u32 {
            match self.refresh_server_emojis(server_id).await {
                Ok(_) => return,
                Err(SyncError::Net(e)) if settles(e.status()) => return,
                Err(_) => tokio::time::sleep(Duration::from_millis(retry_delay_ms(attempt))).await,
            }
        }
    }

    /// As `ensure_server_emojis`, for a server's stickers.
    pub async fn ensure_server_stickers(&self, server_id: &str) {
        self.ensure_sticker_list(server_id).await;
        self.flush_resolves("sticker", server_id).await;
    }

    async fn ensure_sticker_list(&self, server_id: &str) {
        if self.server_stickers(server_id).is_some() { return; }
        let Some(_g) = Flight::begin(format!("sticker:{server_id}")) else { return };
        for attempt in 0..RETRY_MS.len() as u32 {
            if self.refresh_server_stickers(server_id).await.is_ok() { return; }
            tokio::time::sleep(Duration::from_millis(retry_delay_ms(attempt))).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, seen: u64) -> ArchiveRow { ArchiveRow { id: id.into(), kind: "emoji".into(), name: format!("n_{id}"), seen, ..Default::default() } }

    #[test]
    fn backoff_follows_desktop_and_never_runs_out() {
        let got: Vec<u64> = (0..5).map(retry_delay_ms).collect();
        assert_eq!(got, vec![2_000, 8_000, 20_000, 60_000, 120_000]);
        assert_eq!(retry_delay_ms(5), 120_000);
        assert_eq!(retry_delay_ms(u32::MAX), 120_000);
    }

    #[test]
    fn only_an_authoritative_refusal_settles_a_list() {
        assert!(settles(Some(403)) && settles(Some(404)));
        for s in [None, Some(401), Some(408), Some(429), Some(500), Some(502), Some(503)] { assert!(!settles(s), "{s:?} must stay unknown"); }
    }

    #[test]
    fn unknown_is_loading_never_unavailable() {
        assert_eq!(resolve_state(false, false, false), "loading");
        assert_eq!(resolve_state(true, true, false), "resolved");
        assert_eq!(resolve_state(true, false, true), "resolved", "removed from the live list but archived");
        assert_eq!(resolve_state(false, false, true), "resolved", "list not loaded yet but archived");
        assert_eq!(resolve_state(true, false, false), "unavailable");
    }

    #[test]
    fn a_list_loaded_absent_id_stays_loading_only_while_the_server_may_still_resolve_it() {
        assert_eq!(resolve_state_with(true, false, false, true), "loading", "queued for a by-id resolve");
        assert_eq!(resolve_state_with(true, false, false, false), "unavailable", "server said gone, or the route/server is off");
        assert_eq!(resolve_state_with(true, false, true, true), "resolved", "the archive wins");
        assert_eq!(resolve_state_with(false, false, false, false), "loading");
    }

    #[test]
    fn the_archive_never_drops_an_id_a_later_list_omits() {
        let a = archive_merge(vec![], &[row("a", 1), row("b", 1)], 100);
        let b = archive_merge(a, &[row("b", 2)], 100); // "a" is absent from the new list
        assert!(b.iter().any(|r| r.id == "a") && b.iter().any(|r| r.id == "b"));
        assert_eq!(b.iter().find(|r| r.id == "b").unwrap().seen, 2);
        assert_eq!(b.len(), 2);
    }

    #[test]
    fn the_archive_cap_drops_the_least_recently_seen() {
        let out = archive_merge(vec![row("old", 1)], &[row("x", 5), row("y", 6)], 2);
        assert_eq!(out.len(), 2);
        assert!(!out.iter().any(|r| r.id == "old"));
    }

    #[test]
    fn one_retry_task_per_server() {
        let a = Flight::begin("t:s1".into());
        assert!(a.is_some());
        assert!(Flight::begin("t:s1".into()).is_none(), "second caller does not start another");
        assert!(Flight::begin("t:s2".into()).is_some(), "another server is independent");
        drop(a);
        assert!(Flight::begin("t:s1".into()).is_some(), "released when the task ends");
    }

    #[test]
    fn lru_evicts_oldest_first_and_only_over_the_cap() {
        let e = |n: &str, b: u64, t: u64| CacheEntry { name: n.into(), bytes: b, last_used: t };
        let all = [e("a", 40, 3), e("b", 40, 1), e("c", 40, 2)];
        assert!(plan_evictions(&all, 120).is_empty(), "exactly at the cap keeps everything");
        assert_eq!(plan_evictions(&all, 100), vec!["b".to_string()]);
        assert_eq!(plan_evictions(&all, 50), vec!["b".to_string(), "c".to_string()]);
    }
}
