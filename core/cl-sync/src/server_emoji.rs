//! Custom SERVER emojis — desktop `hooks/useServerEmojis.ts` (the list), `utils/serverEmojiLoader.ts`
//! (image fetch), `components/composer/emojiSuggestions.ts` (autocomplete rows),
//! `utils/composerEmojiShortcodes.ts` (typed `:name:` → `<:name:ID>`), `components/emojiPickerTabs.ts`
//! and `personalEmojiSaveItem.tsx` ("Save to My Emojis").
//!
//! A server emoji is a row of `GET /servers/:sid/emojis` carrying its image's key material
//! (`attachment_id` + `key_b64` + `nonce_b64`); the id inside a message token `<:name:ID>` is the
//! row's `emoji_id` (a UUID — personal emojis are `p_…`). The image is an encrypted attachment:
//! its ciphertext comes from a presigned URL (`POST /attachments/emoji-downloads`, up to 100 per
//! request, or the per-attachment route on an older API), is cached on disk as CIPHERTEXT under
//! `<media_dir>/own/server_emojis/<attachment_id>.enc`, and is decrypted in memory each time —
//! the same split as avatars. The list is cached in the store so a cold start renders at once.
//!
//! A server emoji is only usable inside that server's channels: the composer offers only the
//! active channel's server, and outgoing text only resolves against it.
use cl_crypto::blob;
use cl_crypto::encoding::from_b64;
use cl_store::repo;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::emoji::{to_shortcode, to_shortcode_query};
use crate::engine::{Engine, EngineEvent};
use crate::own_sync::emojis::{is_emoji_id, repair_name, sniff_mime, LIBRARY_MAX};
use crate::own_sync::files;
use crate::Result;

const SUB: &str = "server_emojis";
/// Desktop `EMOJI_URL_BATCH` (the API's `MAX_EMOJI_BATCH`) and `EMOJI_PREFETCH_LIMIT`.
pub const URL_BATCH: usize = 100;
pub const PREFETCH_LIMIT: usize = 200;
/// A stored emoji is at most 256 KiB; anything much bigger is not one.
const MAX_CIPHERTEXT: usize = 2 * 1024 * 1024;
/// The slot name carried by `EngineEvent::OwnDataChanged` when a server's emoji list changed.
pub const CHANGED_SLOT: &str = "server_emojis";

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct ServerEmoji {
    pub emoji_id: String,
    pub server_id: String,
    pub name: String,
    pub attachment_id: String,
    pub key_b64: String,
    pub nonce_b64: String,
    pub animated: bool,
}

fn list_key(server_id: &str) -> String {
    format!("server_emojis_v1:{server_id}")
}

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).filter(|x| !x.is_empty()).map(str::to_owned)
}

/// Ids reach file names and URLs: UUID-ish only.
fn safe_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// A `GET /servers/:sid/emojis` body → emojis (rows without an id / attachment are dropped).
pub fn parse_list(v: &Value, server_id: &str) -> Vec<ServerEmoji> {
    let mut out: Vec<ServerEmoji> = Vec::new();
    for x in v.as_array().map(Vec::as_slice).unwrap_or(&[]) {
        let (Some(emoji_id), Some(attachment_id), Some(name)) = (s(x, "emoji_id"), s(x, "attachment_id"), s(x, "name")) else { continue };
        if !safe_id(&emoji_id) || !safe_id(&attachment_id) || out.iter().any(|e| e.emoji_id == emoji_id) { continue; }
        out.push(ServerEmoji {
            emoji_id, server_id: server_id.to_owned(), name, attachment_id,
            key_b64: s(x, "key_b64").unwrap_or_default(), nonce_b64: s(x, "nonce_b64").unwrap_or_default(),
            animated: x.get("animated").and_then(Value::as_bool).unwrap_or(false),
        });
    }
    out
}

/// What a custom-emoji token resolves to in this context (desktop `resolveEmojiGlyphState`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlyphState {
    Resolved,
    /// The server's list has not loaded yet: not yet known whether the token resolves.
    Loading,
    /// The list loaded and the token is not in it (deleted), or there is no server here (a DM).
    Unavailable,
}

