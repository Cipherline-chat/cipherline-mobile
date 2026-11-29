//! Where the explicit-image rules meet the engine: settings, the server's verified ask, the SENDER's label on outgoing pictures /
//! stickers / GIFs (in the outbox, off every UI thread), and the refusal of shared pictures at upload. Viewers only ever call the
//! pure functions in `super` (`label_of_json`, `view_for`); nothing here runs for a viewer.
use std::collections::HashMap;
use std::sync::Mutex;

use serde_json::{json, Value};

use super::{copy, is_checkable_mime, label_for, server_action_for, set_label, shared_refused, Label, Scores, ServerAction, Settings};
use crate::engine::{Engine, EngineEvent};
use crate::{Result, SyncError};

/// The `media` object of each server's VERIFIED rule set (desktop `rulesRuntime.getMedia`), by server id. Only a rule set the
/// device verified may be put here: the moderation engine's install step (`mod_phase3::ServerRules::install` on the moderation
/// branches) calls [`Engine::set_explicit_server_media`]. No base build verifies rule sets yet, so this stays empty and the
/// server's rule reads as "no ask", which is what an app that predates the rule does (blur by the viewer's own setting only).
static MEDIA: Mutex<Option<HashMap<String, Value>>> = Mutex::new(None);

/// Live-event name of the one-time "isn't working on this device" notice (`data_json` = `{"text": ...}`).
pub const UNAVAILABLE_EVENT: &str = "explicit:unavailable";

/// Score bytes on the sender's path. Tests never run the real model here (it is slow unoptimised and covered by its own test):
/// a marker in the bytes picks the verdict.
fn score(bytes: &[u8]) -> Option<Scores> {
    #[cfg(test)]
    {
        let has = |m: &[u8]| bytes.windows(m.len()).any(|w| w == m);
        if has(b"CL-TEST-EXPLICIT") { return Some(Scores { porn: 0.9, neutral: 0.1, ..Default::default() }); }
        if has(b"CL-TEST-SUGGESTIVE") { return Some(Scores { sexy: 0.8, neutral: 0.2, ..Default::default() }); }
        if has(b"CL-TEST-UNREADABLE") { return None; }
        return Some(Scores { neutral: 1.0, ..Default::default() });
    }
    #[cfg(not(test))]
    super::classify(bytes)
}

impl Engine {
    // ── settings ────────────────────────────────────────────────────────────────────────

    /// The viewer's settings (the D3a baseline when the person never changed anything).
    pub fn explicit_settings(&self) -> Settings { super::parse_settings(self.setting(super::SETTINGS_KEY).as_deref()) }

    /// Store a change. Writes the desktop JSON shape, so it backs up and restores like desktop's record.
    pub fn set_explicit_settings(&self, s: &Settings) -> Result<()> {
        self.set_setting(super::SETTINGS_KEY, Some(&super::settings_json(s)))
    }

    // ── the server's rule ───────────────────────────────────────────────────────────────

    /// Install (or clear) a server's verified `media` rule. See [`MEDIA`].
    pub fn set_explicit_server_media(&self, server_id: &str, media: Option<Value>) {
        if let Ok(mut g) = MEDIA.lock() {
            let m = g.get_or_insert_with(HashMap::new);
            match media { Some(v) => { m.insert(server_id.to_owned(), v); } None => { m.remove(server_id); } }
        }
    }

    /// The server's ask for one channel of one server (None outside a server, or with no verified rule).
    pub fn explicit_server_action(&self, server_id: Option<&str>, channel_id: Option<&str>) -> Option<ServerAction> {
        let sid = server_id?;
        let g = MEDIA.lock().ok()?;
        server_action_for(g.as_ref()?.get(sid), channel_id)
    }

