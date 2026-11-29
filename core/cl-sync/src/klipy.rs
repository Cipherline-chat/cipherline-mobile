//! KLIPY GIFs — the desktop ⇄ mobile contract (`docs/klipy-client-contract.md` in the main repo,
//! desktop `utils/klipy.ts`, `packages/shared/klipy.ts`).
//!
//! - OFF by default. While off, this module contacts no KLIPY host at all.
//! - Requests go from this device straight to KLIPY (no Cipherline server route), with none of
//!   our headers, no cookies, no referrer and no redirects; `content_filter=high` always, and no
//!   `customer_id` / `locale` / `ad-*` parameters.
//! - Only `api.klipy.com` and the three `static*.klipy.com` media hosts, and only URLs passing
//!   the contract's exact rule (§4).
//! - A sent GIF is a `klipy_gif` REFERENCE inside the E2EE envelope; a favourite is a reference
//!   too. KLIPY media bytes are never written to disk (an in-memory cache for display only).
//! - The key is build-time (`CL_KLIPY_API_KEY`) and lives in the URL path, so no request URL is
//!   ever logged or put into an error.
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::engine::Engine;
use crate::{Result, SyncError};

pub const MEDIA_HOSTS: [&str; 3] = ["static.klipy.com", "static1.klipy.com", "static2.klipy.com"];
const API_BASE: &str = "https://api.klipy.com/api/v1/";
/// Tests point the API at a plain-HTTP stand-in; production always uses [`API_BASE`].
#[cfg(test)] static TEST_BASE: Mutex<Option<String>> = Mutex::new(None);
#[cfg(test)] static TEST_LOCK: Mutex<()> = Mutex::new(());
fn api_base() -> String {
    #[cfg(test)] if let Some(b) = TEST_BASE.lock().unwrap().clone() { return b; }
    API_BASE.to_owned()
}
const URL_MAX: usize = 2048;
const MAX_DIM: i64 = 8192;
const PREVIEW_MAX_BYTES: i64 = 2 * 1024 * 1024;
const SEND_MAX_BYTES: i64 = 8 * 1024 * 1024;
const PER_PAGE: u32 = 24;

/// Verbatim copy (contract §8).
pub const COPY_NOTICE: &str = "GIF search connects your device directly to KLIPY. KLIPY will see your IP address and what you search for.";
pub const COPY_UNAVAILABLE: &str = "GIF search isn’t available in this build.";

// The same flag as Settings → Privacy → GIF search (KLIPY).
const SETTING_ENABLED: &str = "privacy.klipy_enabled";
const SETTING_NOTICE: &str = "gif.klipy_notice_dismissed";
const SETTING_SAVED: &str = "gif.saved";

/// The build's key, when it passes `^[A-Za-z0-9_-]{8,128}$`; else none (and zero requests).
pub fn api_key() -> Option<&'static str> {
    if cfg!(test) { return Some("test_key_12345"); }
    option_env!("CL_KLIPY_API_KEY").filter(|k| (8..=128).contains(&k.len()) && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'))
}

/// Contract §4, character for character: https, one of the three media hosts followed
/// immediately by `/`, then only the listed characters, an optional query, no fragment, ≤ 2048.
pub fn is_media_url(url: &str) -> bool {
    if url.len() > URL_MAX { return false; }
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let Some(host) = MEDIA_HOSTS.iter().find(|h| rest.starts_with(&format!("{h}/"))) else { return false };
    let tail = &rest[host.len()..];
    let path_ok = |c: char| c.is_ascii_alphanumeric() || "-._~%!$&'()*+,;=:@/".contains(c);
    let (path, query) = match tail.split_once('?') { Some((p, q)) => (p, Some(q)), None => (tail, None) };
    path.chars().all(path_ok) && query.is_none_or(|q| q.chars().all(|c| path_ok(c) || c == '?'))
}

pub fn is_slug(s: &str) -> bool {
    (1..=200).contains(&s.len()) && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-')
}

/// One rendition: what a `klipy_gif` carries as `media`.
#[derive(Clone, Debug, PartialEq)]
pub struct Media {
    pub url: String,
    pub width: u32,
    pub height: u32,
    pub mime: String,
}

