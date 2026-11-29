//! Personal ("My Emojis") emojis inside messages — desktop `utils/personalEmoji/{token,wire,store}.ts`
//! and `packages/shared/content.ts` (`PersonalEmojiPayload`).
//!
//! A personal emoji travels as the inline token `<:name:p_…>` where the id is `p_` + the first 32
//! hex of SHA-256(image bytes). There is nothing on the server to fetch it from, so a text / edit /
//! reaction whose text uses one carries `personal_emojis: [{id, name, mime, animated, bytes_b64}]`,
//! once per distinct emoji (at most 6).
//!
//! SEND (`attach`): added at the last moment before encryption, so the outbox and the local row
//! never hold the bytes. The images come from My Emojis or from the received cache.
//! RECEIVE (`take`): right after decryption the array is stripped from the content (history never
//! holds the bytes twice) and each entry is checked — the sender is untrusted: the hash must equal
//! the id, the bytes must be PNG/JPEG/WebP/GIF by magic number, at most 256 KB, a valid name, and
//! only ids the message's own tokens reference are kept. Survivors go to the received cache
//! (`recv_emojis`, sealed files under `<media_dir>/own/recv_emojis/`), a bounded LRU like desktop's
//! (300 entries / 24 MB).
use cl_crypto::encoding::{b64, from_b64};
use cl_store::own::{self, RecvEmojiRow};
use serde_json::{json, Value};

use crate::engine::Engine;
use crate::own_sync::emojis::{id_from_bytes, is_animated, is_emoji_id, is_emoji_name, sniff_mime, MAX_BYTES};
use crate::own_sync::files;

pub const MAX_PER_MESSAGE: usize = 6;
/// What a custom status / keepsake emoji may be (no JPEG, no SVG) — also the receive allow-list.
pub const STATUS_EMOJI_MIMES: &[&str] = &["image/webp", "image/png", "image/gif"];
/// A delivery older than this is re-sent next time, so a friend whose cache evicted it recovers.
const STATUS_EMOJI_TTL_MS: i64 = 30 * 24 * 60 * 60 * 1000;
pub const CACHE_MAX_ENTRIES: usize = 300;
pub const CACHE_MAX_BYTES: i64 = 24 * 1024 * 1024;
const SUB: &str = "recv_emojis";
const LEDGER_MAX_EMOJIS: usize = 100;
/// A queued share that never settled (a friend with no usable device keeps it retrying) is not
/// waited on forever: after this the next share may queue again.
const PENDING_TTL_MS: i64 = 24 * 60 * 60 * 1000;

/// emoji id -> friend user id -> when (ms) it was delivered.
type Ledger = std::collections::BTreeMap<String, std::collections::BTreeMap<String, i64>>;
/// outbox message id -> (emoji id, friend user id, queued at ms).
type Pending = std::collections::BTreeMap<String, (String, String, i64)>;

pub(crate) fn ledger_has(l: &Ledger, emoji: &str, friend: &str, now: i64) -> bool {
    l.get(emoji).and_then(|m| m.get(friend)).is_some_and(|at| now - *at < STATUS_EMOJI_TTL_MS)
}

fn pending_has(p: &Pending, emoji: &str, friend: &str, now: i64) -> bool {
    p.values().any(|(e, f, at)| e == emoji && f == friend && now - *at < PENDING_TTL_MS)
}

/// Desktop `ledgerRecord`: the delivery added, expired rows dropped, at most 100 emojis kept (newest).
pub(crate) fn ledger_record(l: Ledger, emoji: &str, friend: &str, now: i64) -> Ledger {
    let mut out: Ledger = l.into_iter().filter_map(|(e, m)| {
        let kept: std::collections::BTreeMap<String, i64> = m.into_iter().filter(|(_, at)| now - *at < STATUS_EMOJI_TTL_MS).collect();
        (!kept.is_empty()).then_some((e, kept))
    }).collect();
    out.entry(emoji.to_owned()).or_default().insert(friend.to_owned(), now);
    if out.len() > LEDGER_MAX_EMOJIS {
        let mut by_age: Vec<(String, i64)> = out.iter().map(|(e, m)| (e.clone(), m.values().copied().max().unwrap_or(0))).collect();
        by_age.sort_by_key(|(_, newest)| *newest);
        for (e, _) in by_age.into_iter().take(out.len() - LEDGER_MAX_EMOJIS) { out.remove(&e); }
    }
    out
}

