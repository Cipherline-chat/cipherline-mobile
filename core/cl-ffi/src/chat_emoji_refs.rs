//! FFI for server custom emojis, `#channel` references and Save to My Emojis
//! (docs/handoff/chat-emoji-refs.md). A separate file so it merges cleanly with the other chat lanes.
use cl_sync::channel_refs::{self, RichSegment};
use cl_sync::emoji::to_shortcode;
use cl_sync::server_emoji;

use super::{join, ClEngine, ClError, EmojiCategoryFfi, EmojiFfi, EmojiSuggestionFfi, ImageBytesFfi};

/// A server's custom emoji (image on request: `server_emoji_image`).
#[derive(uniffi::Record)]
pub struct ServerEmojiFfi {
    pub emoji_id: String,
    pub name: String,
    pub animated: bool,
}

/// A run of message text with `#channel` links resolved for this reader (desktop `ChannelRefPill`).
#[derive(uniffi::Enum)]
pub enum ChatSegmentFfi {
    Text { text: String },
    UserMention { user_id: Option<String>, label: String, me: bool },
    RoleMention { role_id: String, label: String },
    /// `<:name:id>`: `p_…` is a personal emoji, anything else a server emoji of the message's server.
    Emoji { name: String, id: String },
    /// `channel_id` is set only when the link is tappable (a channel this reader can see).
    /// `kind`: `text` | `call` | `neutral` (unavailable / not loaded: inert).
    ChannelRef { channel_id: Option<String>, label: String, title: String, kind: String },
}

/// One row of the composer's `#` list.
#[derive(uniffi::Record)]
pub struct ChannelCandidateFfi {
    pub channel_id: String,
    pub name: String,
    /// `text` | `voice` | `huddle`
    pub kind: String,
    pub category: Option<String>,
    pub topic: Option<String>,
    pub icon_emoji: Option<String>,
}

/// The open `#query` at the end of the draft.
#[derive(uniffi::Record)]
pub struct ChannelQueryFfi {
    /// Where the `#` is, in UTF-16 units.
    pub start: u32,
    pub query: String,
}

#[derive(uniffi::Record)]
pub struct SaveEmojiResultFfi {
    pub saved: bool,
    pub already: bool,
    pub name: String,
    /// Desktop's toast text.
    pub message: String,
}

/// Desktop's jumbo tier for a message's raw text: 3, 2, 1.5, or 1 (not emoji-only). Counts native
/// emoji AND custom tokens (`<:name:id>`) together. The caller skips long messages.
#[uniffi::export]
pub fn emoji_jumbo_scale(raw: String) -> f32 {
    cl_sync::text::jumbo_scale(&raw)
}

#[uniffi::export(async_runtime = "tokio")]
impl ClEngine {
    // ── server emojis ──

    /// The server's cached custom emojis (empty until the list loads: see `server_emojis_loaded`).
    pub fn server_emojis(&self, server_id: String) -> Vec<ServerEmojiFfi> {
        self.engine.server_emojis(&server_id).unwrap_or_default().into_iter()
            .map(|e| ServerEmojiFfi { emoji_id: e.emoji_id, name: e.name, animated: e.animated }).collect()
    }

    pub fn server_emojis_loaded(&self, server_id: String) -> bool {
        self.engine.server_emojis(&server_id).is_some()
    }

    /// Fetch the server's emoji list (cached; images are warmed in the background). Changes arrive
    /// as `OwnDataChanged { slot: "server_emojis" }`.
    pub async fn refresh_server_emojis(&self, server_id: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        self.rt.spawn(async move { e.refresh_server_emojis(&server_id).await }).await.map_err(join)??;
        Ok(())
    }

    /// A server emoji's decrypted image (fetched and cached on first use). Resolves by id: the server's live list, then every emoji
    /// ever seen on this phone (so a removed one still shows); `server_id` None (a DM, a quote) uses the archive alone. None = not
    /// resolvable right now: the caller retries (`emoji_retry_delay_ms`), it is never "deleted".
    pub async fn server_emoji_image(&self, server_id: Option<String>, emoji_id: String) -> Option<ImageBytesFfi> {
        let e = self.engine.clone();
        self.rt.spawn(async move {
            match server_id { Some(s) => e.server_emoji_image(&s, &emoji_id, true).await, None => e.server_emoji_image_any(&emoji_id, true).await }
        }).await.ok().flatten().map(|(bytes, mime)| ImageBytesFfi { bytes, mime })
    }