/// A sendable / saveable KLIPY GIF (contract §5).
#[derive(Clone, Debug, PartialEq)]
pub struct GifRef {
    pub slug: String,
    pub media: Media,
    pub title: Option<String>,
}

/// A search result: the reference plus a grid preview.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub gif: GifRef,
    pub preview: Media,
}

fn media_of(v: &Value) -> Option<Media> {
    let url = v.get("url")?.as_str()?;
    let w = v.get("width")?.as_i64()?;
    let h = v.get("height")?.as_i64()?;
    let mime = v.get("mime")?.as_str()?;
    (is_media_url(url) && (1..=MAX_DIM).contains(&w) && (1..=MAX_DIM).contains(&h) && (mime == "image/gif" || mime == "image/webp"))
        .then(|| Media { url: url.to_owned(), width: w as u32, height: h as u32, mime: mime.to_owned() })
}

/// Validate a received `klipy_gif` content object (contract §5). None = "This GIF couldn’t be shown."
pub fn parse_ref(c: &Value) -> Option<GifRef> {
    if c.get("type").and_then(Value::as_str).is_some_and(|t| t != "klipy_gif") { return None; }
    let slug = c.get("slug")?.as_str().filter(|s| is_slug(s))?.to_owned();
    let media = c.get("media").filter(|m| m.is_object()).and_then(media_of)?;
    let title = match c.get("title") {
        None | Some(Value::Null) => None,
        Some(Value::String(t)) if t.chars().count() <= 200 => Some(t.clone()),
        _ => return None,
    };
    Some(GifRef { slug, media, title })
}

pub fn ref_json(g: &GifRef) -> Value {
    let mut v = json!({ "slug": g.slug, "media": { "url": g.media.url, "width": g.media.width, "height": g.media.height, "mime": g.media.mime } });
    if let Some(t) = &g.title { v["title"] = t.clone().into(); }
    v
}

/// Desktop's rendition choice from an API item's `file` map.
fn pick(file: &Value, order: &[(&str, &str)], max: i64) -> Option<Media> {
    for (size, fmt) in order {
        let r = &file[*size][*fmt];
        let (Some(url), Some(w), Some(h)) = (r["url"].as_str(), r["width"].as_i64(), r["height"].as_i64()) else { continue };
        if !is_media_url(url) || !(1..=MAX_DIM).contains(&w) || !(1..=MAX_DIM).contains(&h) { continue; }
        if r["size"].as_i64().is_some_and(|s| s > max) { continue; }
        return Some(Media { url: url.into(), width: w as u32, height: h as u32, mime: if *fmt == "webp" { "image/webp".into() } else { "image/gif".into() } });
    }
    None
}

pub fn parse_items(v: &Value) -> (Vec<Item>, bool) {
    let data = &v["data"];
    let list = data["data"].as_array().or_else(|| data.as_array()).cloned().unwrap_or_default();
    let items = list.iter().filter_map(|it| {
        if it["type"].as_str() != Some("gif") { return None; }
        let slug = it["slug"].as_str().filter(|s| is_slug(s))?.to_owned();
        let file = &it["file"];
        let preview = pick(file, &[("sm", "webp"), ("sm", "gif"), ("xs", "webp"), ("xs", "gif"), ("md", "webp")], PREVIEW_MAX_BYTES)?;
        let media = pick(file, &[("md", "webp"), ("md", "gif"), ("sm", "webp"), ("sm", "gif"), ("hd", "webp"), ("hd", "gif")], SEND_MAX_BYTES)?;
        let title = it["title"].as_str().map(|t| t.chars().take(200).collect());
        Some(Item { gif: GifRef { slug, media, title }, preview })
    }).collect();
    (items, data["has_next"].as_bool().unwrap_or(false))
}

fn enc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

