//! `safety_number` messages — desktop `SafetyNumberEmbed.tsx` + `utils/safetyNumberEmbed.ts`.
//!
//! A card carries a claimed account and a claimed code, both attacker-controlled. The verdict is
//! computed HERE, against the envelope's sender, from this device's own fetch of that sender's
//! published identity keys (`GET /keys/identity_keys`). A message can choose what is compared,
//! never the result.
//!
//! A MISMATCH is real evidence; a MATCH is only the absence of it (whoever controls the channel
//! can produce a matching code for their own keys). So a match never verifies anyone by itself:
//! only "I compared this elsewhere" — the person saying they checked out of band — records the
//! exact key set as verified for that contact.
use serde_json::{json, Value};

use crate::engine::Engine;
use crate::{Result, SyncError};

#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    /// Identical to what this device computes for the sender. `verified`: this exact key set
    /// was already confirmed out of band.
    Match { verified: bool },
    Mismatch,
    Malformed(String),
    SenderMismatch,
    Unavailable(String),
}

fn verified_key(user_id: &str) -> String {
    format!("verified_keys:{user_id}")
}

impl Engine {
    /// A user's published identity keys, from this device's own directory fetch.
    async fn identity_pubs(&self, user_id: &str) -> Result<Vec<String>> {
        if user_id.is_empty() || user_id.len() > 64 || !user_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            return Err(SyncError::State("no such user".into()));
        }
        let v: Value = self.api.request(cl_net::reqwest::Method::GET, &format!("/keys/identity_keys?user_id={user_id}"), None::<&()>, true).await?;
        Ok(v.as_array().into_iter().flatten().filter_map(|b| b["identity_key_pub_b64"].as_str().map(str::to_owned)).collect())
    }

    /// Your own contact code and how many devices it commits to.
    pub async fn my_contact_code(&self) -> Result<(String, u32)> {
        let me = self.user_id().ok_or_else(|| SyncError::State("not signed in".into()))?;
        let pubs = self.identity_pubs(&me).await?;
        let refs: Vec<&str> = pubs.iter().map(String::as_str).collect();
        let code = cl_crypto::verification::contact_code(&me, &refs).map_err(|e| SyncError::State(e.to_string()))?;
        Ok((code, pubs.len() as u32))
    }

    /// Send your own code into this DM as a `safety_number` card (desktop handleSendSafetyNumber).
    /// It is a hash of PUBLIC keys and claims no outcome.
    pub async fn share_safety_code(&self, conversation_id: &str) -> Result<String> {
        let me = self.user_id().ok_or_else(|| SyncError::State("not signed in".into()))?;
        let (code, n) = self.my_contact_code().await?;
        self.send_content(conversation_id, card_content(&me, &code, n))
    }

    /// The verdict for a received card (desktop evaluateSafetyNumberEmbed).
    pub async fn check_safety_code(&self, sender_user_id: Option<&str>, claimed_user_id: Option<&str>, claimed_code: &str) -> Verdict {
        let Some(sender) = sender_user_id.filter(|s| !s.is_empty()) else {
            return Verdict::Unavailable("This message has no verified sender to check against.".into());
        };
        if claimed_user_id.is_some_and(|c| !c.is_empty() && c != sender) { return Verdict::SenderMismatch; }
        let pubs = match self.identity_pubs(sender).await {
            Ok(p) if !p.is_empty() => p,
            Ok(_) => return Verdict::Unavailable("Could not read this contact's encryption keys.".into()),
            Err(_) => return Verdict::Unavailable("Could not reach the key directory. Try again.".into()),
        };
        let refs: Vec<&str> = pubs.iter().map(String::as_str).collect();
        let expected = match cl_crypto::verification::contact_code(sender, &refs) {
            Ok(c) => c,
            Err(e) => return Verdict::Unavailable(e.to_string()),
        };
        match cl_crypto::verification::check_contact_code(&expected, claimed_code) {
            cl_crypto::verification::CodeCheck::Malformed(reason) => Verdict::Malformed(reason),
            cl_crypto::verification::CodeCheck::Mismatch => Verdict::Mismatch,
            cl_crypto::verification::CodeCheck::Match => Verdict::Match { verified: self.keys_verified(sender, &pubs) },
        }
    }

    fn keys_verified(&self, user_id: &str, pubs: &[String]) -> bool {
        let mut now = pubs.to_vec();
        now.sort();
        self.with_read(|s| cl_store::repo::meta_get(s.conn(), &verified_key(user_id))).ok().flatten()
            .and_then(|j| serde_json::from_str::<Vec<String>>(&j).ok()).is_some_and(|v| v == now)
    }

    /// "I compared this elsewhere": record the key set this device just fetched for them as
    /// verified. Only after a fresh MATCH; a later device change makes it no longer apply.
    pub async fn attest_safety_code(&self, user_id: &str, claimed_code: &str) -> Result<()> {
        let pubs = self.identity_pubs(user_id).await?;
        let refs: Vec<&str> = pubs.iter().map(String::as_str).collect();
        let expected = cl_crypto::verification::contact_code(user_id, &refs).map_err(|e| SyncError::State(e.to_string()))?;
        if cl_crypto::verification::check_contact_code(&expected, claimed_code) != cl_crypto::verification::CodeCheck::Match {
            return Err(SyncError::State("This code no longer matches.".into()));
        }
        let mut sorted = pubs;
        sorted.sort();
        self.with_store(|s| cl_store::repo::meta_set(s.conn(), &verified_key(user_id), &serde_json::to_string(&sorted).unwrap_or_default()))?;
        self.after_verified(user_id);
        let _ = self.with_store(|s| cl_store::repo::meta_delete(s.conn(), &format!("key_warn:{user_id}")));
        self.emit(crate::engine::EngineEvent::ConversationsChanged);
        Ok(())
    }
}

/// The `safety_number` content this device sends — desktop `handleSendSafetyNumber`'s
/// `{ type, user_id, code, device_count }` (`client_msg_id` is added by `send_content`).
pub fn card_content(user_id: &str, code: &str, device_count: u32) -> Value {
    json!({ "type": "safety_number", "user_id": user_id, "code": code, "device_count": device_count })
}

/// A card's claimed fields, as they arrived (display only).
pub fn parse_card(c: &Value) -> Option<(String, String, Option<u32>)> {
    let user = c.get("user_id")?.as_str()?.chars().take(64).collect();
    let code = c.get("code")?.as_str()?.chars().take(80).collect();
    let n = c.get("device_count").and_then(Value::as_u64).map(|n| n.min(999) as u32);
    Some((user, code, n))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ui-3 #6: what a phone sends is exactly desktop's card shape, and reads back through the
    /// same parser the receive side (and desktop's evaluateSafetyNumberEmbed) uses.
    #[test]
    fn card_content_is_desktop_shape_and_round_trips() {
        let c = card_content("u-1", "G7AJWK6GBFQ8J4DKS29MNB14N2F8B1802JDS5W25", 2);
        let keys: std::collections::BTreeSet<&str> = c.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys, ["code", "device_count", "type", "user_id"].into_iter().collect());
        assert_eq!(c["type"], "safety_number");
        assert_eq!(c["device_count"], 2);
        assert_eq!(parse_card(&c), Some(("u-1".into(), "G7AJWK6GBFQ8J4DKS29MNB14N2F8B1802JDS5W25".into(), Some(2))));
    }
}