    /// What a server-emoji token is in this context: `resolved` | `loading` (the list has not loaded yet: draw a pulse, never the
    /// unavailable glyph) | `unavailable` (never seen on this phone and not in the loaded list, or no server here and never seen).
    /// An emoji the server removed after this phone saw it stays `resolved`.
    pub fn server_emoji_state(&self, server_id: Option<String>, emoji_id: String) -> String {
        self.engine.server_emoji_state(server_id.as_deref(), &emoji_id).to_owned()
    }

    /// Load a server's emoji list with desktop's back-off (2s, 8s, 20s, 60s, 120s), one task per server; returns at once. The list
    /// arrives as `OwnDataChanged { slot: "server_emojis" }`. Call it whenever a token meets an unknown list.
    pub fn ensure_server_emojis(&self, server_id: String) {
        let e = self.engine.clone();
        self.rt.spawn(async move { e.ensure_server_emojis(&server_id).await });
    }

    /// Back-off before retry `attempt` (0-based) of an image or list that failed to load; stays at 120 000 ms. Both phones use this one schedule.
    pub fn emoji_retry_delay_ms(&self, attempt: u32) -> u64 { cl_sync::art_retention::retry_delay_ms(attempt) }

    /// The picker: Frequently Used, then (in a server channel) "Server emojis", then My Emojis and
    /// the standard categories. A server entry has an empty `native`, its emoji id as `id`.
    pub fn emoji_categories_for(&self, server_id: Option<String>) -> Vec<EmojiCategoryFfi> {
        let mut out = self.emoji_categories();
        if let Some(sid) = server_id {
            let emojis: Vec<EmojiFfi> = self.engine.server_emojis(&sid).unwrap_or_default().into_iter()
                .filter(|e| !e.key_b64.is_empty() && !e.nonce_b64.is_empty())
                .map(|e| EmojiFfi { id: e.emoji_id, native: String::new(), name: e.name }).collect();
            let at = out.iter().position(|c| c.id == "mine").unwrap_or(0);
            out.insert(at, EmojiCategoryFfi { id: "server".into(), label: "Server emojis".into(), emojis });
        }
        out
    }

    /// The `:` autocomplete (desktop `searchEmojiWithCustom`): My Emojis, then this server's, then
    /// the standard set. Custom rows have an empty `native` (`p_…` or a server emoji id as `id`).
    pub fn emoji_search_for(&self, server_id: Option<String>, query: String, limit: u32) -> Vec<EmojiSuggestionFfi> {
        let limit = limit as usize;
        let personal = self.engine.personal_shortcodes();
        let server = server_id.as_deref().and_then(|s| self.engine.server_emojis(s)).unwrap_or_default();
        let mut out: Vec<EmojiSuggestionFfi> = server_emoji::search_custom(&query, &personal, &server, limit).into_iter()
            .map(|r| EmojiSuggestionFfi { id: r.id, native: String::new(), shortcode: r.name.clone(), name: r.name }).collect();
        if out.len() < limit {
            out.extend(cl_sync::emoji::search(&query, limit - out.len(), self.engine.emoji_skin()).into_iter()
                .map(|s| EmojiSuggestionFfi { id: s.id, native: s.native, name: s.name, shortcode: s.shortcode }));
        }
        out
    }

    /// As `emoji_convert_typed`, but a `:name:` that names any custom emoji usable here (My Emojis
    /// or this server's) stays as typed and goes out as its token.
    pub fn emoji_convert_typed_for(&self, server_id: Option<String>, draft: String) -> Option<String> {
        if let Some(body) = draft.strip_suffix(':') {
            if let Some(open) = body.rfind(':') {
                let name = to_shortcode(&body[open + 1..]);
                let server = server_id.as_deref().and_then(|s| self.engine.server_emojis(s)).unwrap_or_default();
                let (mine, srv) = server_emoji::usable_custom(&self.engine.personal_shortcodes(), &server);
                if mine.iter().chain(srv.iter()).any(|r| r.name == name) { return None; }
            }
        }
        cl_sync::emoji::convert_typed(&draft, self.engine.emoji_skin())
    }