fn client() -> Result<&'static cl_net::reqwest::Client> {
    static C: OnceLock<std::result::Result<cl_net::reqwest::Client, String>> = OnceLock::new();
    C.get_or_init(|| {
        let tls = cl_net::tls::client_config(None, &["h2", "http/1.1"]).map_err(|e| e.to_string())?;
        cl_net::reqwest::Client::builder()
            .tls_backend_preconfigured((*tls).clone())
            .redirect(cl_net::reqwest::redirect::Policy::none())
            .referer(false)
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            .build().map_err(|e| e.to_string())
    }).as_ref().map_err(|e| SyncError::State(e.clone()))
}

// ── display-only caches (memory only: KLIPY forbids storing their files, contract §1) ──────────

/// Byte budget for decoded-nothing, still-encoded KLIPY media held for display (grid previews are
/// ~50-300 KB; a sent `md` rendition up to 8 MiB). Least-recently-used goes first.
const MEDIA_BUDGET: usize = 40 * 1024 * 1024;
/// How many of trending's first tiles the prefetch warms (a phone grid shows ~8 before scrolling).
pub const PREFETCH_TILES: usize = 12;
/// A trending page is fresh this long (desktop has no cache; this is the phone's pre-warm window).
const TRENDING_TTL: Duration = Duration::from_secs(10 * 60);
/// A searched page (recent queries) is fresh this long.
const SEARCH_TTL: Duration = Duration::from_secs(3 * 60);
/// A stale page is still shown instantly while the refresh runs, up to this age.
const STALE_MAX: Duration = Duration::from_secs(60 * 60);
const PAGE_CACHE_CAP: usize = 24;

/// Byte-budgeted LRU. Values are `Arc`s so a hit never copies under the lock.
pub(crate) struct ByteLru { map: HashMap<String, Arc<Vec<u8>>>, order: VecDeque<String>, bytes: usize, budget: usize }

impl ByteLru {
    pub(crate) fn new(budget: usize) -> Self { Self { map: HashMap::new(), order: VecDeque::new(), bytes: 0, budget } }
    pub(crate) fn get(&mut self, k: &str) -> Option<Arc<Vec<u8>>> {
        let v = self.map.get(k)?.clone();
        if let Some(i) = self.order.iter().position(|o| o == k) { let key = self.order.remove(i).unwrap(); self.order.push_back(key); }
        Some(v)
    }
    pub(crate) fn put(&mut self, k: String, v: Arc<Vec<u8>>) {
        if v.len() > self.budget / 2 { return; }   // one giant GIF must not flush the whole grid
        if let Some(old) = self.map.remove(&k) { self.bytes -= old.len(); self.order.retain(|o| *o != k); }
        self.bytes += v.len();
        self.map.insert(k.clone(), v);
        self.order.push_back(k);
        while self.bytes > self.budget {
            let Some(oldest) = self.order.pop_front() else { break };
            if let Some(gone) = self.map.remove(&oldest) { self.bytes -= gone.len(); }
        }
    }
    pub(crate) fn clear(&mut self) { self.map.clear(); self.order.clear(); self.bytes = 0; }
    #[cfg(test)] pub(crate) fn len(&self) -> usize { self.map.len() }
    #[cfg(test)] pub(crate) fn bytes(&self) -> usize { self.bytes }
}

fn media_cache() -> &'static Mutex<ByteLru> {
    static M: OnceLock<Mutex<ByteLru>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(ByteLru::new(MEDIA_BUDGET)))
}

type InFlight = Arc<tokio::sync::OnceCell<Option<Arc<Vec<u8>>>>>;
fn inflight() -> &'static Mutex<HashMap<String, InFlight>> {
    static M: OnceLock<Mutex<HashMap<String, InFlight>>> = OnceLock::new();
    M.get_or_init(Default::default)
}

/// Every request this process made to KLIPY (API + media). A plain counter: no URLs, no queries.
/// The picker's trace logs it so "nothing before opt-in" is checkable on a device.
static REQUESTS: AtomicU64 = AtomicU64::new(0);
pub fn requests_made() -> u64 { REQUESTS.load(Ordering::Relaxed) }

/// One cached page of results.
#[derive(Clone)]
struct CachedPage { at: Instant, items: Vec<Item>, has_next: bool }

pub(crate) struct PageCache { map: HashMap<(String, u32), CachedPage>, order: VecDeque<(String, u32)>, cap: usize }

