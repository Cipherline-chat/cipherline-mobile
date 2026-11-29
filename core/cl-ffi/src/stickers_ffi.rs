//! FFI for stickers (docs/specs/stickers-mobile.md): the picker, sending, My stickers, saving, and managing a server's stickers.
//! The logic is `cl_sync::stickers` and `cl_sync::own_sync::stickers`; a separate file so it merges cleanly with the other chat lanes.
use cl_sync::stickers as st;

use super::{join, ClEngine, ClError, ImageBytesFfi};

/// A message's sticker (what `sticker_from_content` finds). `source`: `server` | `personal`.
#[derive(uniffi::Record)]
pub struct StickerFfi {
    pub source: String,
    pub id: String,
    pub name: String,
    pub server_id: Option<String>,
    pub animated: bool,
}

/// One tile of the picker. `kind`: `personal` | `server`.
#[derive(uniffi::Record)]
pub struct StickerTileFfi {
    pub kind: String,
    pub id: String,
    pub name: String,
    pub server_id: Option<String>,
    pub animated: bool,
    /// "name" or "name — description": the accessible label.
    pub hint: String,
}

/// A picker section: `recent` | `mine` | `server:<id>`.
#[derive(uniffi::Record)]
pub struct StickerSectionFfi {
    pub id: String,
    pub title: String,
    pub tiles: Vec<StickerTileFfi>,
    /// What an empty section says; None when it has tiles.
    pub empty: Option<String>,
}

/// One of a server's stickers, for the management list.
#[derive(uniffi::Record)]
pub struct ServerStickerFfi {
    pub sticker_id: String,
    pub name: String,
    pub description: Option<String>,
    pub tags: Vec<String>,
    pub animated: bool,
}

#[derive(uniffi::Record)]
pub struct MyStickerFfi {
    pub id: String,
    pub name: String,
    pub mime: String,
    pub animated: bool,
    pub size: i64,
}

#[derive(uniffi::Record)]
pub struct StickerSaveFfi {
    pub saved: bool,
    /// Desktop's toast text.
    pub message: String,
}

/// The management page's storage line: "3 of 250 stickers · 1.2 MB / 25 MB server storage".
#[derive(uniffi::Record)]
pub struct StickerQuotaFfi {
    pub line: String,
    /// No storage left at all: pre-block the Upload button (the server enforces).
    pub full: bool,
    pub full_message: String,
}

#[derive(uniffi::Record)]
pub struct StickerTagsFfi {
    pub tags: Vec<String>,
    /// Entries that are not valid tags (reported, never silently dropped).
    pub bad: Vec<String>,
}

/// The sticker a message's content carries, or None. Cheap for the 99.9% of rows that are not stickers.
#[uniffi::export]
pub fn sticker_from_content(content_json: String) -> Option<StickerFfi> {
    st::ref_of_json(&content_json).map(|r| StickerFfi { source: r.source, id: r.id, name: r.name, server_id: r.server_id, animated: r.animated.unwrap_or(false) })
}

/// The line a reply quote / list / notification shows for a sticker message ("Sticker: wave"), or None.
#[uniffi::export]
pub fn sticker_preview_line(content_json: String) -> Option<String> { st::preview_text(&content_json) }

/// "wave, hi" -> tags; invalid ones come back in `bad`.
#[uniffi::export]
pub fn sticker_parse_tags(raw: String) -> StickerTagsFfi {
    let (tags, bad) = st::parse_tags(&raw);
    StickerTagsFfi { tags, bad }
}

/// Is `name` a valid sticker name (`[a-z0-9_]{2,32}`)?
#[uniffi::export]
pub fn sticker_name_ok(name: String) -> bool { st::is_name(&name) }

/// Limits the UI shows: (my library max, server max, description max, tags max).
#[uniffi::export]
pub fn sticker_limits() -> Vec<u32> {
    vec![cl_sync::own_sync::stickers::LIBRARY_MAX as u32, st::SERVER_MAX as u32, st::DESCRIPTION_MAX as u32, st::TAGS_MAX as u32]
}

