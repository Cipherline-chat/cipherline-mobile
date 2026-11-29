//! FFI for the server-channels round 2 (docs/handoff/servers-complete.md). A separate file so it
//! merges cleanly with the calls work in `engine.rs`.
use super::{join, ClEngine, ClError};

/// One entry of the composer's @ list in a channel.
#[derive(uniffi::Record)]
pub struct MentionableFfi {
    /// `user` | `role` | `everyone` | `here`
    pub kind: String,
    pub id: String,
    pub label: String,
    /// A role's colour (`#rrggbb`), when it has one.
    pub color: Option<String>,
}

/// A hole in a channel's loaded history (desktop `HistoryGapRow`).
#[derive(uniffi::Record)]
pub struct HistoryGapFfi {
    pub key: String,
    /// Local id of the row the marker sits directly above.
    pub before_row_id: String,
    /// true = messages are known to be missing between two loaded stretches; false = the
    /// "load older messages" marker at the top.
    pub missing: bool,
}

#[uniffi::export(async_runtime = "tokio")]
impl ClEngine {
    /// The holes in a channel's loaded history (empty until this session fetched its newest page).
    pub fn channel_gaps(&self, channel_id: String) -> Vec<HistoryGapFfi> {
        self.engine.channel_gaps(&channel_id).into_iter().map(|g| HistoryGapFfi { key: g.key, before_row_id: g.before_row_id, missing: g.missing }).collect()
    }

    /// The channel's first message is loaded: nothing older exists.
    pub fn channel_reaches_start(&self, channel_id: String) -> bool {
        self.engine.channel_reaches_start(&channel_id)
    }

    /// Fill one gap (`from_above` = the reader is scrolling down into it). Returns whether it closed or moved.
    pub async fn fill_channel_gap(&self, server_id: String, channel_id: String, key: String, from_above: bool) -> Result<bool, ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.fill_channel_gap(&server_id, &channel_id, &key, from_above).await }).await.map_err(join)??)
    }

    /// Server tile / menu "Mark as Read": clears every channel's counts and moves the cursors.
    pub fn mark_server_read(&self, server_id: String) {
        let _g = self.rt.enter();
        self.engine.mark_server_read(&server_id);
    }

    /// This device's level for a server: `all` | `mentions` | `none`.
    pub fn server_notif_mode(&self, server_id: String) -> String {
        self.engine.server_notif_mode(&server_id).as_str().to_owned()
    }

    pub fn set_server_notif_mode(&self, server_id: String, mode: String) -> Result<(), ClError> {
        let m = cl_sync::server_ext::NotifMode::parse(&mode).ok_or_else(|| ClError::Failed { message: "unknown level".into() })?;
        Ok(self.engine.set_server_notif_mode(&server_id, m)?)
    }

    /// Page the channel's history older than what this device holds. Rows fetched (0 = top).
    pub async fn sync_channel_older(&self, server_id: String, channel_id: String) -> Result<u32, ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.sync_channel_older(&server_id, &channel_id).await }).await.map_err(join)??)
    }

    /// Members + roles of a server (cached 5 min): names, role ids for mentions.
    pub async fn refresh_roster(&self, server_id: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        self.rt.spawn(async move { e.refresh_roster(&server_id, false).await }).await.map_err(join)??;
        Ok(())
    }

    /// The composer's @ list for a channel (from the cached roster).
    pub fn mentionables(&self, server_id: String, channel_id: String) -> Vec<MentionableFfi> {
        self.engine.mentionables(&server_id, &channel_id).into_iter().map(|m| MentionableFfi { kind: m.kind, id: m.id, label: m.label, color: m.color }).collect()
    }

    /// Does a channel message's text ping you (your id, @everyone / @here, a role you hold)?
    pub fn channel_pings_me(&self, server_id: String, text: String) -> bool {
        self.engine.channel_text_pings_me(&server_id, &text, false)
    }

    /// Your permission bits in a channel (0 = unknown).
    pub fn channel_permissions(&self, server_id: String, channel_id: String) -> u64 {
        self.engine.channel_perms(&server_id, &channel_id)
    }

    /// Pull what the server says is unread (all servers), then recount mentions.
    pub async fn sync_unread_channels(&self) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.sync_unread_channels().await }).await.map_err(join)??)
    }

    /// Local ids of the messages saved to the SERVER in a channel (the archive glyph).
    pub fn channel_server_saved_ids(&self, channel_id: String) -> Vec<String> {
        self.engine.channel_server_saved_ids(&channel_id)
    }

    /// Re-read the channel's pins and server saves.
    pub async fn refresh_channel_pins(&self, channel_id: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        self.rt.spawn(async move { e.refresh_channel_pins(&channel_id).await }).await.map_err(join)??;
        Ok(())
    }

    /// Pin / unpin a channel message (Manage Messages; a pin also saves it to the server).
    pub async fn pin_channel_message(&self, channel_id: String, message_id: String, pinned: bool) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.channel_pin_action(&channel_id, &message_id, "pins", pinned).await }).await.map_err(join)??)
    }

    /// "Save to server" / "Remove from server" (Save Messages; kept past the 30 days).
    pub async fn save_channel_message_to_server(&self, channel_id: String, message_id: String, saved: bool) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.channel_pin_action(&channel_id, &message_id, "saves", saved).await }).await.map_err(join)??)
    }

    /// A fresh invite link for a server.
    pub async fn create_invite(&self, server_id: String) -> Result<String, ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.create_invite(&server_id).await }).await.map_err(join)??)
    }
}

/// The composer's `@Name` → wire tokens for people and roles picked from a channel's @ list
/// (`@everyone` / `@here` stay as typed). Names are matched whole, longest first.
#[uniffi::export]
pub fn encode_mentionables(text: String, picked: Vec<MentionableFfi>) -> String {
    let kinds: Vec<(char, String, String)> = picked.into_iter().filter_map(|p| match p.kind.as_str() {
        "user" => Some(('u', p.id, p.label)),
        "role" => Some(('r', p.id, p.label)),
        _ => None,
    }).collect();
    cl_sync::text::encode_mentions_kinds(&text, &kinds)
}