pub fn glyph_state(list: Option<&[ServerEmoji]>, emoji_id: &str) -> GlyphState {
    match list {
        None => GlyphState::Loading,
        Some(l) if l.iter().any(|e| e.emoji_id == emoji_id) => GlyphState::Resolved,
        Some(_) => GlyphState::Unavailable,
    }
}

// ── autocomplete + typed shortcodes ─────────────────────────────────────────────────

/// One row of the `:` autocomplete.
#[derive(Debug, Clone, PartialEq)]
pub struct CustomRow {
    /// `personal` | `server`
    pub kind: &'static str,
    pub id: String,
    pub name: String,
}

/// Desktop `usableCustom`: My Emojis (with an image here) then this server's emojis — names
/// canonicalised, de-duplicated by id, a server emoji dropped when it has no key material or a
/// same-named My Emoji exists (My Emojis wins, the order the send path resolves in).
pub fn usable_custom(personal: &[(String, String)], server: &[ServerEmoji]) -> (Vec<CustomRow>, Vec<CustomRow>) {
    let mut seen: Vec<&str> = Vec::new();
    let mut mine = Vec::new();
    for (name, id) in personal {
        let n = to_shortcode(name);
        if n.is_empty() || seen.contains(&id.as_str()) { continue; }
        seen.push(id);
        mine.push(CustomRow { kind: "personal", id: id.clone(), name: n });
    }
    let shadow: Vec<String> = mine.iter().map(|r| r.name.clone()).collect();
    let mut srv = Vec::new();
    for e in server {
        let n = to_shortcode(&e.name);
        if n.is_empty() || seen.contains(&e.emoji_id.as_str()) || shadow.contains(&n) { continue; }
        if e.attachment_id.is_empty() || e.key_b64.is_empty() || e.nonce_b64.is_empty() { continue; }
        seen.push(&e.emoji_id);
        srv.push(CustomRow { kind: "server", id: e.emoji_id.clone(), name: n });
    }
    (mine, srv)
}

/// Desktop `searchEmojiWithCustom`, custom half: the rows whose name contains the query (in
/// shortcode form), exact name first, then prefix, then substring, then alphabetical; My Emojis
/// before this server's. At most `limit`.
pub fn search_custom(query: &str, personal: &[(String, String)], server: &[ServerEmoji], limit: usize) -> Vec<CustomRow> {
    let q = to_shortcode_query(query);
    let (mine, srv) = usable_custom(personal, server);
    let tier = |n: &str| if n == q { 0 } else if n.starts_with(&q) { 1 } else { 2 };
    let matching = |rows: Vec<CustomRow>| {
        let mut v: Vec<CustomRow> = rows.into_iter().filter(|r| r.name.contains(&q)).collect();
        v.sort_by(|a, b| tier(&a.name).cmp(&tier(&b.name)).then_with(|| a.name.cmp(&b.name)));
        v
    };
    let mut out = matching(mine);
    out.extend(matching(srv));
    out.truncate(limit);
    out
}

/// The (name, id) pairs typed shortcodes resolve against: My Emojis first (they override a
/// same-named server emoji), then the server's (desktop `buildShortcodeIndex`).
pub fn shortcode_sources(personal: &[(String, String)], server: &[ServerEmoji]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for (n, i) in personal {
        let c = to_shortcode(n);
        if !c.is_empty() && !out.iter().any(|(x, _)| to_shortcode(x) == c) { out.push((c, i.clone())); }
    }
    for e in server {
        let c = to_shortcode(&e.name);
        if !c.is_empty() && !out.iter().any(|(x, _)| to_shortcode(x) == c) { out.push((c, e.emoji_id.clone())); }
    }
    out
}

// ── the composer's emoji picks (desktop emojiTokenMapRef) ─────────────────────────────

fn emoji_picks() -> &'static std::sync::Mutex<std::collections::HashMap<String, Vec<(String, String)>>> {
    static P: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, Vec<(String, String)>>>> = std::sync::OnceLock::new();
    P.get_or_init(Default::default)
}

