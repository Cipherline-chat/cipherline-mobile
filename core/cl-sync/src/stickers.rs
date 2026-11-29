//! STICKERS — desktop `packages/shared/stickers.ts`, `utils/stickers/{wire,recent,serverStickers,bytes}.ts`,
//! `components/stickers/*` and the sticker parts of `ChatPane.tsx` (spec: docs/specs/stickers-mobile.md; built against
//! monorepo `origin/staging` 0608ee3ec).
//!
//! A sticker is a `text` message with an additive `sticker` field: `{type:'text', text:'[Sticker: wave]', sticker}`. Never a new
//! `type`, so every older client (desktop <= 0.1.2, earlier phone builds) shows the fallback text. Two kinds:
//!   * SERVER sticker, inside its OWN server's channels: a reference `{source:'server', id, server_id, name}`; the image is an
//!     encrypted attachment of a `server_emojis` row (kind `sticker`), resolved through `GET /servers/:sid/stickers`.
//!   * PERSONAL sticker (My stickers, or a server sticker sent anywhere else: a DM, a group, another server): content-addressed
//!     (`p_` + 32 hex of SHA-256) bytes INSIDE the end-to-end encrypted message (`bytes_b64`, <= 512 KiB), exactly like
//!     personal emojis. The server never learns which sticker was sent.
//! SEND adds the bytes at the last moment before encryption (`attach_stickers`); RECEIVE (`take_sticker`) validates the sender's
//! payload (shape, size, magic bytes, hash == id), strips the bytes so history never holds them, and files them in the same
//! received cache as personal emojis (`recv_emojis`; desktop shares one blob store too).
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use cl_crypto::encoding::{b64, from_b64};
use cl_net::reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::engine::{Engine, EngineEvent};
use crate::own_sync::emojis::{id_from_bytes, is_animated, is_emoji_id, sniff_mime};
use crate::own_sync::stickers::{MAX_BYTES, LIBRARY_MAX};
use crate::personal_emoji::Validated;
use crate::server_emoji::ServerEmoji;
use crate::{Result, SyncError};

pub const DISPLAY_DP: u32 = 160;
pub const RECENT_MAX: usize = 16;
pub const DESCRIPTION_MAX: usize = 100;
pub const TAGS_MAX: usize = 5;
pub const SERVER_MAX: usize = 250;
const RECENT_KEY: &str = "recent_stickers_v1";
const UNAVAILABLE_TTL: std::time::Duration = std::time::Duration::from_secs(10 * 60);
/// Shown wherever a server without the sticker routes is met; never the server's own text.
pub const UNAVAILABLE_MESSAGE: &str = "Server stickers aren't available on this Cipherline server yet.";

// ── pure: names, ids, payloads ───────────────────────────────────────────────────────

/// `^[a-z0-9_]{2,32}$` (STICKER_NAME_RE).
pub fn is_name(n: &str) -> bool { crate::own_sync::emojis::is_emoji_name(n) }