fn tile(t: st::Tile) -> StickerTileFfi {
    StickerTileFfi { kind: t.kind.into(), id: t.id, name: t.name, server_id: t.server_id, animated: t.animated, hint: t.hint }
}

fn my(m: cl_sync::own_sync::stickers::MySticker) -> MyStickerFfi {
    MyStickerFfi { id: m.id, name: m.name, mime: m.mime, animated: m.animated, size: m.size }
}

#[uniffi::export(async_runtime = "tokio")]
impl ClEngine {
    /// False for ten minutes after a server answered "no such route" to a sticker call: show the quiet
    /// "server stickers aren't available yet" line (My stickers still works: it is on this phone).
    pub fn stickers_available(&self) -> bool { self.engine.stickers_available() }

    pub fn sticker_unavailable_message(&self) -> String { st::UNAVAILABLE_MESSAGE.into() }

    /// The picker's sections for a query (Recent, this server, My stickers, other servers), from what is cached.
    pub fn sticker_sections(&self, query: String, server_id: Option<String>) -> Vec<StickerSectionFfi> {
        self.engine.sticker_sections(&query, server_id.as_deref()).into_iter()
            .map(|s| StickerSectionFfi { id: s.id, title: s.title, tiles: s.tiles.into_iter().map(tile).collect(), empty: s.empty }).collect()
    }

    /// Has this device loaded the server's list at least once (the empty line must not flash while it loads)?
    pub fn server_stickers_loaded(&self, server_id: String) -> bool { self.engine.server_stickers(&server_id).is_some() }

    /// `GET /stickers`: every server's stickers in one read. A server without the routes is Ok (nothing to show).
    /// Changes arrive as `OwnDataChanged { slot: "server_stickers" }`.
    pub async fn refresh_all_stickers(&self) -> Result<(), ClError> {
        let e = self.engine.clone();
        self.rt.spawn(async move { e.refresh_all_stickers().await }).await.map_err(join)??;
        Ok(())
    }

    pub async fn refresh_server_stickers(&self, server_id: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        self.rt.spawn(async move { e.refresh_server_stickers(&server_id).await }).await.map_err(join)??;
        Ok(())
    }

    /// Load a server's sticker list with desktop's back-off (2s, 8s, 20s, 60s, 120s), one task per server; returns at once. The list
    /// arrives as `OwnDataChanged`. Call it whenever a sticker meets an unknown list.
    pub fn ensure_server_stickers(&self, server_id: String) {
        let e = self.engine.clone();
        self.rt.spawn(async move { e.ensure_server_stickers(&server_id).await });
    }

    /// A server's cached stickers (the management list).
    pub fn server_stickers(&self, server_id: String) -> Vec<ServerStickerFfi> {
        self.engine.server_stickers(&server_id).unwrap_or_default().into_iter()
            .map(|x| ServerStickerFfi { sticker_id: x.sticker_id, name: x.name, description: x.description, tags: x.tags, animated: x.animated }).collect()
    }

    /// What a sticker is on this device: `resolved` | `loading` | `unavailable`. A personal one is `resolved` when its image is here.
    pub fn sticker_state(&self, source: String, id: String, server_id: Option<String>) -> String {
        if source == "server" {
            return match server_id {
                Some(s) => self.engine.server_sticker_state(&s, &id),
                None => if cl_sync::art_retention::resolve_state(true, false, self.engine.sticker_archived(&id)) == "resolved" { "resolved" } else { "unavailable" },
            }.to_owned();
        }
        if self.engine.personal_sticker_image(&id).is_some() { "resolved" } else { "unavailable" }.to_owned()
    }

    /// A sticker's decrypted image (a server one is fetched and cached on first use); None = not here / can't be loaded now.
    pub async fn sticker_image(&self, source: String, id: String, server_id: Option<String>) -> Option<ImageBytesFfi> {
        let e = self.engine.clone();
        self.rt.spawn(async move {
            if source == "server" {
                match server_id.as_deref() { Some(s) => e.server_sticker_image(s, &id, true).await, None => e.server_sticker_image_any(&id, true).await }
            } else { e.personal_sticker_image(&id) }
        }).await.ok().flatten().map(|(bytes, mime)| ImageBytesFfi { bytes, mime })
    }

