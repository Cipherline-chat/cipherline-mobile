//! Who really sent an envelope — the mobile app's `senderAuthorship.ts` (SEC-REVIEW-2 H-2).
//!
//! A sealed-sender envelope names its sender INSIDE the ciphertext (`su`, `sd`, `sp`) and its
//! signature only proves those three are self-consistent: anyone who can address this device
//! chooses all three. A claim is accepted only when:
//!
//! 1. the conversation's own roster (`GET /conversations/:id/devices`, which every send uses
//!    anyway, so no per-sender lookup leaks who wrote to whom) lists device `sd` for user
//!    `su` with identity key exactly `sp`;
//! 2. self claims are proven, never exempt: `sp` is this device's key under its own id, or
//!    the roster lists it for one of my other devices;
//! 3. no TOFU pin for `(su, sd)` names a different key.
//!
//! A roster younger than 5 s is fresh: a claim it does not support is a definite
//! contradiction. Older, the claim triggers one re-read (a contact's brand-new device).
use std::time::{Duration, Instant};

use cl_net::dto::ConversationDevice;
use cl_store::repo;

use crate::engine::Engine;

pub const EVIDENCE_TTL: Duration = Duration::from_secs(600);
pub const EVIDENCE_FRESH: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Verified,
    /// A definite contradiction: store an `unverified` placeholder and apply nothing.
    Rejected(&'static str),
    /// The roster could not be fetched: leave the envelope on the server for later.
    Unavailable,
}

pub struct Claim<'a> {
    pub user_id: &'a str,
    pub device_id: &'a str,
    pub identity_b64: &'a str,
}

fn supports(roster: &[ConversationDevice], c: &Claim<'_>) -> bool {
    roster.iter().any(|d| d.device_id == c.device_id && d.user_id == c.user_id && d.identity_pub_b64.as_deref() == Some(c.identity_b64))
}

impl Engine {
    /// The conversation's device roster, cached for [`EVIDENCE_TTL`].
    pub(crate) async fn roster(&self, conversation_id: &str, max_age: Duration) -> Result<(Instant, Vec<ConversationDevice>), cl_net::NetError> {
        if let Some((at, r)) = self.rosters.lock().unwrap().get(conversation_id) {
            if at.elapsed() <= max_age {
                return Ok((*at, r.clone()));
            }
        }
        let fresh = self.api.conversation_devices(conversation_id).await?;
        let at = Instant::now();
        self.rosters.lock().unwrap().insert(conversation_id.to_owned(), (at, fresh.clone()));
        // Every directory fetch is compared with the pins, whether or not a screen asks (read-only, `key_changed` only).
        self.watch_directory(conversation_id, &fresh, false);
        Ok((at, fresh))
    }

    /// The device list for ONE send, with a one-time prekey freshly claimed for every device that has one left
    /// (`GET /conversations/:id/devices?claim_otp=1`, desktop `fetchConversationDevices`). A claim is single-use,
    /// so this always asks the server (a send never reuses a list, which is also what keeps a friend's brand-new
    /// device from being left out) and the result is returned to the caller ONLY: the copy that refreshes the
    /// shared cache has its claimed keys stripped, so no later send or authorship check can ever see one.
    pub(crate) async fn roster_for_send(&self, conversation_id: &str) -> Result<Vec<ConversationDevice>, cl_net::NetError> {
        let claimed = self.api.conversation_devices_claiming(conversation_id).await?;
        let stripped: Vec<ConversationDevice> = claimed.iter().cloned().map(|mut d| { d.otp_id = None; d.otp_pub_b64 = None; d }).collect();
        self.rosters.lock().unwrap().insert(conversation_id.to_owned(), (Instant::now(), stripped));
        Ok(claimed)
    }

    pub(crate) fn invalidate_roster(&self, conversation_id: &str) {
        self.rosters.lock().unwrap().remove(conversation_id);
    }

