//! `profile_update` / `group_update` message contents (desktop `Dashboard.tsx` pull handler):
//! a friend's or group's new picture travels as an attachment id plus its decryption key INSIDE
//! the E2EE envelope (the server stores only the id). Applying one saves the key (so the
//! picture decrypts like any avatar), points the sender's avatar at the new id and, for a group,
//! applies the new title. Everything here is untrusted peer input: ids, key and nonce are
//! shape-checked, and only a friend (or this account's own device) can change a person's avatar.
use cl_crypto::encoding::from_b64;
use cl_store::repo;
use serde_json::Value;

use crate::avatars::valid_id;
use crate::engine::{Engine, EngineEvent};

/// `"<file_key_b64>.<file_nonce_b64>"` when the pair is a 32-byte AES-256 key and a 12-byte nonce.
pub(crate) fn key_pair(key_b64: Option<&str>, nonce_b64: Option<&str>) -> Option<String> {
    let (k, n) = (key_b64?, nonce_b64?);
    (from_b64(k).ok()?.len() == 32 && from_b64(n).ok()?.len() == 12).then(|| format!("{k}.{n}"))
}

/// A group title as the API stores it: trimmed, 1..=100 characters.
pub(crate) fn valid_title(t: &str) -> Option<String> {
    // Bidi / control / zero-width characters out first (I-09): one shared set, see `invisible`. A title that is only such characters is empty.
    let t = crate::invisible::strip_all(&t.replace(['\n', '\r', '\t'], " "));
    let t = t.trim();
    (!t.is_empty() && t.chars().count() <= 100).then(|| t.to_owned())
}

impl Engine {
    fn save_avatar_key(&self, id: &str, key: &str) {
        let _ = self.with_store(|s| repo::meta_set(s.conn(), &format!("avatar_key:{id}"), key));
    }

    /// Apply a decrypted, verified `profile_update` from `sender`. Returns whether anything changed.
    pub(crate) fn apply_profile_update(&self, sender: &str, c: &Value) -> bool {
        if !self.is_friend_or_self(sender) { return false; }
        let st = |k: &str| c.get(k).and_then(Value::as_str);
        let mut changed = false;
        // A friend's keepsake-rain / status emoji image (device-to-device; never a server fetch).
        self.take_status_emoji(sender, c);
        if let (Some(id), Some(key)) = (st("avatar_attachment_id").filter(|i| valid_id(i)), key_pair(st("avatar_file_key_b64"), st("avatar_file_nonce_b64"))) {
            self.save_avatar_key(id, &key);
            let _ = self.with_store(|s| repo::set_user_avatar(s.conn(), sender, Some(id)));
            changed = true;
        }
        if let (Some(id), Some(key)) = (st("banner_attachment_id").filter(|i| valid_id(i)), key_pair(st("banner_file_key_b64"), st("banner_file_nonce_b64"))) {
            self.save_avatar_key(id, &key);
            changed = true;
        }
        if changed { self.emit(EngineEvent::FriendsChanged); self.emit(EngineEvent::ConversationsChanged); }
        changed
    }

    /// Apply a decrypted, verified `group_update` that arrived in `conversation_id` (which is
    /// authoritative: the content's own `conversation_id` is not trusted).
    pub(crate) fn apply_group_update(&self, conversation_id: &str, c: &Value) -> bool {
        let Ok(Some(conv)) = self.with_store(|s| repo::conversation(s.conn(), conversation_id)) else { return false };
        if conv.kind != "group" { return false; }
        let st = |k: &str| c.get(k).and_then(Value::as_str);
        let mut changed = false;
        if let Some(title) = st("title").and_then(valid_title) {
            if conv.title.as_deref() != Some(title.as_str()) {
                let _ = self.with_store(|s| repo::set_conversation_title(s.conn(), conversation_id, &title));
                changed = true;
            }
        }
        if let (Some(id), Some(key)) = (st("avatar_attachment_id").filter(|i| valid_id(i)), key_pair(st("avatar_file_key_b64"), st("avatar_file_nonce_b64"))) {
            self.save_avatar_key(id, &key);
            let _ = self.with_store(|s| repo::meta_set(s.conn(), &format!("group_avatar:{conversation_id}"), id));
            changed = true;
        }
        if changed { self.emit(EngineEvent::ConversationsChanged); }
        changed
    }

    /// The group's current picture (attachment id), when a member set one.
    pub fn group_avatar_id(&self, conversation_id: &str) -> Option<String> {
        self.with_read(|s| repo::meta_get(s.conn(), &format!("group_avatar:{conversation_id}"))).ok().flatten().filter(|i| valid_id(i))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cl_crypto::encoding::b64;

    #[test]
    fn key_pair_needs_a_32_byte_key_and_12_byte_nonce() {
        let (k, n) = (b64(&[1u8; 32]), b64(&[2u8; 12]));
        assert_eq!(key_pair(Some(&k), Some(&n)), Some(format!("{k}.{n}")));
        assert_eq!(key_pair(Some(&b64(&[1u8; 16])), Some(&n)), None);
        assert_eq!(key_pair(Some(&k), Some(&b64(&[2u8; 16]))), None);
        assert_eq!(key_pair(Some("!!"), Some(&n)), None);
        assert_eq!(key_pair(None, Some(&n)), None);
    }

    #[test]
    fn titles_are_trimmed_and_bounded() {
        assert_eq!(valid_title("  Crew  ").as_deref(), Some("Crew"));
        assert_eq!(valid_title("   "), None);
        assert_eq!(valid_title(&"x".repeat(101)), None);
        assert!(valid_title(&"x".repeat(100)).is_some());
    }

    #[test]
    fn a_group_title_loses_bidi_control_and_zero_width_characters() {
        assert_eq!(valid_title("Cr\u{202e}ew\u{200b}\u{3164}").as_deref(), Some("Crew"));
        assert_eq!(valid_title("line one\nline two").as_deref(), Some("line one line two"));
        assert_eq!(valid_title("\u{200b}\u{202e}\u{2060}"), None, "only invisible characters is empty");
    }
}