    /// Send a sticker (optionally as a reply). Needs the sticker's image on this device for a personal one, or fetches a server one.
    pub async fn send_sticker(&self, conversation_id: String, source: String, id: String, server_id: Option<String>, name: String, reply_to_id: Option<String>) -> Result<String, ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.send_sticker(&conversation_id, &source, &id, server_id.as_deref(), &name, reply_to_id.as_deref()).await }).await.map_err(join)??)
    }

    /// "Add to My stickers" for a received sticker (a personal one from the cache, or a server one).
    pub async fn save_to_my_stickers(&self, source: String, id: String, server_id: Option<String>, name: String) -> StickerSaveFfi {
        let e = self.engine.clone();
        let (saved, message) = self.rt.spawn(async move { e.save_to_my_stickers(&source, &id, server_id.as_deref(), &name).await }).await
            .unwrap_or((false, "That sticker could not be saved.".into()));
        StickerSaveFfi { saved, message }
    }

    pub fn is_my_sticker(&self, id: String) -> bool { self.engine.my_stickers().iter().any(|m| m.id == id) }

    // ── My stickers ──

    pub fn my_stickers(&self) -> Vec<MyStickerFfi> { self.engine.my_stickers().into_iter().map(my).collect() }

    /// Add a sticker from finished image bytes (PNG/JPEG/WebP/GIF, at most 512 KB; the UI shrinks it to fit 320 px first).
    pub fn add_my_sticker(&self, name: String, bytes: Vec<u8>) -> Result<MyStickerFfi, ClError> {
        let _g = self.rt.enter();
        Ok(my(self.engine.add_my_sticker(&name, &bytes)?))
    }

    pub fn rename_my_sticker(&self, id: String, name: String) -> Result<(), ClError> {
        let _g = self.rt.enter();
        Ok(self.engine.rename_my_sticker(&id, &name)?)
    }

    pub fn move_my_sticker(&self, id: String, to_index: u32) -> Result<(), ClError> {
        let _g = self.rt.enter();
        Ok(self.engine.move_my_sticker(&id, to_index)?)
    }

    pub fn remove_my_sticker(&self, id: String) -> Result<(), ClError> {
        let _g = self.rt.enter();
        Ok(self.engine.remove_my_sticker(&id)?)
    }

    // ── a server's stickers (Server settings > Stickers; the server enforces MANAGE_EMOJIS) ──

    pub async fn sticker_upload(&self, server_id: String, name: String, description: String, tags: Vec<String>, bytes: Vec<u8>) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.sticker_upload(&server_id, &name, &description, &tags, bytes).await }).await.map_err(join)??)
    }

    pub async fn sticker_update(&self, server_id: String, sticker_id: String, name: String, description: String, tags: Vec<String>) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.sticker_update(&server_id, &sticker_id, Some(&name), Some(&description), Some(&tags)).await }).await.map_err(join)??)
    }

    pub async fn sticker_delete(&self, server_id: String, sticker_id: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.sticker_delete(&server_id, &sticker_id).await }).await.map_err(join)??)
    }

    /// `GET /servers/:sid/storage` for the stickers page (display only; the API enforces). None when it could not be read.
    pub async fn sticker_quota(&self, server_id: String) -> Option<StickerQuotaFfi> {
        let e = self.engine.clone();
        let count = e.server_stickers(&server_id).map(|l| l.len()).unwrap_or(0);
        let q = self.rt.spawn(async move { e.server_storage(&server_id).await }).await.ok()??;
        let fmt = cl_sync::server_mod::format_bytes;
        Some(StickerQuotaFfi {
            line: format!("{count} of {} sticker{} — count toward server storage · {} / {}", st::SERVER_MAX, if count == 1 { "" } else { "s" }, fmt(q.used_bytes), fmt(q.limit_bytes)),
            full: q.full(),
            full_message: "This sticker doesn't fit in the server's storage. Remove some stickers, emojis or server saves to make room.".into(),
        })
    }
}