    pub(crate) async fn judge(&self, conversation_id: &str, claim: &Claim<'_>) -> Verdict {
        let (Some(me), Some(my_device)) = (self.user_id(), self.device_id()) else { return Verdict::Unavailable };
        if claim.user_id == me && claim.device_id == my_device {
            return match self.identity_pub_b64() {
                Ok(mine) if mine == claim.identity_b64 => Verdict::Verified,
                _ => Verdict::Rejected("claims to be this device with another key"),
            };
        }
        let pinned = self.with_store(|s| repo::pin(s.conn(), claim.user_id, claim.device_id)).ok().flatten();
        if pinned.as_deref().is_some_and(|p| p != claim.identity_b64) {
            // A forged claim must not be able to raise the person's warning: only a key the
            // server's own directory lists for that device counts as a real change (identity_watch).
            if let Ok((_, roster)) = self.roster(conversation_id, EVIDENCE_FRESH).await {
                if supports(&roster, claim) {
                    self.raise_identity_warning(claim.user_id, "key_changed", claim.device_id, claim.identity_b64);
                    // Conversation-list marker (ConversationFfi.unverified reads this flag).
                    let _ = self.with_store(|st| repo::meta_set(st.conn(), &format!("key_warn:{}", claim.user_id), "1"));
                    self.emit(crate::engine::EngineEvent::ConversationsChanged);
                }
            }
            return Verdict::Rejected("identity key differs from the pinned key");
        }
        let mut checked_fresh = false;
        loop {
            let max_age = if checked_fresh { Duration::ZERO } else { EVIDENCE_TTL };
            let (at, roster) = match self.roster(conversation_id, max_age).await {
                Ok(r) => r,
                Err(_) => return Verdict::Unavailable,
            };
            if supports(&roster, claim) {
                // Pins a never-seen device and raises `unrecognized_verified` for a verified contact.
                self.watch_claim(claim.user_id, claim.device_id, claim.identity_b64);
                return Verdict::Verified;
            }
            if at.elapsed() <= EVIDENCE_FRESH || checked_fresh {
                return Verdict::Rejected(if claim.user_id == me { "not one of my devices" } else { "sender is not a member with that key" });
            }
            checked_fresh = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{keys as k, EngineConfig};
    use cl_net::ApiConfig;

    fn engine() -> std::sync::Arc<Engine> {
        let e = Engine::open(EngineConfig {
            db_path: None,
            db_key: [3; 32],
            api: ApiConfig {
                base_url: "http://127.0.0.1:1/v1".into(),
                ws_url: "ws://127.0.0.1:1/v1/ws".into(),
                app_version: "0.2.0".into(),
                platform: "android".into(),
                attest_secret: None,
                extra_roots_pem: None,
                resolve_overrides: vec![],
            },
            device_name: "test".into(),
            media_dir: None,
        })
        .unwrap();
        let id = cl_crypto::keys::generate_ed25519();
        e.with_store(|s| {
            repo::meta_set(s.conn(), k::USER_ID, "me").unwrap();
            repo::meta_set(s.conn(), k::DEVICE_ID, "my-dev").unwrap();
            repo::meta_set(s.conn(), k::IDENTITY_SEED, &cl_crypto::encoding::hex(&id.to_bytes())).unwrap();
        });
        e
    }

    fn dev(user: &str, device: &str, key: &str) -> ConversationDevice {
        ConversationDevice {
            device_id: device.into(),
            user_id: user.into(),
            username: None,
            avatar_url: None,
            spk_pub_b64: None,
            spk_id: None,
            sig_b64: None,
            identity_pub_b64: Some(key.into()),
            otp_id: None,
            otp_pub_b64: None,
        }
    }

    /// A fresh roster in the cache: no network is touched (the API URL is unroutable, so any
    /// fetch would come back Unavailable — which no assertion below accepts).
    fn seed(e: &Engine, conv: &str, roster: Vec<ConversationDevice>) {
        e.rosters.lock().unwrap().insert(conv.into(), (Instant::now(), roster));
    }

    #[tokio::test]
    async fn verdicts() {
        let e = engine();
        seed(&e, "c", vec![dev("alice", "a1", "KA"), dev("me", "my-other", "KM")]);
        let claim = |u: &'static str, d: &'static str, key: &'static str| Claim { user_id: u, device_id: d, identity_b64: key };

        // Forged claims FIRST, while nothing is pinned, so it is the roster rule that refuses
        // them (a pin would otherwise mask a broken roster check): right user and device with
        // another key; a key moved to another device or user.
        assert!(matches!(e.judge("c", &claim("alice", "a1", "KX")).await, Verdict::Rejected(_)));
        assert!(matches!(e.judge("c", &claim("alice", "a2", "KA")).await, Verdict::Rejected(_)));
        assert!(matches!(e.judge("c", &claim("mallory", "a1", "KA")).await, Verdict::Rejected(_)));
        // Self claims are proven, never exempt.
        assert!(matches!(e.judge("c", &claim("me", "my-other", "KA")).await, Verdict::Rejected(_)));
        assert!(e.with_store(|s| repo::pin(s.conn(), "alice", "a1")).unwrap().is_none(), "a rejected claim pins nothing");
        assert_eq!(e.judge("c", &claim("alice", "a1", "KA")).await, Verdict::Verified);
        assert_eq!(e.judge("c", &claim("me", "my-other", "KM")).await, Verdict::Verified);
        assert!(matches!(e.judge("c", &claim("me", "my-dev", "KM")).await, Verdict::Rejected(_)));
        let mine = e.identity_pub_b64().unwrap();
        assert_eq!(e.judge("c", &Claim { user_id: "me", device_id: "my-dev", identity_b64: &mine }).await, Verdict::Verified);

        // The verified claim pinned alice's key: a later roster that swaps it is refused.
        seed(&e, "c", vec![dev("alice", "a1", "KNEW")]);
        assert!(matches!(e.judge("c", &claim("alice", "a1", "KNEW")).await, Verdict::Rejected(_)));
        // An evidence fetch that fails is Unavailable (leave it on the server), not Rejected.
        assert_eq!(e.judge("other-conv", &claim("alice", "a1", "KA")).await, Verdict::Unavailable);
    }

    #[test]
    fn queueing_a_message_needs_no_runtime_and_no_reentrant_lock() {
        // Regression: send_content read the device id while holding the store lock (deadlock).
        let e = engine();
        let id = e.send_text("c", "hello").unwrap();
        let m = e.with_store(|s| repo::message(s.conn(), &id)).unwrap().unwrap();
        assert_eq!((m.status.as_str(), m.author_device_id.as_deref()), ("pending", Some("my-dev")));
        assert_eq!(e.with_store(|s| repo::outbox_due(s.conn(), i64::MAX)).unwrap().len(), 1);
        let content: serde_json::Value = serde_json::from_str(&m.content_json).unwrap();
        assert_eq!(content["client_msg_id"], id.as_str());
    }
}