/// Personal-emoji tokens in `text` as (name, id), in order, de-duplicated by id.
pub fn tokens_in(text: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    if !text.contains("<:") { return out; }
    for seg in crate::text::segments(text, None) {
        if let crate::text::Segment::Emoji { name, id } = seg {
            if is_emoji_id(&id) && !out.iter().any(|(_, i)| *i == id) {
                out.push((name, id));
            }
        }
    }
    out
}

/// The text-bearing field whose tokens `personal_emojis` backs: text/edit bodies, a reaction's key.
pub fn token_source(content: &Value) -> Option<&str> {
    match content.get("type").and_then(Value::as_str)? {
        "text" | "edit" => content.get("text").and_then(Value::as_str),
        "reaction" => content.get("emoji").and_then(Value::as_str),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Validated {
    pub id: String,
    pub name: String,
    pub mime: &'static str,
    pub animated: bool,
    pub bytes: Vec<u8>,
}

/// One untrusted payload entry (desktop `validateWireEmoji`). Mime and the animated flag come from
/// the bytes, never from the sender.
pub fn validate_entry(raw: &Value) -> Option<Validated> {
    let id = raw.get("id").and_then(Value::as_str).filter(|i| is_emoji_id(i))?;
    let b = raw.get("bytes_b64").and_then(Value::as_str).filter(|b| !b.is_empty())?;
    let name = raw.get("name").and_then(Value::as_str).filter(|n| is_emoji_name(n))?;
    // base64 of N bytes is ceil(N/3)*4 chars: refuse before decoding anything.
    if b.len() > MAX_BYTES.div_ceil(3) * 4 + 4 { return None; }
    let bytes = from_b64(b).ok()?;
    if bytes.is_empty() || bytes.len() > MAX_BYTES { return None; }
    let mime = sniff_mime(&bytes)?;
    if id_from_bytes(&bytes) != id { return None; }
    Some(Validated { id: id.into(), name: name.into(), mime, animated: is_animated(&bytes, mime), bytes })
}

/// A whole `personal_emojis` array: bad entries dropped, at most 6 looked at, ids de-duplicated.
pub fn validate_payload(raw: &Value) -> Vec<Validated> {
    let mut out: Vec<Validated> = Vec::new();
    for item in raw.as_array().map(|a| &a[..a.len().min(MAX_PER_MESSAGE)]).unwrap_or(&[]) {
        if let Some(v) = validate_entry(item) {
            if !out.iter().any(|o| o.id == v.id) { out.push(v); }
        }
    }
    out
}

/// Desktop `codeRanges`: byte ranges of inline code and code blocks (literal text).
fn code_ranges(text: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    if !text.contains('`') { return out; }
    let mut i = 0;
    while i < text.len() {
        let rest = &text[i..];
        if rest.starts_with("```") {
            let end = rest[3..].find("```").map(|c| i + 3 + c + 3).unwrap_or(text.len());
            out.push((i, end));
            i = end;
        } else if rest.starts_with('`') {
            let line_end = rest[1..].find('\n').map(|n| i + 1 + n).unwrap_or(text.len());
            match rest[1..].find('`').map(|c| i + 1 + c) {
                Some(close) if close < line_end => { out.push((i, close + 1)); i = close + 1; }
                _ => { out.push((i, line_end)); i = line_end; }
            }
        } else {
            i += rest.chars().next().map_or(1, char::len_utf8);
        }
    }
    out
}

/// Desktop `toShortcode`: case-insensitive, a space or dash counts as an underscore.
fn to_shortcode(s: &str) -> String {
    s.to_lowercase().chars().map(|c| if c == ' ' || c == '-' { '_' } else { c }).collect()
}

/// Desktop `resolveTypedShortcodes` for My Emojis: every typed `:name:` naming one of `personal`
/// ((name, id)) becomes its `<:name:id>` token. Existing tokens and code are left alone; a purely
/// numeric name glued to a preceding letter/digit (`10:30:45`) is a clock, not an emoji.
pub fn resolve_typed(text: &str, personal: &[(String, String)]) -> String {
    if personal.is_empty() || !text.contains(':') { return text.to_owned(); }
    let code = code_ranges(text);
    let in_code = |i: usize| code.iter().any(|&(a, b)| i >= a && i < b);
    let lookup = |n: &str| personal.iter().find(|(name, _)| to_shortcode(name) == to_shortcode(n));
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        let rest = &text[i..];
        if rest.starts_with("<:") || rest.starts_with("<@") {
            if let Some(end) = rest.find('>').filter(|e| !rest[1..*e].contains('<')) {
                out.push_str(&rest[..=end]);
                i += end + 1;
                continue;
            }
        }
        if rest.starts_with(':') {
            let body = &rest[1..];
            let len = body.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '+' || c == '-')).unwrap_or(body.len());
            let name = &body[..len];
            if len >= 2 && len <= 32 && body[len..].starts_with(':') && !in_code(i) {
                let glued = out.chars().next_back().is_some_and(|c| c.is_ascii_alphanumeric());
                let clock = name.bytes().all(|b| b.is_ascii_digit()) && glued;
                if let Some((n, id)) = (!clock).then(|| lookup(name)).flatten() {
                    out.push_str(&format!("<:{n}:{id}>"));
                    i += len + 2;
                    continue;
                }
            }
        }
        let ch = rest.chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

impl Engine {
    /// My Emojis as (name, id), for typed-shortcode resolution.
    pub fn personal_shortcodes(&self) -> Vec<(String, String)> {
        self.my_emojis().into_iter().map(|m| (m.name, m.id)).collect()
    }

    /// The display → wire crossing for outgoing text: typed `:name:` of My Emojis become tokens,
    /// then standard shortcodes become glyphs (tokens are never touched).
    pub fn outgoing_text(&self, text: &str) -> String {
        let resolved = resolve_typed(text, &self.personal_shortcodes());
        crate::emoji::convert_all(&resolved, self.emoji_skin())
    }

    /// The image of any personal emoji on this device — My Emojis first, then ones received —
    /// with its MIME type. `None`: this device never got it (draw the unavailable glyph).
    pub fn personal_emoji_image(&self, id: &str) -> Option<(Vec<u8>, String)> {
        if !is_emoji_id(id) { return None; }
        if let Ok(found) = self.my_emoji_bytes(id) { return Some(found); }
        let row = self.with_read(|s| own::recv_emoji(s.conn(), id)).ok().flatten()?;
        let bytes = files::open(self, SUB, id, &row.key_b64).ok()?;
        let now = cl_net::api::now_ms();
        // A coarse LRU stamp: one write per emoji per minute at most.
        if now - row.used_at > 60_000 {
            let _ = self.with_store(|s| own::recv_emoji_touch(s.conn(), id, now));
        }
        Some((bytes, row.mime))
    }

    /// Desktop `attachPersonalEmojis`: the outgoing JSON plus `personal_emojis` for every personal
    /// token it uses whose image this device has. Unchanged when there is nothing to add.
    pub(crate) fn attach_personal_emojis(&self, content_json: &str) -> String {
        let Ok(mut v) = serde_json::from_str::<Value>(content_json) else { return content_json.to_owned() };
        let Some(source) = token_source(&v) else { return content_json.to_owned() };
        let tokens = tokens_in(source);
        let payload: Vec<Value> = tokens.into_iter().take(MAX_PER_MESSAGE).filter_map(|(name, id)| {
            let (bytes, mime) = self.personal_emoji_image(&id)?;
            let name = if is_emoji_name(&name) { name } else { "emoji".into() };
            let animated = is_animated(&bytes, &mime);
            Some(json!({ "id": id, "name": name, "mime": mime, "animated": animated, "bytes_b64": b64(&bytes) }))
        }).collect();
        if payload.is_empty() { return content_json.to_owned(); }
        v["personal_emojis"] = Value::Array(payload);
        v.to_string()
    }

    /// Desktop `takePersonalEmojis`: strip `personal_emojis` from received content and file the
    /// verified images its tokens use. Returns true when the field was there (content changed).
    pub(crate) fn take_personal_emojis(&self, content: &mut Value) -> bool {
        let Some(raw) = content.as_object_mut().and_then(|o| o.remove("personal_emojis")) else { return false };
        let wanted: Vec<String> = token_source(content).map(tokens_in).unwrap_or_default().into_iter().map(|(_, id)| id).collect();
        if wanted.is_empty() { return true; }
        for e in validate_payload(&raw).into_iter().filter(|e| wanted.contains(&e.id)) {
            self.file_received_emoji(&e);
        }
        true
    }

    /// Ingest-time filing of a received image (emoji or sticker). The sender's bytes are stripped from the stored message and the relay
    /// deletes its copy once the page is acknowledged, so a filing that fails here is the image gone for good (an invisible "not available"
    /// forever, found on iOS where the extension and the app both write the database). One short retry for a busy database / a transient
    /// file error, and a diagnostic line when it still fails, so the loss is at least visible in the report.
    pub(crate) fn file_received_emoji(&self, e: &Validated) {
        for (i, wait_ms) in [0u64, 60, 250].into_iter().enumerate() {
            if wait_ms > 0 { std::thread::sleep(std::time::Duration::from_millis(wait_ms)); }
            match self.store_received_emoji(e) {
                Ok(()) => return,
                Err(err) if i == 2 => { self.emit(crate::engine::EngineEvent::Diagnostic(format!("received image {} could not be filed: {err}", &e.id[..e.id.len().min(10)]))); }
                Err(_) if self.db_suspended() => return, // the gate is up: the whole page is refused too and comes again
                Err(_) => {}
            }
        }
    }

    pub(crate) fn store_received_emoji(&self, e: &Validated) -> crate::Result<()> {
        let now = cl_net::api::now_ms();
        // Already ours, or already cached with its file: just a use.
        if self.my_emojis().iter().any(|m| m.id == e.id) { return Ok(()); }
        if let Some(row) = self.with_store(|s| own::recv_emoji(s.conn(), &e.id))? {
            if files::has_file(self, SUB, &e.id) {
                let _ = self.with_store(|s| own::recv_emoji_touch(s.conn(), &e.id, now));
                return Ok(());
            }
            let _ = row;
        }
        let key = files::seal_new(self, SUB, &e.id, &e.bytes)?;
        self.with_store(|s| own::recv_emoji_put(s.conn(), &RecvEmojiRow {
            id: e.id.clone(), name: e.name.clone(), mime: e.mime.into(), animated: e.animated, size: e.bytes.len() as i64, used_at: now, key_b64: key,
        }))?;
        self.evict_received_emojis();
        Ok(())
    }

    /// Desktop `shareStatusEmoji` (utils/personalEmoji/statusEmoji.ts), used for the keepsake-rain emoji:
    /// hand the image behind my personal emoji `id` to every accepted friend that has a DM and has not been
    /// given it in the last 30 days, as a hidden `profile_update` carrying a `status_emoji` field, queued
    /// through the normal end-to-end encrypted outbox. Nothing about it touches the server beyond the
    /// ordinary encrypted relay. Returns how many deliveries were queued. Only PNG / WebP / GIF are shared.
    pub fn share_personal_emoji_with_friends(&self, id: &str) -> u32 {
        let Some(me) = self.user_id() else { return 0 };
        if !is_emoji_id(id) { return 0; }
        let Some(friends) = self.friends() else { return 0 };
        let now = cl_net::api::now_ms();
        let ledger = self.status_emoji_ledger();
        let pending = self.status_emoji_pending();
        let dms: Vec<(String, String)> = self.with_store(|s| cl_store::repo::conversations(s.conn())).unwrap_or_default().into_iter()
            .filter(|c| c.kind == "dm").filter_map(|c| c.other_user_id.map(|o| (o, c.id))).collect();
        let mut targets: Vec<(String, String)> = vec![];
        for f in &friends.accepted {
            if f.user_id == me || targets.iter().any(|(u, _)| *u == f.user_id) { continue; }
            if let Some((_, conv)) = dms.iter().find(|(o, _)| *o == f.user_id) {
                // Delivered recently, or already queued and not settled yet: nothing to add.
                if ledger_has(&ledger, id, &f.user_id, now) || pending_has(&pending, id, &f.user_id, now) { continue; }
                targets.push((f.user_id.clone(), conv.clone()));
            }
        }
        if targets.is_empty() { return 0; }
        let Ok((bytes, _)) = self.my_emoji_bytes(id) else { return 0 };
        let raw = json!({ "id": id, "name": "status", "bytes_b64": b64(&bytes) });
        let Some(v) = validate_entry(&raw) else { return 0 };
        if !STATUS_EMOJI_MIMES.contains(&v.mime) { return 0; }
        let wire = json!({ "id": id, "mime": v.mime, "animated": v.animated, "bytes_b64": b64(&v.bytes) });
        let mut sent = 0;
        let mut pending = pending;
        for (uid, conv) in targets {
            let content = json!({ "type": "profile_update", "user_id": me, "status_emoji": wire });
            // The ledger is NOT written here: queued is not delivered (a stale recipient list once
            // marked a friend "has it" for 30 days while no device had received anything). It is
            // written by `status_emoji_settle` when the outbox confirms the send.
            if let Ok(msg_id) = self.queue_control_id(&conv, content) {
                pending.insert(msg_id, (id.to_owned(), uid, now));
                sent += 1;
            }
        }
        self.save_status_emoji_pending(&pending);
        sent
    }

    /// The outbox finished with `item` (`sent` = the server accepted it). For a status-emoji share
    /// this is the only place the 30-day ledger is written, and only for a confirmed delivery to
    /// at least one of the friend's devices; a refusal forgets the attempt so the next share retries.
    pub(crate) fn status_emoji_settle(&self, item_id: &str, sent: bool) {
        let mut pending = self.status_emoji_pending();
        let Some((emoji, uid, _)) = pending.remove(item_id) else { return };
        let skipped = self.skipped_shares.lock().unwrap().remove(item_id);
        if sent && !skipped {
            let now = cl_net::api::now_ms();
            let ledger = ledger_record(self.status_emoji_ledger(), &emoji, &uid, now);
            self.save_status_emoji_ledger(&ledger);
        }
        self.save_status_emoji_pending(&pending);
    }

    /// A status-emoji share addresses only the friend's devices (desktop `sendFriendControl`).
    pub(crate) fn is_status_emoji_share(content_json: &str) -> bool {
        serde_json::from_str::<Value>(content_json).ok()
            .is_some_and(|v| v.get("type").and_then(Value::as_str) == Some("profile_update") && v.get("status_emoji").is_some())
    }

    /// Nobody of the friend's received it (no usable device / the server queued nothing): the item
    /// is done, but must not enter the ledger.
    pub(crate) fn status_emoji_skipped(&self, item_id: &str) {
        self.skipped_shares.lock().unwrap().insert(item_id.to_owned());
    }

    fn status_emoji_pending(&self) -> Pending {
        self.meta("emoji_share:pending").ok().flatten().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }
    fn save_status_emoji_pending(&self, p: &Pending) {
        let _ = self.with_store(|s| cl_store::repo::meta_set(s.conn(), "emoji_share:pending", &serde_json::to_string(p).unwrap_or_default()));
    }

    fn status_emoji_ledger(&self) -> Ledger {
        self.meta("emoji_share:ledger").ok().flatten().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }
    fn save_status_emoji_ledger(&self, l: &Ledger) {
        let _ = self.with_store(|s| cl_store::repo::meta_set(s.conn(), "emoji_share:ledger", &serde_json::to_string(l).unwrap_or_default()));
    }

    /// Desktop `takeStatusEmoji`: a `status_emoji` field on a `profile_update` from an accepted friend (never me, and naming
    /// its own user id) is verified (hash == id, PNG/WebP/GIF by magic bytes, size cap) and filed in the received cache.
    pub(crate) fn take_status_emoji(&self, sender: &str, c: &Value) -> bool {
        let Some(raw) = c.get("status_emoji").filter(|r| r.is_object()) else { return false };
        if self.user_id().as_deref() == Some(sender) { return false; }
        if c.get("user_id").and_then(Value::as_str).is_some_and(|u| u != sender) { return false; }
        if !self.friends().is_some_and(|f| f.accepted.iter().any(|p| p.user_id == sender)) { return false; }
        let mut raw = raw.clone();
        raw["name"] = "status".into();
        let Some(v) = validate_entry(&raw) else { return false };
        if !STATUS_EMOJI_MIMES.contains(&v.mime) { return false; }
        self.store_received_emoji(&v).is_ok()
    }

    /// Keep the received cache within 300 entries / 24 MB, least recently used out first.
    fn evict_received_emojis(&self) {
        let Ok(rows) = self.with_store(|s| own::recv_emojis_lru(s.conn())) else { return };
        let mut count = rows.len();
        let mut bytes: i64 = rows.iter().map(|r| r.size).sum();
        for r in rows {
            if count <= CACHE_MAX_ENTRIES && bytes <= CACHE_MAX_BYTES { break; }
            if self.with_store(|s| own::recv_emoji_delete(s.conn(), &r.id)).is_ok() {
                files::remove(self, SUB, &r.id);
                count -= 1;
                bytes -= r.size;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = &[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 1, 2, 3];

    fn entry(bytes: &[u8], name: &str) -> Value {
        json!({ "id": id_from_bytes(bytes), "name": name, "mime": "image/png", "animated": false, "bytes_b64": b64(bytes) })
    }

    #[test]
    fn validation_follows_the_contract() {
        let ok = validate_entry(&entry(PNG, "pepe")).unwrap();
        assert_eq!((ok.mime, ok.animated, ok.name.as_str()), ("image/png", false, "pepe"));
        // Hash must equal the id.
        let mut bad = entry(PNG, "pepe");
        bad["id"] = id_from_bytes(b"other").into();
        assert!(validate_entry(&bad).is_none());
        // Not an image by magic number (the declared mime is only a claim).
        assert!(validate_entry(&entry(b"GIF7 not really", "x_y")).is_none());
        // Bad name.
        assert!(validate_entry(&entry(PNG, "Has Space")).is_none());
        // Over 256 KB.
        let mut big = PNG.to_vec();
        big.resize(MAX_BYTES + 1, 0);
        assert!(validate_entry(&entry(&big, "big")).is_none());
        // Count cap and de-duplication.
        let many: Vec<Value> = (0..8u8).map(|i| { let mut b = PNG.to_vec(); b.push(i); entry(&b, "e_x") }).collect();
        assert_eq!(validate_payload(&Value::Array(many)).len(), MAX_PER_MESSAGE);
        assert_eq!(validate_payload(&json!([entry(PNG, "aa"), entry(PNG, "bb")])).len(), 1);
    }

    #[test]
    fn tokens_and_sources() {
        let id = id_from_bytes(PNG);
        let text = format!("gg <:pepe:{id}> <:pepe:{id}> <:srv:0b8f3c1e-1111-2222-3333-444455556666> <@u:u1:Al>");
        assert_eq!(tokens_in(&text), vec![("pepe".to_string(), id.clone())]);
        assert_eq!(token_source(&json!({"type":"reaction","emoji":"x"})), Some("x"));
        assert_eq!(token_source(&json!({"type":"edit","text":"t"})), Some("t"));
        assert_eq!(token_source(&json!({"type":"attachment","text":"t"})), None);
    }

    #[test]
    fn status_emoji_allow_list_is_png_webp_gif_only() {
        // A hash-correct PNG passes validation and the status allow-list; a hash-correct JPEG validates as an emoji but is refused for a status.
        let png = entry(PNG, "status");
        let v = validate_entry(&png).expect("png validates");
        assert!(STATUS_EMOJI_MIMES.contains(&v.mime));
        let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe0, 0, 16, b'J', b'F', b'I', b'F', 0];
        jpeg.extend_from_slice(&[1; 32]);
        let raw = json!({ "id": id_from_bytes(&jpeg), "name": "status", "mime": "image/jpeg", "animated": false, "bytes_b64": b64(&jpeg) });
        let vj = validate_entry(&raw).expect("jpeg validates as a message emoji");
        assert!(!STATUS_EMOJI_MIMES.contains(&vj.mime));
    }

    #[test]
    fn typed_shortcodes_resolve_to_tokens_outside_code() {
        let id = "p_0123456789abcdef0123456789abcdef".to_string();
        let lib = vec![("pepe".to_string(), id.clone())];
        assert_eq!(resolve_typed("gg :pepe: !", &lib), format!("gg <:pepe:{id}> !"));
        assert_eq!(resolve_typed(":PEPE:", &lib), format!("<:pepe:{id}>"));
        assert_eq!(resolve_typed("`:pepe:` and ```\n:pepe:\n```", &lib), "`:pepe:` and ```\n:pepe:\n```");
        assert_eq!(resolve_typed(":nope:pepe:", &lib), format!(":nope<:pepe:{id}>"));
        let tok = format!("<:pepe:{id}>");
        assert_eq!(resolve_typed(&tok, &lib), tok);
        // Standard conversion afterwards leaves the token alone.
        assert_eq!(crate::emoji::convert_all(&format!("<:heart:{id}> :heart:"), 0), format!("<:heart:{id}> ❤️"));
    }
}