/// The composer inserted `:name:` for a PICKED custom emoji: at send that name resolves to exactly
/// this id, ahead of any same-named My Emoji / server emoji (a name clash can't swap the pick).
pub fn note_emoji_pick(conversation_id: &str, name: &str, emoji_id: &str) {
    let n = to_shortcode(name);
    if n.is_empty() || emoji_id.is_empty() { return; }
    let mut g = emoji_picks().lock().unwrap();
    let v = g.entry(conversation_id.to_owned()).or_default();
    v.retain(|(x, _)| *x != n);
    v.push((n, emoji_id.to_owned()));
}

pub fn peek_emoji_picks(conversation_id: &str) -> Vec<(String, String)> {
    emoji_picks().lock().unwrap().get(conversation_id).cloned().unwrap_or_default()
}

/// Picks belong to the message just sent (or edited).
pub fn clear_emoji_picks(conversation_id: &str) {
    emoji_picks().lock().unwrap().remove(conversation_id);
}

// ── "Save to My Emojis" ─────────────────────────────────────────────────────────────

/// Desktop `uniqueEmojiName`: the name, or `name_2`, `name_3`… when taken (names are repaired
/// into the library's rule first, so `party-parrot` saves as `party_parrot`).
pub fn unique_name(taken: &[String], name: &str) -> String {
    let base = repair_name(name);
    if !taken.contains(&base) { return base; }
    for n in 2..1000 {
        let suffix = format!("_{n}");
        let cut: String = base.chars().take(32 - suffix.len()).collect();
        let cand = format!("{cut}{suffix}");
        if !taken.contains(&cand) { return cand; }
    }
    base
}

#[derive(Debug, Clone, PartialEq)]
pub struct SaveOutcome {
    pub saved: bool,
    /// The emoji was already in My Emojis (nothing changed).
    pub already: bool,
    pub name: String,
    /// Desktop's toast text.
    pub message: String,
}

impl Engine {
    // ── the list ────────────────────────────────────────────────────────────────────

    /// The server's cached emoji list; `None` = never loaded on this device.
    pub fn server_emojis(&self, server_id: &str) -> Option<Vec<ServerEmoji>> {
        let raw = self.with_read(|st| repo::meta_get(st.conn(), &list_key(server_id))).ok().flatten()?;
        serde_json::from_str(&raw).ok()
    }

    /// `GET /servers/:sid/emojis`: cache it (the images of removed emojis are KEPT, see art_retention.rs), warm the rest in the
    /// background, and tell the UI (`OwnDataChanged("server_emojis")`) when the list changed.
    pub async fn refresh_server_emojis(&self, server_id: &str) -> Result<Vec<ServerEmoji>> {
        let v: Value = match self.api.request(cl_net::reqwest::Method::GET, &format!("/servers/{server_id}/emojis"), None::<&()>, true).await {
            Ok(v) => v,
            Err(e) => {
                // 403 = no longer a member: forget the list. A blip keeps what we show.
                if e.status() == Some(403) { let _ = self.with_store(|st| repo::meta_set(st.conn(), &list_key(server_id), "[]")); }
                return Err(e.into());
            }
        };
        let list = parse_list(&v, server_id);
        let old = self.server_emojis(server_id);
        // Permanent (art_retention.rs): remember the rows of BOTH the list being replaced and the new one, and never delete the image of
        // an emoji a list stopped naming: a message that used it must keep showing it.
        if let Some(o) = &old { self.archive_put("emoji", o); }
        self.archive_put("emoji", &list);
        if old.as_deref() != Some(list.as_slice()) {
            let json = serde_json::to_string(&list).unwrap_or_else(|_| "[]".into());
            let _ = self.with_store(|st| repo::meta_set(st.conn(), &list_key(server_id), &json));
            self.emit(EngineEvent::OwnDataChanged(CHANGED_SLOT.into()));
        }
        let e = self.arc();
        let sid = server_id.to_owned();
        let warm = list.clone();
        tokio::spawn(async move { e.prefetch_server_emojis(&sid, &warm).await });
        Ok(list)
    }