/// `^[a-z0-9_]{1,24}$` (STICKER_TAG_RE).
pub fn is_tag(t: &str) -> bool { (1..=24).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_') }

/// A server sticker / server id (`SERVER_STICKER_ID_RE`, lowercase UUID).
pub fn is_uuid(s: &str) -> bool {
    s.len() == 36 && s.bytes().enumerate().all(|(i, c)| if matches!(i, 8 | 13 | 18 | 23) { c == b'-' } else { c.is_ascii_digit() || (b'a'..=b'f').contains(&c) })
}

pub fn fallback_text(name: &str) -> String { format!("[Sticker: {name}]") }

#[derive(Debug, Clone, PartialEq)]
pub struct StickerRef {
    /// `server` | `personal`
    pub source: String,
    pub id: String,
    pub name: String,
    pub server_id: Option<String>,
    pub mime: Option<String>,
    pub animated: Option<bool>,
}

/// The sticker of a stored / received message (desktop `stickerRefOf`): structural only, never throws. A personal sticker's bytes
/// are not here (they are in the cache).
pub fn ref_of(content: &Value) -> Option<StickerRef> {
    if content.get("type")?.as_str()? != "text" { return None; }
    let s = content.get("sticker")?.as_object()?;
    let name = s.get("name")?.as_str().filter(|n| is_name(n))?.to_owned();
    let id = s.get("id")?.as_str()?.to_owned();
    match s.get("source")?.as_str()? {
        "server" => {
            let sid = s.get("server_id")?.as_str().filter(|x| is_uuid(x))?.to_owned();
            is_uuid(&id).then_some(StickerRef { source: "server".into(), id, name, server_id: Some(sid), mime: None, animated: None })
        }
        "personal" => is_emoji_id(&id).then(|| StickerRef {
            source: "personal".into(), id, name, server_id: None,
            mime: s.get("mime").and_then(Value::as_str).map(str::to_owned), animated: s.get("animated").and_then(Value::as_bool),
        }),
        _ => None,
    }
}

/// Parse a message's stored `content_json` (cheap pre-check first: most rows are not stickers).
pub fn ref_of_json(content_json: &str) -> Option<StickerRef> {
    if !content_json.contains("\"sticker\"") { return None; }
    ref_of(&serde_json::from_str::<Value>(content_json).ok()?)
}

/// "Sticker: name" for a reply quote / chat list / notification (desktop `stickerPreviewText`).
pub fn preview_text(content_json: &str) -> Option<String> { ref_of_json(content_json).map(|r| format!("Sticker: {}", r.name)) }

/// The text content of a sticker message (no bytes: those are added at send).
pub fn build_content(r: &StickerRef, reply_to_id: Option<&str>) -> Value {
    let sticker = if r.source == "server" {
        json!({ "source": "server", "id": r.id, "name": r.name, "server_id": r.server_id })
    } else {
        json!({ "source": "personal", "id": r.id, "name": r.name, "mime": r.mime.clone().unwrap_or_else(|| "image/webp".into()), "animated": r.animated.unwrap_or(false) })
    };
    let mut c = json!({ "type": "text", "text": fallback_text(&r.name), "sticker": sticker });
    if let Some(r) = reply_to_id.filter(|r| !r.is_empty()) { c["reply_to_id"] = r.into(); }
    c
}

/// One untrusted personal sticker payload (desktop `validateWireEmoji` with the sticker cap): hash must equal the id, PNG / JPEG /
/// WebP / GIF by magic bytes, <= 512 KiB, valid name. Mime and animation come from the bytes, never from the sender.
pub fn validate_payload(s: &Value) -> Option<Validated> {
    let id = s.get("id")?.as_str().filter(|i| is_emoji_id(i))?;
    let name = s.get("name")?.as_str().filter(|n| is_name(n))?;
    let b = s.get("bytes_b64")?.as_str().filter(|b| !b.is_empty())?;
    if b.len() > MAX_BYTES.div_ceil(3) * 4 + 4 { return None; }
    let bytes = from_b64(b).ok()?;
    if bytes.is_empty() || bytes.len() > MAX_BYTES { return None; }
    let mime = sniff_mime(&bytes)?;
    if id_from_bytes(&bytes) != id { return None; }
    Some(Validated { id: id.into(), name: name.into(), mime, animated: is_animated(&bytes, mime), bytes })
}

/// Structural check of the whole `sticker` field (desktop `stickerPayloadProblem`); `None` = fine.
pub fn payload_problem(s: &Value) -> Option<&'static str> {
    let Some(o) = s.as_object() else { return Some("sticker must be an object") };
    if !o.get("name").and_then(Value::as_str).is_some_and(is_name) { return Some("sticker.name is invalid"); }
    let id = o.get("id").and_then(Value::as_str).unwrap_or("");
    match o.get("source").and_then(Value::as_str) {
        Some("server") => {
            if !is_uuid(id) { return Some("sticker.id must be a server sticker id"); }
            if !o.get("server_id").and_then(Value::as_str).is_some_and(is_uuid) { return Some("sticker.server_id must be a server id"); }
            if o.contains_key("bytes_b64") { return Some("a server sticker carries no bytes"); }
            None
        }
        Some("personal") => {
            if !is_emoji_id(id) { return Some("sticker.id must be a personal sticker id"); }
            if !o.get("mime").and_then(Value::as_str).is_some_and(|m| ["image/png", "image/jpeg", "image/webp", "image/gif"].contains(&m)) { return Some("sticker.mime is invalid"); }
            if o.get("animated").is_some_and(|a| !a.is_boolean()) { return Some("sticker.animated must be a boolean"); }
            let Some(b) = o.get("bytes_b64").and_then(Value::as_str).filter(|b| !b.is_empty()) else { return Some("sticker.bytes_b64 is required") };
            if b.len() > MAX_BYTES.div_ceil(3) * 4 { return Some("sticker is too large"); }
            if o.contains_key("server_id") { return Some("a personal sticker names no server"); }
            None
        }
        _ => Some("sticker.source must be server or personal"),
    }
}

/// Desktop `stickerMatches`: name, description or tags contain the query (colons around it ignored).
pub fn matches(query: &str, name: &str, description: Option<&str>, tags: &[String]) -> bool {
    let needle = query.trim().to_lowercase();
    let needle = needle.trim_matches(':');
    if needle.is_empty() || name.contains(needle) { return true; }
    description.is_some_and(|d| d.to_lowercase().contains(needle)) || tags.iter().any(|t| t.contains(needle))
}

/// Desktop `parseStickerTags`: "wave, hi" -> ["wave", "hi"]; invalid ones are reported (never silently dropped).
pub fn parse_tags(raw: &str) -> (Vec<String>, Vec<String>) {
    let parts: Vec<String> = raw.split(|c: char| c == ',' || c.is_whitespace()).map(|t| t.trim().to_lowercase()).filter(|t| !t.is_empty()).collect();
    let mut good: Vec<String> = Vec::new();
    for t in parts.iter().filter(|t| is_tag(t)) { if !good.contains(t) { good.push(t.clone()); } }
    (good, parts.into_iter().filter(|t| !is_tag(t)).collect())
}

// ── server stickers: the list ────────────────────────────────────────────────────────

/// A row of `GET /servers/:sid/stickers` (the API's `ServerStickerDto`).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct ServerSticker {
    pub sticker_id: String,
    pub server_id: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    pub attachment_id: String,
    pub key_b64: String,
    pub nonce_b64: String,
    pub animated: bool,
}