    /// Desktop "Save to My Emojis" for a received personal emoji (`p_…`) or a server emoji.
    pub async fn save_to_my_emojis(&self, emoji_id: String, server_id: Option<String>, name: String) -> SaveEmojiResultFfi {
        let e = self.engine.clone();
        let r = self.rt.spawn(async move { e.save_to_my_emojis(&emoji_id, server_id.as_deref(), &name).await }).await;
        match r {
            Ok(o) => SaveEmojiResultFfi { saved: o.saved, already: o.already, name: o.name, message: o.message },
            Err(_) => SaveEmojiResultFfi { saved: false, already: false, name: String::new(), message: "That emoji could not be saved.".into() },
        }
    }

    // ── #channel references ──

    /// Message text split into text and pills, with `#channel` links resolved for this reader.
    /// `server_id` is the channel's server (None in DMs and groups: no links there); `content_json`
    /// is the message's content (its `channel_refs` are validated here, sender-controlled).
    pub fn chat_segments(&self, text: String, me: Option<String>, server_id: Option<String>, content_json: Option<String>) -> Vec<ChatSegmentFfi> {
        let refs = match (&server_id, content_json.as_deref().and_then(|j| serde_json::from_str::<serde_json::Value>(j).ok())) {
            (Some(_), Some(c)) => channel_refs::sanitize_refs(c.get("channel_refs").unwrap_or(&serde_json::Value::Null)),
            _ => vec![],
        };
        let visible = server_id.as_deref().and_then(|s| self.engine.server_layout(s).map(|l| channel_refs::linkable(&l.channels, s)));
        channel_refs::rich_segments(&text, me.as_deref(), &refs).into_iter().map(|s| match s {
            RichSegment::Plain(cl_sync::text::Segment::Text(t)) => ChatSegmentFfi::Text { text: t },
            RichSegment::Plain(cl_sync::text::Segment::UserMention { id, label, me }) => ChatSegmentFfi::UserMention { user_id: id, label, me },
            RichSegment::Plain(cl_sync::text::Segment::RoleMention { id, label }) => ChatSegmentFfi::RoleMention { role_id: id, label },
            RichSegment::Plain(cl_sync::text::Segment::Emoji { name, id }) => ChatSegmentFfi::Emoji { name, id },
            RichSegment::ChannelRef { id, name } => {
                let v = channel_refs::pill_view(&channel_refs::ChannelRef { id, name }, visible.as_deref());
                ChatSegmentFfi::ChannelRef { channel_id: v.channel_id, label: v.label, title: v.title, kind: v.kind.to_owned() }
            }
        }).collect()
    }

    /// The open `#query` at the end of the draft (server channels only), or None.
    pub fn channel_trigger(&self, draft: String) -> Option<ChannelQueryFfi> {
        channel_refs::detect_channel_trigger(&draft).map(|t| ChannelQueryFfi { start: draft[..t.start].encode_utf16().count() as u32, query: t.query })
    }

    /// The `#` list: visible channels of the server, ranked by the query (at most `limit`).
    pub fn channel_candidates(&self, server_id: String, query: String, limit: u32) -> Vec<ChannelCandidateFfi> {
        let Some(l) = self.engine.server_layout(&server_id) else { return vec![] };
        let all = channel_refs::build_candidates(&l.channels, &l.categories, &server_id);
        channel_refs::rank_candidates(&all, &query, limit as usize).into_iter().map(|c| ChannelCandidateFfi {
            channel_id: c.channel.channel_id, name: c.channel.name, kind: c.channel.kind, category: c.category_name,
            topic: c.channel.topic, icon_emoji: c.channel.icon_emoji,
        }).collect()
    }

    /// The composer inserted `:name:` for a PICKED custom emoji: at send it resolves to exactly
    /// this id (desktop emojiTokenMapRef), not by name.
    pub fn note_emoji_pick(&self, conversation_id: String, name: String, emoji_id: String) {
        cl_sync::server_emoji::note_emoji_pick(&conversation_id, &name, &emoji_id);
    }

    /// The composer picked `#name` for this channel: it goes out as a `channel_refs` entry with the
    /// next send (and edit) if `#name` is still in the text.
    pub fn note_channel_pick(&self, conversation_id: String, name: String, channel_id: String) {
        channel_refs::note_pick(&conversation_id, &name, &channel_id);
    }
}