    /// Desktop `prefetchServerEmojis`: fetch the first 200 uncached images, 100 per request.
    pub(crate) async fn prefetch_server_emojis(&self, server_id: &str, list: &[ServerEmoji]) {
        let missing: Vec<&ServerEmoji> = list.iter().filter(|e| !files::has_file(self, SUB, &e.attachment_id)).take(PREFETCH_LIMIT).collect();
        for chunk in missing.chunks(URL_BATCH) {
            let ids: Vec<&str> = chunk.iter().map(|e| e.attachment_id.as_str()).collect();
            let Some(urls) = self.emoji_download_urls(server_id, &ids).await else { continue };
            for e in chunk {
                if let Some(url) = urls.iter().find(|(a, _)| *a == e.attachment_id).map(|(_, u)| u.clone()) {
                    let _ = self.fetch_emoji_ciphertext(e, &url).await;
                }
            }
        }
    }

    /// `POST /attachments/emoji-downloads` → (attachment id, presigned URL). Omitted = not this
    /// server's live emoji. `None` when the call failed.
    pub(crate) async fn emoji_download_urls(&self, server_id: &str, attachment_ids: &[&str]) -> Option<Vec<(String, String)>> {
        let body = json!({ "server_id": server_id, "attachment_ids": attachment_ids });
        match self.api.request::<Value>(cl_net::reqwest::Method::POST, "/attachments/emoji-downloads", Some(&body), true).await {
            Ok(v) => Some(v.get("urls").and_then(Value::as_array).map(|a| {
                a.iter().filter_map(|u| Some((s(u, "attachment_id")?, s(u, "download_url")?))).collect()
            }).unwrap_or_default()),
            Err(e) if matches!(e.status(), Some(404 | 405)) => {
                // An API that predates the batch route: one download-URL request per emoji.
                let mut out = Vec::new();
                for id in attachment_ids {
                    if let Ok(u) = self.api.attachment_download_url(id).await { out.push(((*id).to_owned(), u)); }
                }
                Some(out)
            }
            Err(_) => None,
        }
    }

    async fn fetch_emoji_ciphertext(&self, e: &ServerEmoji, url: &str) -> Option<Vec<u8>> {
        let ct = self.get_capped_image_blob(&e.attachment_id, url, MAX_CIPHERTEXT).await?;
        let plain = decrypt_emoji(e, &ct)?;
        // Cache only what decrypts to a real image (a bad object is never kept).
        let _ = files::write_sealed(self, SUB, &e.attachment_id, &ct);
        self.note_image_written(ct.len());
        Some(plain)
    }

    /// One server emoji's decrypted image + MIME type. `network = false` answers from the disk
    /// cache only. `None`: not in this server's list, or it cannot be loaded (yet).
    pub async fn server_emoji_image(&self, server_id: &str, emoji_id: &str, network: bool) -> Option<(Vec<u8>, String)> {
        let live = self.server_emojis(server_id).and_then(|l| l.into_iter().find(|e| e.emoji_id == emoji_id));
        let e = match live {
            Some(e) => e,
            None => match self.archived("emoji", emoji_id) {
                Some(r) => r.as_emoji(),
                None if network => self.remote_resolve_by_id("emoji", server_id, emoji_id).await?.as_emoji(),
                None => return None,
            },
        };
        self.server_image_of(&e, network).await
    }

    /// The image of an emoji id with no server context (a DM, a quote, search): the archive only. `None` = never seen on this phone.
    pub async fn server_emoji_image_any(&self, emoji_id: &str, network: bool) -> Option<(Vec<u8>, String)> {
        let e = self.archived("emoji", emoji_id)?.as_emoji();
        self.server_image_of(&e, network).await
    }