    /// Desktop `summariseRules`' explicit line for members ("rules in this channel"), or None when the server asks nothing here.
    pub fn explicit_rule_line(&self, server_id: Option<&str>, channel_id: Option<&str>) -> Option<&'static str> {
        Some(match self.explicit_server_action(server_id, channel_id)? { ServerAction::Block => copy::RULE_BLOCK_SUMMARY, ServerAction::Blur => copy::RULE_BLUR_SUMMARY })
    }

    // ── sender: shared helpers ──────────────────────────────────────────────────────────

    /// Desktop `reportClassifierUnavailable`: at most once ever per device (flag in settings), a quiet notice.
    pub(crate) fn explicit_unavailable(&self) {
        if self.setting(super::UNAVAILABLE_NOTICE_KEY).is_some() { return; }
        let _ = self.set_setting(super::UNAVAILABLE_NOTICE_KEY, Some("1"));
        self.emit(EngineEvent::Live { name: UNAVAILABLE_EVENT.into(), data_json: json!({ "text": copy::UNAVAILABLE_NOTICE }).to_string() });
    }

    /// Score off the async workers (the model is CPU work).
    async fn explicit_score(&self, bytes: Vec<u8>) -> Option<Scores> {
        tokio::task::spawn_blocking(move || score(&bytes)).await.ok().flatten()
    }

    /// The sender's label for a picture about to be sent (desktop `explicitLabelForSend`). None = clean, or no verdict (fails open,
    /// with the one-time notice).
    pub(crate) async fn explicit_label_for_send(&self, bytes: Vec<u8>) -> Option<Label> {
        let s = self.explicit_score(bytes).await;
        if s.is_none() { self.explicit_unavailable(); }
        label_for(s)
    }

    /// Shared-picture gate, async callers: true when the picture must be refused (Porn + Hentai >= 0.6). Fails open.
    pub(crate) async fn explicit_shared_refused(&self, bytes: &[u8]) -> bool {
        let s = self.explicit_score(bytes.to_vec()).await;
        if s.is_none() { self.explicit_unavailable(); }
        shared_refused(s)
    }

    /// The same for the synchronous adders (My emojis / My stickers). Blocking: their callers already run off the UI thread.
    pub(crate) fn explicit_shared_refused_blocking(&self, bytes: &[u8]) -> bool {
        let s = score(bytes);
        if s.is_none() { self.explicit_unavailable(); }
        shared_refused(s)
    }

    /// Profile picture / banner / server icon / banner / group picture / role icon (desktop `assertIdentityImageAllowed`).
    pub(crate) async fn explicit_identity_gate(&self, bytes: &[u8]) -> Result<()> {
        if self.explicit_shared_refused(bytes).await { return Err(SyncError::State(copy::IDENTITY_IMAGE_REFUSAL.into())); }
        Ok(())
    }

    /// Emoji / sticker (desktop `assertSharedAssetAllowed`), naming it.
    pub(crate) async fn explicit_asset_gate(&self, bytes: &[u8], name: &str, noun: &str) -> Result<()> {
        if self.explicit_shared_refused(bytes).await { return Err(SyncError::State(copy::asset_refusal(&[name.to_owned()], noun))); }
        Ok(())
    }

    // ── sender: chat pictures, stickers, GIFs (the outbox) ──────────────────────────────

    /// Called by `prepare_outgoing` before an item is encrypted. Labels an attachment picture (`plain` = its bytes), a sticker or a
    /// KLIPY GIF ONCE (a `_xchk` marker, stripped before sending, stops a retry from scoring again), and refuses an 'explicit' one
    /// in a server channel whose verified rule is Block (not retried; the row says why). Persists the label on the local row so the
    /// sender's own view follows it too.
    pub(crate) async fn explicit_label_outgoing(&self, item_id: &str, conversation_id: &str, v: &mut Value, plain: Option<&[u8]>) -> std::result::Result<(), (bool, String)> {
        if !super::may_carry_label(v) || v.get("_xchk").is_some() { return Ok(()); }
        let kind = v.get("type").and_then(Value::as_str).unwrap_or_default().to_owned();
        // An attachment is labelled only at its upload (bytes in hand); an already-uploaded one (forwarded, retried) keeps what it has.
        if kind == "attachment" && plain.is_none() { return Ok(()); }
        let bytes: Option<Vec<u8>> = match kind.as_str() {
            "attachment" => {
                let mime = v.get("mime").and_then(Value::as_str).unwrap_or_default();
                if !is_checkable_mime(mime) { None } else { plain.map(<[u8]>::to_vec) }
            }
            "klipy_gif" => match crate::klipy::parse_ref(v) {
                Some(g) => self.klipy_media(&g.media.url, true).await.ok(),
                None => None,
            },
            _ => self.explicit_sticker_bytes(v).await,
        };
        // No bytes (not a picture, or a sticker / GIF whose picture would not load) = no label, and no notice (desktop
        // `explicitLabelForKey`); a picture that was loaded but could not be scored fires the one-time notice inside.
        let label = match bytes { Some(b) => self.explicit_label_for_send(b).await, None => None };
        let server = self.server_of_channel(conversation_id);
        if label == Some(Label::Explicit) && super::send_blocked(self.explicit_server_action(server.as_deref(), Some(conversation_id))) {
            let what = match kind.as_str() {
                "attachment" => v.get("filename").and_then(Value::as_str).unwrap_or("That picture").to_owned(),
                "klipy_gif" => "That GIF".to_owned(),
                _ => "That sticker".to_owned(),
            };
            return Err((false, copy::blocked_upload(&[what])));
        }
        set_label(v, label);
        if kind != "attachment" {
            // Attachments are persisted by the upload step; stickers / GIFs are persisted here, with the marker.
            v["_xchk"] = true.into();
            let updated = v.to_string();
            let _ = self.with_store(|s| -> cl_store::Result<()> {
                cl_store::repo::set_message_content(s.conn(), item_id, &updated)?;
                cl_store::repo::set_outbox_content(s.conn(), item_id, &updated)
            });
        }
        if label.is_some() { self.emit(EngineEvent::MessagesChanged(vec![conversation_id.to_owned()])); }
        Ok(())
    }

    /// The picture behind an outgoing sticker (desktop `stickerBytes`): a personal one from My stickers / the received cache, a
    /// server one from the server-sticker cache (fetched if needed).
    async fn explicit_sticker_bytes(&self, v: &Value) -> Option<Vec<u8>> {
        let st = v.get("sticker")?;
        let id = st.get("id").and_then(Value::as_str)?;
        if st.get("source").and_then(Value::as_str) == Some("server") {
            let sid = st.get("server_id").and_then(Value::as_str)?;
            return self.server_sticker_image(sid, id, true).await.map(|(b, _)| b);
        }
        if let Some(b) = st.get("bytes_b64").and_then(Value::as_str).and_then(|b| cl_crypto::encoding::from_b64(b).ok()) { return Some(b); }
        self.personal_sticker_image(id).map(|(b, _)| b)
    }

    /// The pre-send check for a server channel whose rule is Block (desktop `gateBlockedUploads`): the names of the staged files
    /// (path, name, mime) the sender's device labels 'explicit'. Empty when the channel does not block (nothing is scored then).
    /// The caller keeps the draft and drops only the refused files.
    pub async fn explicit_blocked_staged(&self, conversation_id: &str, files: Vec<(String, String, String)>) -> Vec<String> {
        let server = self.server_of_channel(conversation_id);
        if !super::send_blocked(self.explicit_server_action(server.as_deref(), Some(conversation_id))) { return vec![]; }
        let mut refused = vec![];
        for (path, name, mime) in files {
            if !is_checkable_mime(&mime) { continue; }
            let Ok(bytes) = tokio::fs::read(&path).await else { continue };
            if self.explicit_label_for_send(bytes).await == Some(Label::Explicit) { refused.push(name); }
        }
        refused
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_scorer_markers() {
        assert_eq!(label_for(score(b"..CL-TEST-EXPLICIT..")), Some(Label::Explicit));
        assert_eq!(label_for(score(b"CL-TEST-SUGGESTIVE")), Some(Label::Suggestive));
        assert!(score(b"CL-TEST-UNREADABLE").is_none());
        assert_eq!(label_for(score(b"plain")), None);
    }
}