impl PageCache {
    pub(crate) fn new(cap: usize) -> Self { Self { map: HashMap::new(), order: VecDeque::new(), cap } }
    fn key(q: &str, page: u32) -> (String, u32) { (q.trim().to_lowercase(), page.max(1)) }
    fn ttl(q: &str) -> Duration { if q.trim().is_empty() { TRENDING_TTL } else { SEARCH_TTL } }
    pub(crate) fn put(&mut self, q: &str, page: u32, items: Vec<Item>, has_next: bool, now: Instant) {
        let k = Self::key(q, page);
        self.order.retain(|o| *o != k);
        self.order.push_back(k.clone());
        self.map.insert(k, CachedPage { at: now, items, has_next });
        while self.order.len() > self.cap { if let Some(o) = self.order.pop_front() { self.map.remove(&o); } }
    }
    /// `(items, has_next, fresh)`; stale entries (≤ [`STALE_MAX`]) are returned with `fresh = false`.
    pub(crate) fn get(&self, q: &str, page: u32, now: Instant) -> Option<(Vec<Item>, bool, bool)> {
        let c = self.map.get(&Self::key(q, page))?;
        let age = now.saturating_duration_since(c.at);
        if age > STALE_MAX { return None; }
        Some((c.items.clone(), c.has_next, age <= Self::ttl(q)))
    }
    pub(crate) fn clear(&mut self) { self.map.clear(); self.order.clear(); }
    #[cfg(test)] pub(crate) fn len(&self) -> usize { self.map.len() }
}

fn page_cache() -> &'static Mutex<PageCache> {
    static M: OnceLock<Mutex<PageCache>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(PageCache::new(PAGE_CACHE_CAP)))
}

/// Everything held for display is dropped when the user turns GIF search off.
pub(crate) fn drop_caches() { media_cache().lock().unwrap().clear(); page_cache().lock().unwrap().clear(); }

async fn download(url: &str) -> Option<Vec<u8>> {
    REQUESTS.fetch_add(1, Ordering::Relaxed);
    let resp = client().ok()?.get(url).send().await.ok()?;
    if !resp.status().is_success() || resp.content_length().is_some_and(|n| n as i64 > SEND_MAX_BYTES) { return None; }
    let bytes = resp.bytes().await.ok()?;
    ((bytes.len() as i64) <= SEND_MAX_BYTES).then(|| bytes.to_vec())
}

/// Cache → de-duplicated download (the prefetch and a tile asking for the same URL share ONE request).
/// The caller has already checked the allowlist and the opt-in.
async fn media_bytes(url: &str) -> Result<Arc<Vec<u8>>> {
    let fail = || SyncError::State("Couldn’t load this GIF from KLIPY.".into());
    if let Some(hit) = media_cache().lock().unwrap().get(url) { return Ok(hit); }
    let cell: InFlight = inflight().lock().unwrap().entry(url.to_owned()).or_default().clone();
    let got = cell.get_or_init(|| async {
        let b = download(url).await.map(Arc::new)?;
        media_cache().lock().unwrap().put(url.to_owned(), b.clone());
        Some(b)
    }).await.clone();
    inflight().lock().unwrap().remove(url);
    got.ok_or_else(fail)
}

impl Engine {
    pub fn klipy_available(&self) -> bool { api_key().is_some() }
    pub fn klipy_enabled(&self) -> bool { self.setting(SETTING_ENABLED).as_deref() == Some("true") }
    pub fn set_klipy_enabled(&self, on: bool) {
        let _ = self.set_setting(SETTING_ENABLED, Some(if on { "true" } else { "false" }));
        if !on { drop_caches(); }   // nothing from KLIPY stays in memory once the user turns it off
    }
    pub fn klipy_notice_dismissed(&self) -> bool { self.setting(SETTING_NOTICE).as_deref() == Some("true") }
    pub fn dismiss_klipy_notice(&self) { let _ = self.set_setting(SETTING_NOTICE, Some("true")); }