    /// What a custom-emoji token is: live list or archive => `resolved`; list unknown and never archived => `loading`; else `unavailable`.
    pub fn server_emoji_state(&self, server_id: Option<&str>, emoji_id: &str) -> &'static str {
        let list = server_id.and_then(|s| self.server_emojis(s));
        let in_list = list.as_ref().is_some_and(|l| l.iter().any(|e| e.emoji_id == emoji_id));
        let archived = self.archived("emoji", emoji_id).is_some();
        // Not in the list, never archived: the server may still resolve it by id (retired emojis), so keep `loading` until it answers.
        let pending = !in_list && !archived && server_id.is_some_and(|s| self.resolve_ask("emoji", s, emoji_id) == crate::art_resolve::Ask::Pending);
        match server_id {
            None if !archived => "unavailable",
            _ => crate::art_retention::resolve_state_with(list.is_some(), in_list, archived, pending),
        }
    }

    /// The image behind one list row (an emoji, or a sticker presented as one: same encrypted attachment, same cache).
    pub(crate) async fn server_image_of(&self, e: &ServerEmoji, network: bool) -> Option<(Vec<u8>, String)> {
        let server_id = e.server_id.as_str();
        if e.key_b64.is_empty() || e.nonce_b64.is_empty() { return None; }
        if let Ok(ct) = files::read_sealed(self, SUB, &e.attachment_id) {
            if let Some(plain) = decrypt_emoji(e, &ct) {
                let mime = sniff_mime(&plain)?;
                self.note_image_used(&e.attachment_id);
                return Some((plain, mime.to_owned()));
            }
            files::remove(self, SUB, &e.attachment_id); // a bad cache entry: refetch once
        }
        if !network { return None; }
        let lock = {
            let mut locks = self.media_locks.lock().unwrap();
            locks.entry(format!("server_emoji:{}", e.attachment_id)).or_default().clone()
        };
        let _held = lock.lock().await;
        // A concurrent call (or the prefetch) may have filled it while we waited.
        if let Ok(ct) = files::read_sealed(self, SUB, &e.attachment_id) {
            if let Some(plain) = decrypt_emoji(e, &ct) { let mime = sniff_mime(&plain)?; return Some((plain, mime.to_owned())); }
        }
        let urls = self.emoji_download_urls(server_id, &[e.attachment_id.as_str()]).await?;
        let url = urls.into_iter().find(|(a, _)| *a == e.attachment_id)?.1;
        let plain = self.fetch_emoji_ciphertext(e, &url).await?;
        let mime = sniff_mime(&plain)?;
        Some((plain, mime.to_owned()))
    }

    // ── composer ────────────────────────────────────────────────────────────────────

    /// The server emojis the composer may use in this conversation (a channel's server only).
    pub(crate) fn server_emojis_for(&self, conversation_id: &str) -> Vec<ServerEmoji> {
        self.server_of_channel(conversation_id).and_then(|sid| self.server_emojis(&sid)).unwrap_or_default()
    }

    /// The display → wire crossing for outgoing text in a conversation: typed `:name:` of My
    /// Emojis, then of this channel's server emojis, become tokens; then standard shortcodes
    /// become glyphs (tokens are never touched).
    pub fn outgoing_text_in(&self, conversation_id: &str, text: &str) -> String {
        let mut sources = peek_emoji_picks(conversation_id);
        sources.extend(shortcode_sources(&self.personal_shortcodes(), &self.server_emojis_for(conversation_id)));
        let resolved = crate::personal_emoji::resolve_typed(text, &sources);
        crate::emoji::convert_all(&resolved, self.emoji_skin())
    }

    /// Add a custom emoji to a server (desktop `useServerEmojis.create`): encrypt the image, upload
    /// it under `server_emojis/<sid>/`, then `POST /servers/:sid/emojis` with its key. Needs
    /// MANAGE_EMOJIS (the server decides). Used by the dev CLI to give the live checks a server emoji.
    pub async fn create_server_emoji(&self, server_id: &str, name: &str, bytes: &[u8], mime: &str) -> crate::Result<serde_json::Value> {
        use cl_crypto::blob;
        self.explicit_asset_gate(bytes, name, "emoji").await?;
        let key = blob::generate_file_key();
        let (ct, iv) = blob::encrypt_blob(key.as_ref(), bytes).map_err(|e| crate::SyncError::Crypto(e.to_string()))?;
        let init = self.api.initiate_server_emoji(ct.len() as u64, mime, server_id).await?;
        self.api.put_blob(&init.upload_url, mime, ct, |_| {}).await?;
        let body = serde_json::json!({ "name": name, "attachment_id": init.attachment_id,
            "key_b64": cl_crypto::encoding::b64(key.as_ref()), "nonce_b64": cl_crypto::encoding::b64(&iv) });
        let created = self.api_raw(cl_net::reqwest::Method::POST, &format!("/servers/{server_id}/emojis"), Some(&body)).await?;
        let _ = self.refresh_server_emojis(server_id).await;
        Ok(created)
    }

    // ── Save to My Emojis ───────────────────────────────────────────────────────────

    /// Desktop `saveBytesToMyEmojis`: save a received personal emoji (`p_…`, from the received
    /// cache) or a server emoji (of `server_id`) to My Emojis, naming it `name` (or `name_2`…).
    pub async fn save_to_my_emojis(&self, emoji_id: &str, server_id: Option<&str>, name: &str) -> SaveOutcome {
        let fail = |message: &str| SaveOutcome { saved: false, already: false, name: name.to_owned(), message: message.to_owned() };
        let bytes = if is_emoji_id(emoji_id) {
            self.personal_emoji_image(emoji_id).map(|(b, _)| b)
        } else if let Some(sid) = server_id {
            self.server_emoji_image(sid, emoji_id, true).await.map(|(b, _)| b)
        } else { self.server_emoji_image_any(emoji_id, true).await.map(|(b, _)| b) };
        let Some(bytes) = bytes else { return fail("That emoji is not available to save.") };
        let id = crate::own_sync::emojis::id_from_bytes(&bytes);
        let mine = self.my_emojis();
        if mine.iter().any(|m| m.id == id) {
            let n = mine.iter().find(|m| m.id == id).map(|m| m.name.clone()).unwrap_or_default();
            return SaveOutcome { saved: false, already: true, name: n, message: "That emoji is already in My Emojis.".into() };
        }
        let taken: Vec<String> = mine.iter().map(|m| m.name.clone()).collect();
        if mine.len() >= LIBRARY_MAX {
            return fail(&format!("My Emojis is full ({LIBRARY_MAX} max). Remove one in Settings > Activity & Style first."));
        }
        let chosen = unique_name(&taken, name);
        match self.add_my_emoji(&chosen, &bytes) {
            Ok(m) => SaveOutcome { saved: true, already: false, message: format!("Saved :{}: to My Emojis.", m.name), name: m.name },
            Err(crate::SyncError::State(m)) if m.contains("too large") => fail("That emoji is too large to save."),
            Err(crate::SyncError::State(m)) if m.contains("not signed in") => fail("Sign in to save emojis."),
            Err(_) => fail("That emoji could not be saved."),
        }
    }
}