impl ServerSticker {
    /// The same row as an emoji: the image path (encrypted attachment, disk cache, signed URLs) is the custom-emoji one.
    pub(crate) fn as_emoji(&self) -> ServerEmoji {
        ServerEmoji { emoji_id: self.sticker_id.clone(), server_id: self.server_id.clone(), name: self.name.clone(), attachment_id: self.attachment_id.clone(), key_b64: self.key_b64.clone(), nonce_b64: self.nonce_b64.clone(), animated: self.animated }
    }
}

fn s(v: &Value, k: &str) -> Option<String> { v.get(k).and_then(Value::as_str).filter(|x| !x.is_empty()).map(str::to_owned) }
fn safe_id(id: &str) -> bool { !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') }

/// A list body → stickers: a row without a valid id / name / attachment / key is dropped, duplicates too.
pub fn parse_list(v: &Value, server_id: &str) -> Vec<ServerSticker> {
    let mut out: Vec<ServerSticker> = Vec::new();
    for x in v.as_array().map(Vec::as_slice).unwrap_or(&[]) {
        let (Some(id), Some(att), Some(name)) = (s(x, "sticker_id"), s(x, "attachment_id"), s(x, "name")) else { continue };
        if !safe_id(&id) || !safe_id(&att) || !is_name(&name) || out.iter().any(|r| r.sticker_id == id) { continue; }
        let (Some(key), Some(nonce)) = (s(x, "key_b64"), s(x, "nonce_b64")) else { continue };
        let tags: Vec<String> = x.get("tags").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).filter(|t| is_tag(t)).take(TAGS_MAX).map(str::to_owned).collect();
        out.push(ServerSticker {
            sticker_id: id, server_id: server_id.to_owned(), name, description: s(x, "description"), tags, attachment_id: att, key_b64: key, nonce_b64: nonce,
            animated: x.get("animated").and_then(Value::as_bool).unwrap_or(false),
        });
    }
    out
}

fn list_key(server_id: &str) -> String { format!("server_stickers_v1:{server_id}") }

/// A 404 from a server that has no sticker routes at all: the framework's own "Cannot GET /v1/stickers" (or no message). A feature's 404
/// ("Sticker not found") carries its own sentence and is an ordinary refusal.
fn is_route_absent(message: &str) -> bool {
    let m = message.trim();
    m.is_empty() || m.starts_with("Cannot ") || m.eq_ignore_ascii_case("not found")
}

fn unavailable_memory() -> &'static Mutex<HashMap<String, std::time::Instant>> {
    static M: OnceLock<Mutex<HashMap<String, std::time::Instant>>> = OnceLock::new();
    M.get_or_init(Default::default)
}

/// The words for a failed sticker call: never the server's raw text.
pub fn error_message(e: &cl_net::NetError, fallback: &str) -> String {
    match e {
        cl_net::NetError::Api { status: 404, message, .. } if is_route_absent(message) => UNAVAILABLE_MESSAGE.into(),
        cl_net::NetError::Api { status: 429, .. } => "Too many tries. Wait a few seconds and try again.".into(),
        cl_net::NetError::Offline(_) | cl_net::NetError::Timeout => "You're offline. Check your connection and try again.".into(),
        _ => fallback.to_owned(),
    }
}

/// One person-facing line for a refusal while managing stickers: the API's own refusal text where it is meant for people (limits,
/// names, permissions), else the fallback.
fn manage_error(e: cl_net::NetError, fallback: &str) -> SyncError {
    if let cl_net::NetError::Api { status, message, .. } = &e {
        if matches!(status, 400 | 403 | 409 | 413) && !message.trim().is_empty() && !message.starts_with("Cannot ") {
            let m = crate::server_mod::clean_error(message);
            if let Some((_, copy)) = crate::server_mod::emoji_error_copy(&m) { return SyncError::State(copy.replace("emoji", "sticker")); }
            return SyncError::State(m);
        }
    }
    SyncError::State(error_message(&e, fallback))
}

/// A picker tile. `kind`: `personal` | `server`.
#[derive(Debug, Clone, PartialEq)]
pub struct Tile {
    pub kind: &'static str,
    pub id: String,
    pub name: String,
    pub server_id: Option<String>,
    pub animated: bool,
    /// Accessible / long-press line: "name" or "name — description".
    pub hint: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    /// `recent` | `mine` | `server:<id>`
    pub id: String,
    pub title: String,
    pub tiles: Vec<Tile>,
    /// What an empty section says (Some = show the line).
    pub empty: Option<String>,
}