    fn klipy_ready(&self) -> Result<&'static str> {
        let key = api_key().ok_or_else(|| SyncError::State(COPY_UNAVAILABLE.into()))?;
        // Off (never on, or turned off in Settings, which writes the flag directly): nothing from KLIPY stays held.
        if !self.klipy_enabled() { drop_caches(); return Err(SyncError::State("GIF search is off.".into())); }
        Ok(key)
    }

    async fn klipy_get(&self, path_and_query: &str) -> Result<Value> {
        let key = self.klipy_ready()?;
        let url = format!("{}{key}/gifs/{path_and_query}", api_base());
        REQUESTS.fetch_add(1, Ordering::Relaxed);
        // Never put `url` (it holds the key) into an error or a log.
        let resp = client()?.get(&url).send().await.map_err(|_| SyncError::State("Couldn't reach KLIPY.".into()))?;
        if !resp.status().is_success() { return Err(SyncError::State(format!("KLIPY answered {}.", resp.status().as_u16()))); }
        resp.json::<Value>().await.map_err(|_| SyncError::State("KLIPY sent something unreadable.".into()))
    }

    /// Trending (empty query) or search, one page of 24. Returns the items and whether there is more.
    /// A page fetched recently (trending 10 min, a search 3 min) is answered from memory with no request;
    /// the opt-in is checked before the cache is even read.
    pub async fn klipy_search(&self, query: &str, page: u32) -> Result<(Vec<Item>, bool)> {
        self.klipy_ready()?;
        let q: String = query.trim().chars().take(100).collect();
        if let Some((items, more, true)) = page_cache().lock().unwrap().get(&q, page, Instant::now()) { return Ok((items, more)); }
        let common = format!("page={}&per_page={PER_PAGE}&content_filter=high&format_filter=gif,webp", page.max(1));
        let v = if q.is_empty() { self.klipy_get(&format!("trending?{common}")).await? } else { self.klipy_get(&format!("search?q={}&{common}", enc(&q))).await? };
        let (items, more) = parse_items(&v);
        page_cache().lock().unwrap().put(&q, page, items.clone(), more, Instant::now());
        Ok((items, more))
    }

    /// The cached page for an instant first paint: `(items, has_next, fresh)`. Makes NO request; None when GIF
    /// search is off or nothing usable is cached. A stale page (`fresh = false`) is shown while a refresh runs.
    pub fn klipy_peek(&self, query: &str, page: u32) -> Option<(Vec<Item>, bool, bool)> {
        self.klipy_ready().ok()?;
        let q: String = query.trim().chars().take(100).collect();
        page_cache().lock().unwrap().get(&q, page, Instant::now())
    }

    /// Warm trending page 1 and the first [`PREFETCH_TILES`] previews so the picker opens already full.
    /// A no-op (no request of any kind) unless the user opted in; cheap when already warm.
    pub async fn klipy_prefetch(&self) -> Result<()> {
        if self.klipy_ready().is_err() { return Ok(()); }
        let (items, _) = self.klipy_search("", 1).await?;
        let mut set = tokio::task::JoinSet::new();
        for it in items.iter().take(PREFETCH_TILES) {
            let u = it.preview.url.clone();
            set.spawn(async move { let _ = media_bytes(&u).await; });
        }
        while set.join_next().await.is_some() {}
        Ok(())
    }

    /// Re-resolve a saved GIF whose stored URL failed (the fresh URL is used in memory only).
    pub async fn klipy_resolve(&self, slug: &str) -> Result<Option<GifRef>> {
        if !is_slug(slug) { return Ok(None); }
        let v = self.klipy_get(&format!("items?slugs={}&content_filter=high&format_filter=gif,webp", enc(slug))).await?;
        Ok(parse_items(&v).0.into_iter().next().map(|i| i.gif))
    }

    /// KLIPY media bytes for display. `force`: the user tapped one GIF without opting in (load
    /// this one, once). Only allowlisted URLs; at most 8 MiB; kept in memory only.
    pub async fn klipy_media(&self, url: &str, force: bool) -> Result<Vec<u8>> {
        if !is_media_url(url) { return Err(SyncError::State("This GIF couldn’t be shown.".into())); }
        if !force && !self.klipy_enabled() { return Err(SyncError::State("GIF search is off.".into())); }
        Ok(media_bytes(url).await?.as_ref().clone())
    }

    /// Send a GIF: a `klipy_gif` reference, validated first (contract §5).
    pub fn send_klipy_gif(&self, conversation_id: &str, g: &GifRef) -> Result<String> {
        let mut content = ref_json(g);
        content["type"] = "klipy_gif".into();
        parse_ref(&content).ok_or_else(|| SyncError::State("This GIF couldn’t be sent.".into()))?;
        self.send_content(conversation_id, content)
    }

    // ── Saved GIFs (contract §7): references only, never bytes ──

    /// The saved list, newest first: (entry id, reference, added at ms). One tile per KLIPY slug —
    /// saving the same GIF on two devices syncs as two entries (each device mints its own id), and
    /// the picker shows the first, newest one (desktop `dedupeKlipyRefs`).
    pub fn saved_gifs(&self) -> Vec<(String, GifRef, i64)> {
        let list: Vec<Value> = self.setting(SETTING_SAVED).and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default();
        let mut seen = std::collections::HashSet::new();
        list.iter().filter_map(|e| {
            if e["source"] != "klipy" || e["fileName"] != "klipy-ref" { return None; }
            Some((e["id"].as_str()?.to_owned(), parse_ref(&e["klipy"])?, e["addedAt"].as_i64().unwrap_or(0)))
        }).filter(|(_, g, _)| seen.insert(g.slug.clone())).collect()
    }

    pub fn is_gif_saved(&self, slug: &str) -> bool { self.saved_gifs().iter().any(|(_, g, _)| g.slug == slug) }

    /// Save (same slug twice returns the existing entry) or remove a GIF reference. Removing takes
    /// out every synced duplicate of the slug (desktop `sameKlipyGifIds`). Either way the change is
    /// stamped in the own-device ledger and queued for sync (own_sync/gifs.rs) — a reference travels
    /// as metadata only, never as bytes.
    pub fn set_gif_saved(&self, g: &GifRef, saved: bool) -> Result<()> {
        let _edit = self.own_edit_guard();
        let mut list: Vec<Value> = self.setting(SETTING_SAVED).and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default();
        let same_slug = |e: &Value| e["klipy"]["slug"].as_str() == Some(&g.slug);
        let mut changed_ids = Vec::new();
        match (saved, list.iter().any(same_slug)) {
            (true, false) => {
                parse_ref(&ref_json(g)).ok_or_else(|| SyncError::State("This GIF couldn’t be saved.".into()))?;
                let id = cl_crypto::channel::random_uuid();
                list.insert(0, json!({
                    "id": id, "source": "klipy", "fileName": "klipy-ref",
                    "mimeType": g.media.mime, "addedAt": cl_net::api::now_ms(), "label": g.title.clone().unwrap_or_else(|| "GIF".into()),
                    "klipy": ref_json(g),
                }));
                changed_ids.push(id);
            }
            (false, true) => {
                changed_ids.extend(list.iter().filter(|e| same_slug(e)).filter_map(|e| e["id"].as_str().map(str::to_owned)));
                list.retain(|e| !same_slug(e));
            }
            _ => return Ok(()),
        }
        self.set_setting(SETTING_SAVED, Some(&Value::Array(list).to_string()))?;
        for id in changed_ids {
            self.gif_local_change(&id);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_urls_follow_the_contract_exactly() {
        for ok in ["https://static.klipy.com/a/b.webp", "https://static1.klipy.com/ii/x/md/y.gif?v=1&x=2", "https://static2.klipy.com/"] {
            assert!(is_media_url(ok), "{ok}");
        }
        for bad in [
            "http://static.klipy.com/a.gif", "https://static.klipy.com.evil.net/a.gif", "https://static.klipy.com:443/a.gif",
            "https://user@static.klipy.com/a.gif", "https://STATIC.klipy.com/a.gif", "https://static3.klipy.com/a.gif",
            "https://klipy.com/a.gif", "https://static.klipy.com/a b.gif", "https://static.klipy.com/a\\b.gif",
            "https://static.klipy.com/a.gif#frag", "https://static.klipy.com/a\".gif", "https://static.klipy.com", "https://api.klipy.com/x",
        ] {
            assert!(!is_media_url(bad), "{bad}");
        }
        assert!(!is_media_url(&format!("https://static.klipy.com/{}", "a".repeat(2100))));
    }

    #[test]
    fn klipy_gif_payloads_are_validated() {
        let good = json!({"type":"klipy_gif","slug":"happy-dance-KLx9","media":{"url":"https://static1.klipy.com/ii/a/md/b.webp","width":498,"height":480,"mime":"image/webp"},"title":"Happy dance","extra":1});
        let g = parse_ref(&good).unwrap();
        assert_eq!(g.slug, "happy-dance-KLx9");
        let mut bad = good.clone(); bad["media"]["url"] = "https://evil.com/x.gif".into(); assert!(parse_ref(&bad).is_none());
        let mut bad = good.clone(); bad["media"]["width"] = 9000.into(); assert!(parse_ref(&bad).is_none());
        let mut bad = good.clone(); bad["media"]["mime"] = "image/png".into(); assert!(parse_ref(&bad).is_none());
        let mut bad = good.clone(); bad["slug"] = "a b".into(); assert!(parse_ref(&bad).is_none());
        let mut bad = good.clone(); bad["title"] = 5.into(); assert!(parse_ref(&bad).is_none());
        let mut bad = good.clone(); bad["media"] = json!([1]); assert!(parse_ref(&bad).is_none());
    }

    #[test]
    fn renditions_follow_desktop() {
        let v = json!({"result": true, "data": {"has_next": true, "data": [
            {"type": "ad", "slug": "ad1", "file": {}},
            {"type": "gif", "slug": "ok-1", "title": "Ok", "file": {
                "hd": {"webp": {"url": "https://static.klipy.com/hd.webp", "width": 900, "height": 900, "size": 9_000_000}},
                "md": {"gif": {"url": "https://static.klipy.com/md.gif", "width": 400, "height": 300, "size": 1_000_000}},
                "sm": {"webp": {"url": "https://static.klipy.com/sm.webp", "width": 200, "height": 150, "size": 100_000}}}},
            {"type": "gif", "slug": "evil", "file": {"md": {"webp": {"url": "https://evil.com/x.webp", "width": 1, "height": 1}}}}
        ]}});
        let (items, more) = parse_items(&v);
        assert!(more);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].preview.url, "https://static.klipy.com/sm.webp");
        assert_eq!(items[0].gif.media.url, "https://static.klipy.com/md.gif");
        assert_eq!(items[0].gif.media.mime, "image/gif");
        assert_eq!(enc("cat & dog"), "cat%20%26%20dog");
    }

    // ── caches (memory only) ────────────────────────────────────────────────────────────────

    #[test]
    fn byte_lru_evicts_least_recently_used_within_budget() {
        let mut c = ByteLru::new(100);
        c.put("a".into(), Arc::new(vec![0; 40]));
        c.put("b".into(), Arc::new(vec![0; 40]));
        assert!(c.get("a").is_some());                  // a is now the most recent
        c.put("c".into(), Arc::new(vec![0; 40]));       // 120 > 100 → b (oldest) goes
        assert!(c.get("b").is_none() && c.get("a").is_some() && c.get("c").is_some());
        assert!(c.bytes() <= 100);
        c.put("huge".into(), Arc::new(vec![0; 80]));    // > budget/2: refused, nothing flushed
        assert!(c.get("huge").is_none() && c.len() == 2);
        c.put("a".into(), Arc::new(vec![0; 10]));       // replacing shrinks the accounting
        assert_eq!(c.bytes(), 50);
        c.clear();
        assert_eq!((c.len(), c.bytes()), (0, 0));
    }

    fn item(slug: &str) -> Item {
        let m = Media { url: format!("https://static.klipy.com/{slug}.webp"), width: 10, height: 10, mime: "image/webp".into() };
        Item { gif: GifRef { slug: slug.into(), media: m.clone(), title: None }, preview: m }
    }

    #[test]
    fn page_cache_ttl_stale_and_bounds() {
        let t0 = Instant::now();
        let mut c = PageCache::new(2);
        c.put("", 1, vec![item("a")], true, t0);
        c.put("Cats ", 1, vec![item("b")], false, t0);
        // Trending: fresh for 10 min, stale (still returned) up to an hour, then gone.
        assert_eq!(c.get("", 1, t0 + Duration::from_secs(60)).map(|r| r.2), Some(true));
        assert_eq!(c.get("", 1, t0 + Duration::from_secs(11 * 60)).map(|r| r.2), Some(false));
        assert!(c.get("", 1, t0 + Duration::from_secs(61 * 60)).is_none());
        // A search is fresh for 3 min, and its key ignores case / surrounding space.
        assert_eq!(c.get("cats", 1, t0 + Duration::from_secs(120)).map(|r| r.2), Some(true));
        assert_eq!(c.get(" CATS", 1, t0 + Duration::from_secs(4 * 60)).map(|r| r.2), Some(false));
        c.put("dogs", 1, vec![item("c")], false, t0);   // cap 2 → the oldest ("") is evicted
        assert!(c.get("", 1, t0).is_none() && c.len() == 2);
    }

    // A tiny plain-HTTP KLIPY stand-in: counts requests, answers every GET with one trending item.
    async fn fake_klipy() -> (String, Arc<AtomicU64>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let hits = Arc::new(AtomicU64::new(0));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://127.0.0.1:{}/api/v1/", l.local_addr().unwrap().port());
        let h = hits.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = l.accept().await else { return };
                let h = h.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let _ = s.read(&mut buf).await;
                    h.fetch_add(1, Ordering::SeqCst);
                    let body = r#"{"data":{"has_next":true,"data":[{"type":"gif","slug":"one","title":"One","file":{"sm":{"webp":{"url":"https://static.klipy.com/s.webp","width":100,"height":80}},"md":{"webp":{"url":"https://static.klipy.com/m.webp","width":200,"height":160}}}}]}}"#;
                    let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await;
                });
            }
        });
        (base, hits)
    }

    fn bare_engine() -> Arc<Engine> {
        Engine::open(crate::engine::EngineConfig {
            db_path: None, db_key: [7; 32],
            api: cl_net::ApiConfig { base_url: "http://127.0.0.1:1/v1".into(), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(), platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
            device_name: "t".into(), media_dir: None,
        }).unwrap()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn no_request_before_opt_in_then_cached_pages_and_prefetch() {
        let _serial = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (base, hits) = fake_klipy().await;
        *TEST_BASE.lock().unwrap() = Some(base);
        drop_caches();
        let before = requests_made();
        let e = bare_engine();

        // Off (the default): search, peek and prefetch contact nothing at all.
        assert!(e.klipy_search("", 1).await.is_err());
        assert!(e.klipy_peek("", 1).is_none());
        e.klipy_prefetch().await.unwrap();
        assert_eq!(hits.load(Ordering::SeqCst), 0);
        assert_eq!(requests_made(), before);

        // On: the first search goes out once; the same page again is served from the cache.
        e.set_klipy_enabled(true);
        let (items, more) = e.klipy_search("", 1).await.unwrap();
        assert_eq!((items.len(), more), (1, true));
        assert_eq!(items[0].preview.url, "https://static.klipy.com/s.webp");
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        e.klipy_search("", 1).await.unwrap();
        assert_eq!(hits.load(Ordering::SeqCst), 1, "a fresh page is not re-fetched");
        let (_, _, fresh) = e.klipy_peek("", 1).unwrap();
        assert!(fresh);
        // A different query is a different page.
        e.klipy_search("cat", 1).await.unwrap();
        assert_eq!(hits.load(Ordering::SeqCst), 2);

        // Turning it off drops everything held for display, and the cache is not readable any more.
        e.set_klipy_enabled(false);
        assert!(e.klipy_peek("", 1).is_none());
        assert!(e.klipy_search("", 1).await.is_err());
        assert_eq!(hits.load(Ordering::SeqCst), 2);
        *TEST_BASE.lock().unwrap() = None;
    }
}