fn decrypt_emoji(e: &ServerEmoji, ct: &[u8]) -> Option<Vec<u8>> {
    let (k, iv) = (from_b64(&e.key_b64).ok()?, from_b64(&e.nonce_b64).ok()?);
    let plain = blob::decrypt_blob(&k, &iv, ct).ok()?.to_vec();
    sniff_mime(&plain)?;
    Some(plain)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn em(id: &str, name: &str) -> ServerEmoji {
        ServerEmoji { emoji_id: id.into(), server_id: "s".into(), name: name.into(), attachment_id: format!("a-{id}"), key_b64: "k".into(), nonce_b64: "n".into(), animated: false }
    }
    const P1: &str = "p_0123456789abcdef0123456789abcdef";
    const P2: &str = "p_fedcba9876543210fedcba9876543210";

    #[test]
    fn list_parsing_drops_bad_rows() {
        let v = json!([
            {"emoji_id": "e1", "attachment_id": "a1", "name": "party", "key_b64": "k", "nonce_b64": "n", "animated": true, "created_by": null},
            {"emoji_id": "e1", "attachment_id": "a1", "name": "dup", "key_b64": "k", "nonce_b64": "n"},
            {"emoji_id": "../x", "attachment_id": "a2", "name": "evil"},
            {"emoji_id": "e3", "name": "no_attachment"},
            {"emoji_id": "e4", "attachment_id": "a4", "name": "bare"},
        ]);
        let l = parse_list(&v, "srv");
        assert_eq!(l.iter().map(|e| e.emoji_id.as_str()).collect::<Vec<_>>(), vec!["e1", "e4"]);
        assert!(l[0].animated && l[0].server_id == "srv");
        assert!(!l[1].animated && l[1].key_b64.is_empty());
    }

    #[test]
    fn glyph_state_never_flashes_unavailable_while_loading() {
        let l = vec![em("e1", "a")];
        assert_eq!(glyph_state(None, "e1"), GlyphState::Loading);
        assert_eq!(glyph_state(Some(&l), "e1"), GlyphState::Resolved);
        assert_eq!(glyph_state(Some(&l), "gone"), GlyphState::Unavailable);
        assert_eq!(glyph_state(Some(&[]), "e1"), GlyphState::Unavailable);
    }

    #[test]
    fn autocomplete_orders_and_filters_like_desktop() {
        let personal = vec![("party".to_string(), P1.to_string()), ("my_party_hat".to_string(), P2.to_string())];
        let server = vec![em("e1", "party"), em("e2", "partyparrot"), em("e3", "Super Party"), ServerEmoji { key_b64: String::new(), ..em("e4", "party_nokey") }, em("e5", "other")];
        let rows = search_custom("party", &personal, &server, 8);
        let got: Vec<(&str, &str)> = rows.iter().map(|r| (r.kind, r.name.as_str())).collect();
        // My Emojis first (exact, then substring), then this server's; the server's `party` is
        // shadowed by My Emojis' `party`; a row without key material is never offered.
        assert_eq!(got, vec![("personal", "party"), ("personal", "my_party_hat"), ("server", "partyparrot"), ("server", "super_party")]);
        // The query is compared in shortcode form: spaces and dashes are underscores.
        assert_eq!(search_custom("super-par", &personal, &server, 8)[0].name, "super_party");
        assert_eq!(search_custom("super par", &personal, &server, 8)[0].name, "super_party");
        assert_eq!(search_custom("party", &personal, &server, 2).len(), 2);
        assert!(search_custom("zzz", &personal, &server, 8).is_empty());
        // De-duplicated by id: the same emoji twice (a create racing the refetch) is one row.
        let dup = vec![em("e1", "wave"), em("e1", "wave")];
        assert_eq!(search_custom("wave", &[], &dup, 8).len(), 1);
        // Exact beats prefix beats substring, then alphabetical.
        let s2 = vec![em("a", "xcat"), em("b", "cats"), em("c", "cat"), em("d", "bcat")];
        assert_eq!(search_custom("cat", &[], &s2, 8).iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), vec!["cat", "cats", "bcat", "xcat"]);
    }

    #[test]
    fn typed_shortcodes_prefer_my_emojis_then_the_server_then_native() {
        let personal = vec![("party".to_string(), P1.to_string())];
        let server = vec![em("e1", "party"), em("e2", "Wave Hi")];
        let src = shortcode_sources(&personal, &server);
        let out = crate::personal_emoji::resolve_typed("a :party: b :wave_hi: c :wave-hi: d :heart:", &src);
        assert_eq!(out, format!("a <:party:{P1}> b <:wave_hi:e2> c <:wave_hi:e2> d :heart:"));
        // Native shortcodes still convert after, tokens stay.
        assert_eq!(crate::emoji::convert_all(&out, 0), format!("a <:party:{P1}> b <:wave_hi:e2> c <:wave_hi:e2> d ❤️"));
        // Not usable here: no server emojis outside a server channel.
        assert_eq!(crate::personal_emoji::resolve_typed(":wave_hi:", &shortcode_sources(&[], &[])), ":wave_hi:");
    }

    #[test]
    fn save_names_are_unique_and_repaired() {
        let taken = vec!["party".to_string(), "party_2".to_string()];
        assert_eq!(unique_name(&taken, "party"), "party_3");
        assert_eq!(unique_name(&taken, "fresh"), "fresh");
        assert_eq!(unique_name(&[], "party-parrot"), "party_parrot");
        assert_eq!(unique_name(&[], "a"), "a_emoji");
        let long = "x".repeat(32);
        assert_eq!(unique_name(&[long.clone()], &long).len(), 32);
        assert!(unique_name(&[long.clone()], &long).ends_with("_2"));
    }

    #[test]
    fn a_pick_beats_a_same_named_emoji() {
        let personal = vec![("party".to_string(), "p_mine".to_string())];
        let mut sources = Vec::new();
        note_emoji_pick("conv-pick", "party", "srv-id-1");
        sources.extend(peek_emoji_picks("conv-pick"));
        sources.extend(shortcode_sources(&personal, &[]));
        assert_eq!(crate::personal_emoji::resolve_typed("hi :party:", &sources), "hi <:party:srv-id-1>");
        clear_emoji_picks("conv-pick");
        assert!(peek_emoji_picks("conv-pick").is_empty());
    }
}