fn personal_tile(m: &crate::own_sync::stickers::MySticker) -> Tile {
    Tile { kind: "personal", id: m.id.clone(), name: m.name.clone(), server_id: None, animated: m.animated, hint: m.name.clone() }
}
fn server_tile(x: &ServerSticker) -> Tile {
    Tile { kind: "server", id: x.sticker_id.clone(), name: x.name.clone(), server_id: Some(x.server_id.clone()), animated: x.animated, hint: match &x.description { Some(d) => format!("{} — {d}", x.name), None => x.name.clone() } }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Recent { pub source: String, pub id: String, pub name: String, #[serde(default)] pub server_id: Option<String> }

/// Desktop `pushRecent`: `r` first, its older copy dropped, the list capped.
pub fn push_recent(list: &[Recent], r: Recent) -> Vec<Recent> {
    let mut out = vec![r.clone()];
    out.extend(list.iter().filter(|x| !(x.source == r.source && x.id == r.id)).cloned());
    out.truncate(RECENT_MAX);
    out
}

/// The picker's sections (desktop `StickerPicker` `sections`): Recent (only what still exists), this server, My stickers, then every
/// other server with stickers, A-Z. A non-empty `query` filters by name / description / tags and drops Recent.
pub fn sections(query: &str, current_server: Option<&str>, recent: &[Recent], mine: &[crate::own_sync::stickers::MySticker],
    lists: &[(String, String, Vec<ServerSticker>)] /* (server id, server name, its list), A-Z by name */, current_loaded: bool) -> Vec<Section> {
    let q = query.trim();
    let mut out = Vec::new();
    if q.is_empty() && !recent.is_empty() {
        let mut tiles = Vec::new();
        for r in recent {
            if r.source == "personal" {
                if let Some(m) = mine.iter().find(|m| m.id == r.id) { tiles.push(personal_tile(m)); }
            } else if let Some(sid) = &r.server_id {
                if let Some(x) = lists.iter().find(|(id, ..)| id == sid).and_then(|(_, _, l)| l.iter().find(|x| x.sticker_id == r.id)) { tiles.push(server_tile(x)); }
            }
        }
        if !tiles.is_empty() { out.push(Section { id: "recent".into(), title: "Recent".into(), tiles, empty: None }); }
    }
    let server_section = |id: &str, title: String| -> Option<Section> {
        let list = lists.iter().find(|(sid, ..)| sid == id).map(|(_, _, l)| l.as_slice()).unwrap_or(&[]);
        let tiles: Vec<Tile> = list.iter().filter(|x| matches(q, &x.name, x.description.as_deref(), &x.tags)).map(server_tile).collect();
        (!tiles.is_empty()).then(|| Section { id: format!("server:{id}"), title, tiles, empty: None })
    };
    let name_of = |id: &str| lists.iter().find(|(sid, ..)| sid == id).map(|(_, n, _)| n.clone()).unwrap_or_else(|| "Server".into());
    if let Some(cur) = current_server {
        let title = format!("{} (this server)", name_of(cur));
        match server_section(cur, title.clone()) {
            Some(sec) => out.push(sec),
            None if q.is_empty() && current_loaded => out.push(Section { id: format!("server:{cur}"), title, tiles: vec![],
                empty: Some("No stickers on this server yet. People who can manage emojis and stickers add them in Server settings.".into()) }),
            None => {}
        }
    }
    let mine_tiles: Vec<Tile> = mine.iter().filter(|m| matches(q, &m.name, None, &[])).map(personal_tile).collect();
    if !mine_tiles.is_empty() || q.is_empty() {
        out.push(Section { id: "mine".into(), title: "My stickers".into(), tiles: mine_tiles,
            empty: Some("No stickers of your own yet. Add a picture, or open a sticker someone sent and choose Add to My stickers.".into()) });
    }
    for (id, name, _) in lists.iter().filter(|(id, ..)| Some(id.as_str()) != current_server) {
        if let Some(sec) = server_section(id, name.clone()) { out.push(sec); }
    }
    out
}

// ── the engine ───────────────────────────────────────────────────────────────────────

impl Engine {
    fn stickers_known_unavailable(&self) -> bool {
        let base = &self.api.config().base_url;
        let mut m = unavailable_memory().lock().unwrap_or_else(|p| p.into_inner());
        match m.get(base) { Some(t) if t.elapsed() < UNAVAILABLE_TTL => true, Some(_) => { m.remove(base); false } None => false }
    }

    fn stickers_remember_unavailable(&self) {
        unavailable_memory().lock().unwrap_or_else(|p| p.into_inner()).insert(self.api.config().base_url.clone(), std::time::Instant::now());
    }

    /// Does this server have sticker routes (as far as we know)? False for 10 minutes after a framework 404.
    pub fn stickers_available(&self) -> bool { !self.stickers_known_unavailable() }

    /// Every sticker call: a server known to lack the feature is not asked again (no request loop from a picker, a message list or a
    /// realtime event); a framework 404 teaches us that.
    async fn sticker_call(&self, method: Method, path: &str, body: Option<Value>) -> std::result::Result<Value, cl_net::NetError> {
        if self.stickers_known_unavailable() {
            return Err(cl_net::NetError::Api { status: 404, message: "Cannot GET".into(), code: None, retry_after: None });
        }
        let r = self.api.request::<Value>(method, path, body.as_ref(), true).await;
        if let Err(cl_net::NetError::Api { status: 404, message, .. }) = &r { if is_route_absent(message) { self.stickers_remember_unavailable(); } }
        r
    }

    /// A server's cached stickers; `None` = never loaded on this device.
    pub fn server_stickers(&self, server_id: &str) -> Option<Vec<ServerSticker>> {
        let raw = self.with_read(|st| cl_store::repo::meta_get(st.conn(), &list_key(server_id))).ok().flatten()?;
        serde_json::from_str(&raw).ok()
    }

    fn put_server_stickers(&self, server_id: &str, list: &[ServerSticker]) -> bool {
        let old = self.server_stickers(server_id);
        // Permanent (art_retention.rs): archive the old and new rows (also when the list is unchanged: seeds the archive after an upgrade).
        if let Some(o) = &old { self.archive_put("sticker", &o.iter().map(ServerSticker::as_emoji).collect::<Vec<_>>()); }
        self.archive_put("sticker", &list.iter().map(ServerSticker::as_emoji).collect::<Vec<_>>());
        if old.as_deref() == Some(list) { return false; }
        let json = serde_json::to_string(list).unwrap_or_else(|_| "[]".into());
        let _ = self.with_store(|st| cl_store::repo::meta_set(st.conn(), &list_key(server_id), &json));
        self.emit(EngineEvent::OwnDataChanged(CHANGED_SLOT.into()));
        true
    }

    /// `GET /servers/:sid/stickers`: cache it, warm the first images, tell the UI when it changed. A server without the routes (or one
    /// we are no longer in) is an empty list, quietly.
    pub async fn refresh_server_stickers(&self, server_id: &str) -> Result<Vec<ServerSticker>> {
        if !is_uuid(server_id) { return Ok(vec![]); }
        let v = match self.sticker_call(Method::GET, &format!("/servers/{server_id}/stickers"), None).await {
            Ok(v) => v,
            Err(cl_net::NetError::Api { status: 403, .. }) => { self.put_server_stickers(server_id, &[]); return Ok(vec![]); }
            Err(e) if matches!(&e, cl_net::NetError::Api { status: 404, message, .. } if is_route_absent(message)) => {
                if self.server_stickers(server_id).is_none() { self.put_server_stickers(server_id, &[]); }
                return Ok(self.server_stickers(server_id).unwrap_or_default());
            }
            Err(e) => return Err(SyncError::State(error_message(&e, "Couldn't load stickers."))),
        };
        let list = parse_list(&v, server_id);
        self.put_server_stickers(server_id, &list);
        self.warm_stickers(server_id, &list);
        Ok(list)
    }

    /// `GET /stickers`: every server the caller is in, in one read (the picker). Servers we had a list for that came back without
    /// stickers have none now.
    pub async fn refresh_all_stickers(&self) -> Result<()> {
        let v = match self.sticker_call(Method::GET, "/stickers", None).await {
            Ok(v) => v,
            Err(e) if matches!(&e, cl_net::NetError::Api { status: 404, message, .. } if is_route_absent(message)) => return Ok(()),
            Err(e) => return Err(SyncError::State(error_message(&e, "Couldn't load server stickers."))),
        };
        let mut seen: Vec<String> = Vec::new();
        for srv in v.get("servers").and_then(Value::as_array).into_iter().flatten() {
            let Some(sid) = s(srv, "server_id").filter(|x| is_uuid(x)) else { continue };
            let list = parse_list(srv.get("stickers").unwrap_or(&Value::Null), &sid);
            self.put_server_stickers(&sid, &list);
            self.warm_stickers(&sid, &list);
            seen.push(sid);
        }
        for sv in self.servers().unwrap_or_default() {
            if !seen.contains(&sv.server_id) && self.server_stickers(&sv.server_id).is_some_and(|l| !l.is_empty()) { self.put_server_stickers(&sv.server_id, &[]); }
        }
        Ok(())
    }

    fn warm_stickers(&self, server_id: &str, list: &[ServerSticker]) {
        let e = self.arc();
        let sid = server_id.to_owned();
        let warm: Vec<ServerEmoji> = list.iter().take(24).map(ServerSticker::as_emoji).collect();
        if warm.is_empty() || tokio::runtime::Handle::try_current().is_err() { return; }
        tokio::spawn(async move { e.prefetch_server_emojis(&sid, &warm).await });
    }

    /// A server sticker's decrypted image + MIME type (fetched and cached on first use).
    pub async fn server_sticker_image(&self, server_id: &str, sticker_id: &str, network: bool) -> Option<(Vec<u8>, String)> {
        let live = self.server_stickers(server_id).and_then(|l| l.into_iter().find(|x| x.sticker_id == sticker_id)).map(|x| x.as_emoji());
        let e = match live {
            Some(e) => e,
            None => match self.archived("sticker", sticker_id) {
                Some(r) => r.as_emoji(),
                None if network => self.remote_resolve_by_id("sticker", server_id, sticker_id).await?.as_emoji(),
                None => return None,
            },
        };
        self.server_image_of(&e, network).await
    }

    /// The image of a server sticker id with no server context: the archive only.
    pub async fn server_sticker_image_any(&self, sticker_id: &str, network: bool) -> Option<(Vec<u8>, String)> {
        let e = self.archived("sticker", sticker_id)?.as_emoji();
        self.server_image_of(&e, network).await
    }

    /// Has this phone ever seen this server sticker (live or since removed)?
    pub fn sticker_archived(&self, sticker_id: &str) -> bool { self.archived("sticker", sticker_id).is_some() }

    /// What a server-sticker reference is in this context: `resolved` | `loading` (the server's list has not loaded) | `unavailable`
    /// (deleted, or the server has no stickers).
    pub fn server_sticker_state(&self, server_id: &str, sticker_id: &str) -> &'static str {
        let list = self.server_stickers(server_id);
        let in_list = list.as_ref().is_some_and(|l| l.iter().any(|x| x.sticker_id == sticker_id));
        let archived = self.archived("sticker", sticker_id).is_some();
        let pending = !in_list && !archived && self.resolve_ask("sticker", server_id, sticker_id) == crate::art_resolve::Ask::Pending;
        crate::art_retention::resolve_state_with(list.is_some(), in_list, archived, pending)
    }

    /// A personal sticker's image on this device: My stickers first, then ones received (shared with personal emojis).
    pub fn personal_sticker_image(&self, id: &str) -> Option<(Vec<u8>, String)> {
        if !is_emoji_id(id) { return None; }
        if let Ok(found) = self.my_sticker_bytes(id) { return Some(found); }
        self.personal_emoji_image(id)
    }

    // ── send ────────────────────────────────────────────────────────────────────────

    /// Desktop `attachStickerBytes`: add a personal sticker's `bytes_b64` to the outgoing JSON at the last moment before encryption.
    /// Unchanged when there is nothing to add; the sticker is dropped (fallback text only) when its bytes are not on this device.
    pub(crate) fn attach_stickers(&self, content_json: &str) -> String {
        if !content_json.contains("\"sticker\"") { return content_json.to_owned(); }
        let Ok(mut v) = serde_json::from_str::<Value>(content_json) else { return content_json.to_owned() };
        let Some(r) = ref_of(&v) else { return content_json.to_owned() };
        if r.source != "personal" { return content_json.to_owned(); }
        if v["sticker"].get("bytes_b64").and_then(Value::as_str).is_some_and(|b| !b.is_empty()) { return content_json.to_owned(); }
        match self.personal_sticker_image(&r.id).filter(|(b, _)| b.len() <= MAX_BYTES) {
            Some((bytes, mime)) => {
                let animated = is_animated(&bytes, &mime);
                v["sticker"]["mime"] = mime.into();
                v["sticker"]["animated"] = animated.into();
                v["sticker"]["bytes_b64"] = b64(&bytes).into();
            }
            None => { if let Some(o) = v.as_object_mut() { o.remove("sticker"); } }
        }
        v.to_string()
    }

    /// Desktop `takeSticker`, at ingest: validate the sender's `sticker`, strip its bytes (history never holds them) and file the verified
    /// image in the received cache. A malformed one is dropped (the row shows the fallback text, never a broken image). True when the
    /// content changed.
    pub(crate) fn take_sticker(&self, content: &mut Value) -> bool {
        let Some(o) = content.as_object_mut() else { return false };
        let Some(raw) = o.remove("sticker") else { return false };
        if o.get("type").and_then(Value::as_str) != Some("text") || payload_problem(&raw).is_some() { return true; }
        let name = raw["name"].as_str().unwrap_or_default().to_owned();
        let id = raw["id"].as_str().unwrap_or_default().to_owned();
        if raw["source"] == "server" {
            o.insert("sticker".into(), json!({ "source": "server", "id": id, "name": name, "server_id": raw["server_id"] }));
            return true;
        }
        match validate_payload(&raw) {
            Some(v) => {
                if !self.my_stickers().iter().any(|m| m.id == v.id) { self.file_received_emoji(&v); }
                o.insert("sticker".into(), json!({ "source": "personal", "id": v.id, "name": v.name, "mime": v.mime, "animated": v.animated }));
            }
            None => { /* hash / magic / size failed: the fallback text only */ }
        }
        true
    }

    /// Desktop `handleSendSticker`: send one sticker into a conversation (optionally as a reply). A server sticker inside ITS OWN server's
    /// channel goes as a reference; anywhere else (a DM, a group, another server) its image is fetched and sent as personal bytes so a
    /// recipient who is not a member still sees it. The channel's SEND_MESSAGES gate and the send rate limit apply like any message.
    pub async fn send_sticker(&self, conversation_id: &str, kind: &str, id: &str, server_id: Option<&str>, name: &str, reply_to_id: Option<&str>) -> Result<String> {
        let r = match kind {
            "personal" => {
                let (bytes, mime) = self.personal_sticker_image(id).ok_or_else(|| SyncError::State("That sticker is not on this device.".into()))?;
                let nm = self.my_stickers().into_iter().find(|m| m.id == id).map(|m| m.name).filter(|n| is_name(n)).or_else(|| Some(name.to_owned()).filter(|n| is_name(n))).unwrap_or_else(|| "sticker".into());
                StickerRef { source: "personal".into(), id: id.into(), name: nm, server_id: None, animated: Some(is_animated(&bytes, &mime)), mime: Some(mime) }
            }
            "server" => {
                let sid = server_id.filter(|x| is_uuid(x)).ok_or_else(|| SyncError::State("That sticker could not be sent.".into()))?;
                if !is_uuid(id) || !is_name(name) { return Err(SyncError::State("That sticker could not be sent.".into())); }
                if self.server_of_channel(conversation_id).as_deref() == Some(sid) {
                    StickerRef { source: "server".into(), id: id.into(), name: name.into(), server_id: Some(sid.into()), mime: None, animated: None }
                } else {
                    let (bytes, _) = self.server_sticker_image(sid, id, true).await.ok_or_else(|| SyncError::State("That sticker could not be loaded. Try again.".into()))?;
                    self.personal_ref_from_bytes(&bytes, name).ok_or_else(|| SyncError::State("That sticker could not be loaded. Try again.".into()))?
                }
            }
            _ => return Err(SyncError::State("That sticker could not be sent.".into())),
        };
        if let Some(sid) = self.server_of_channel(conversation_id) {
            let g = crate::chat_perms::gates(self.channel_perms(&sid, conversation_id));
            if let Some(why) = crate::chat_perms::text_refusal(&g, true, "", false) { return Err(SyncError::State(why.into())); }
        }
        if let Some(e) = self.rate_limit_refusal() { return Err(e); }
        let msg_id = self.send_content(conversation_id, build_content(&r, reply_to_id))?;
        self.note_sent_for_rate_limit();
        self.note_recent_sticker(&Recent { source: kind.into(), id: id.into(), name: r.name.clone(), server_id: server_id.map(str::to_owned).filter(|_| kind == "server") });
        Ok(msg_id)
    }

    /// Desktop `serverStickerAsPersonal`: file `bytes` in the received cache under their content hash and name them.
    fn personal_ref_from_bytes(&self, bytes: &[u8], name: &str) -> Option<StickerRef> {
        if bytes.is_empty() || bytes.len() > MAX_BYTES { return None; }
        let mime = sniff_mime(bytes)?;
        let id = id_from_bytes(bytes);
        let animated = is_animated(bytes, mime);
        if !self.my_stickers().iter().any(|m| m.id == id) {
            self.store_received_emoji(&Validated { id: id.clone(), name: name.into(), mime, animated, bytes: bytes.to_vec() }).ok()?;
        }
        Some(StickerRef { source: "personal".into(), id, name: name.into(), server_id: None, mime: Some(mime.into()), animated: Some(animated) })
    }

    // ── recent ──────────────────────────────────────────────────────────────────────

    pub fn recent_stickers(&self) -> Vec<Recent> {
        self.meta(RECENT_KEY).ok().flatten().and_then(|j| serde_json::from_str::<Vec<Recent>>(&j).ok()).unwrap_or_default().into_iter()
            .filter(|r| is_name(&r.name) && match r.source.as_str() { "personal" => is_emoji_id(&r.id), "server" => is_uuid(&r.id) && r.server_id.as_deref().is_some_and(is_uuid), _ => false })
            .take(RECENT_MAX).collect()
    }

    fn note_recent_sticker(&self, r: &Recent) {
        let json = serde_json::to_string(&push_recent(&self.recent_stickers(), r.clone())).unwrap_or_default();
        let _ = self.with_store(|st| cl_store::repo::meta_set(st.conn(), RECENT_KEY, &json));
    }

    // ── the picker ──────────────────────────────────────────────────────────────────

    /// The picker's sections for a query, in a server's channel (`current_server`) or elsewhere.
    pub fn sticker_sections(&self, query: &str, current_server: Option<&str>) -> Vec<Section> {
        let mut lists: Vec<(String, String, Vec<ServerSticker>)> = Vec::new();
        for sv in self.servers().unwrap_or_default() {
            if let Some(l) = self.server_stickers(&sv.server_id) { lists.push((sv.server_id, sv.name, l)); }
        }
        lists.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()));
        let current_loaded = current_server.is_some_and(|c| self.server_stickers(c).is_some());
        sections(query, current_server, &self.recent_stickers(), &self.my_stickers(), &lists, current_loaded)
    }

    // ── save, manage ────────────────────────────────────────────────────────────────

    /// Desktop `addToMyStickersItem` / `saveBytesToMyStickers`: save a received personal sticker or a server sticker to My stickers.
    /// Returns (saved, message): the message is the toast.
    pub async fn save_to_my_stickers(&self, kind: &str, id: &str, server_id: Option<&str>, name: &str) -> (bool, String) {
        let bytes = if kind == "personal" { self.personal_sticker_image(id).map(|(b, _)| b) }
            else if let Some(sid) = server_id { self.server_sticker_image(sid, id, true).await.map(|(b, _)| b) } else { None };
        let Some(bytes) = bytes else { return (false, "That sticker is not available to save.".into()) };
        let sid = id_from_bytes(&bytes);
        let mine = self.my_stickers();
        if let Some(m) = mine.iter().find(|m| m.id == sid) { return (false, format!("That sticker is already in My stickers as \"{}\".", m.name)); }
        if mine.len() >= LIBRARY_MAX { return (false, format!("My stickers is full ({LIBRARY_MAX} max). Remove one in Settings > Activity & Style first.")); }
        let taken: Vec<String> = mine.iter().map(|m| m.name.clone()).collect();
        let chosen = crate::server_emoji::unique_name(&taken, name);
        match self.add_my_sticker(&chosen, &bytes) {
            Ok(m) => (true, format!("Added \"{}\" to My stickers.", m.name)),
            Err(SyncError::State(m)) if m.contains("too large") => (false, "That sticker is too large to save.".into()),
            Err(_) => (false, "That sticker could not be saved.".into()),
        }
    }

    /// `POST /servers/:sid/stickers` (desktop `createServerStickerFromBytes`): validate, encrypt the picture client-side, upload it under
    /// the server's emoji prefix, register it. The server shrinks it to fit 320 px / 512 KiB. Needs MANAGE_EMOJIS (the server decides).
    pub async fn sticker_upload(&self, server_id: &str, name: &str, description: &str, tags: &[String], bytes: Vec<u8>) -> Result<()> {
        use cl_crypto::blob;
        let name = name.trim().to_lowercase();
        if !is_name(&name) { return Err(SyncError::State(crate::server_mod::NAME_RULE_COPY.into())); }
        if bytes.len() > 5 * 1024 * 1024 { return Err(SyncError::State(format!("File is {:.1} MB. Maximum is 5 MB.", bytes.len() as f64 / 1024.0 / 1024.0))); }
        let Some(mime) = sniff_mime(&bytes) else { return Err(SyncError::State("Unsupported file type. Use JPG, PNG, WEBP, or GIF.".into())) };
        self.explicit_asset_gate(&bytes, &name, "sticker").await?;
        let description = description.trim();
        if description.chars().count() > DESCRIPTION_MAX || description.chars().any(|c| c.is_control()) { return Err(SyncError::State(format!("Descriptions are up to {DESCRIPTION_MAX} characters."))); }
        if tags.len() > TAGS_MAX || tags.iter().any(|t| !is_tag(t)) { return Err(SyncError::State("Tags: up to 5, letters, numbers and underscores.".into())); }
        if self.server_stickers(server_id).is_some_and(|l| l.iter().any(|x| x.name == name)) { return Err(SyncError::State(format!("A sticker named \"{name}\" already exists on this server."))); }
        let key = blob::generate_file_key();
        let iv = blob::generate_iv();
        let ct = tokio::task::spawn_blocking({ let (k, iv) = (key.clone(), iv); move || blob::seal(k.as_ref(), &iv, &bytes) })
            .await.map_err(|e| SyncError::State(e.to_string()))?.map_err(|e| SyncError::Crypto(e.to_string()))?;
        let init: Value = self.sticker_call(Method::POST, "/attachments/initiate", Some(json!({ "size_bytes": ct.len(), "mime_type": mime, "server_id": server_id })))
            .await.map_err(|e| manage_error(e, "Upload failed. Try again."))?;
        let (Some(att), Some(url)) = (s(&init, "attachment_id"), s(&init, "upload_url")) else { return Err(SyncError::State("The server sent no upload URL.".into())) };
        self.api.put_blob(&url, mime, ct, |_| {}).await.map_err(|e| manage_error(e, "Upload failed. Try again."))?;
        let mut body = json!({ "name": name, "attachment_id": att, "key_b64": b64(key.as_ref()), "nonce_b64": b64(&iv) });
        if !description.is_empty() { body["description"] = description.into(); }
        if !tags.is_empty() { body["tags"] = json!(tags); }
        self.sticker_call(Method::POST, &format!("/servers/{server_id}/stickers"), Some(body)).await.map_err(|e| manage_error(e, "Upload failed. Try again."))?;
        let _ = self.refresh_server_stickers(server_id).await;
        Ok(())
    }

    /// `PATCH /servers/:sid/stickers/:id`: rename and / or change the description and tags (`None` = leave alone).
    pub async fn sticker_update(&self, server_id: &str, sticker_id: &str, name: Option<&str>, description: Option<&str>, tags: Option<&[String]>) -> Result<()> {
        let mut body = json!({});
        if let Some(n) = name { let n = n.trim().to_lowercase(); if !is_name(&n) { return Err(SyncError::State(crate::server_mod::NAME_RULE_COPY.into())); } body["name"] = n.into(); }
        if let Some(d) = description {
            let d = d.trim();
            if d.chars().count() > DESCRIPTION_MAX || d.chars().any(|c| c.is_control()) { return Err(SyncError::State(format!("Descriptions are up to {DESCRIPTION_MAX} characters."))); }
            body["description"] = d.into();
        }
        if let Some(t) = tags {
            if t.len() > TAGS_MAX || t.iter().any(|x| !is_tag(x)) { return Err(SyncError::State("Tags: up to 5, letters, numbers and underscores.".into())); }
            body["tags"] = json!(t);
        }
        if !is_uuid(sticker_id) { return Err(SyncError::State("That sticker is gone.".into())); }
        self.sticker_call(Method::PATCH, &format!("/servers/{server_id}/stickers/{sticker_id}"), Some(body)).await.map_err(|e| manage_error(e, "Couldn't save. Try again."))?;
        let _ = self.refresh_server_stickers(server_id).await;
        Ok(())
    }

    pub async fn sticker_delete(&self, server_id: &str, sticker_id: &str) -> Result<()> {
        if !is_uuid(sticker_id) { return Err(SyncError::State("That sticker is gone.".into())); }
        self.sticker_call(Method::DELETE, &format!("/servers/{server_id}/stickers/{sticker_id}"), None).await.map_err(|e| manage_error(e, "Couldn't delete. Try again."))?;
        let _ = self.refresh_server_stickers(server_id).await;
        Ok(())
    }

    /// `server:stickers_updated {server_id}`: re-read a list this device already holds (never fetch one nobody opened).
    pub(crate) fn on_sticker_event(&self, data: &Value) {
        let Some(sid) = s(data, "server_id") else { return };
        if self.server_stickers(&sid).is_none() { return; }
        let e = self.arc();
        tokio::spawn(async move { let _ = e.refresh_server_stickers(&sid).await; });
    }
}

/// The slot name carried by `EngineEvent::OwnDataChanged` when a server's sticker list changed.
pub const CHANGED_SLOT: &str = "server_stickers";
