//! sec-crypto C-02: who wrote a server-channel message. The row's `sender_user_id` / `sender_device_id` / `sender_identity_pub_b64`
//! are all server-supplied and the Ed25519 signature is verified against that same server-named key, so on its own it proves only
//! "someone holding the channel key signed this with the key the server named". DMs add `authorship::judge` (the roster must list
//! that device with exactly that key); channels had only the TOFU pin check, which does nothing for a sender never seen before.
//!
//! This is the channel equivalent, on the member-devices route the key-distributor attribution already uses
//! (`GET /servers/:sid/members/:uid/devices`):
//!  * the directory lists that device with that key -> `Listed` (pinned, like a distributor, so later pages do not ask again);
//!  * the directory lists that device with ANOTHER key -> `Contradicted`: the row is dropped like a pin mismatch;
//!  * the device is not listed (an old reinstalled device, a member who left) or the directory could not be asked -> `Unchecked`:
//!    accepted as before, because rejecting would blank the history of every contact who ever reinstalled. Counted in a
//!    content-free diagnostic. The strict mode (also refuse an unlisted key) needs a placeholder UI + a desktop decision: see
//!    docs/plans/sec-crypto-protocol.md.
//! Cost: at most `MAX_LOOKUPS` requests per page, one per distinct unpinned sender, answered from `memo`; an `Unchecked` answer is
//! remembered for 10 minutes so a page of the same stranger does not ask twice. Pinned senders cost nothing.
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::engine::Engine;

pub(crate) const MAX_LOOKUPS: usize = 8;
const UNCHECKED_TTL: Duration = Duration::from_secs(600);

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(crate) enum ChannelAuthor { Listed, Contradicted, Unchecked }

/// Pure verdict over one member's device list (`[{device_id, identity_pub_b64}]`).
pub(crate) fn classify(devices: &Value, device_id: &str, identity_b64: &str) -> ChannelAuthor {
    for d in devices.as_array().into_iter().flatten() {
        if d.get("device_id").and_then(Value::as_str) == Some(device_id) {
            return if d.get("identity_pub_b64").and_then(Value::as_str) == Some(identity_b64) { ChannelAuthor::Listed } else { ChannelAuthor::Contradicted };
        }
    }
    ChannelAuthor::Unchecked
}

fn unchecked_cache() -> &'static Mutex<HashMap<String, Instant>> {
    static C: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    C.get_or_init(Default::default)
}

/// Per-page memo of member device lists (`None` = could not be asked).
#[derive(Default)]
pub(crate) struct AuthorMemo { devices: HashMap<String, Option<Value>>, pub(crate) unchecked: u32 }

impl Engine {
    pub(crate) async fn judge_channel_sender(&self, server_id: &str, user_id: &str, device_id: &str, identity_b64: &str, memo: &mut AuthorMemo) -> ChannelAuthor {
        let ck = format!("{server_id}|{user_id}|{device_id}|{identity_b64}");
        if let Some(at) = unchecked_cache().lock().unwrap().get(&ck) { if at.elapsed() < UNCHECKED_TTL { memo.unchecked += 1; return ChannelAuthor::Unchecked; } }
        if !memo.devices.contains_key(user_id) {
            if memo.devices.len() >= MAX_LOOKUPS { memo.unchecked += 1; return ChannelAuthor::Unchecked; }
            let got = match self.api.request::<Value>(cl_net::reqwest::Method::GET, &format!("/servers/{server_id}/members/{user_id}/devices"), None::<&()>, true).await {
                Ok(v) => Some(v),
                Err(e) => { self.cooldown_note_error(&e); None }
            };
            memo.devices.insert(user_id.to_owned(), got);
        }
        let verdict = match &memo.devices[user_id] { Some(v) => classify(v, device_id, identity_b64), None => ChannelAuthor::Unchecked };
        match verdict {
            ChannelAuthor::Listed => { let _ = self.with_store(|s| cl_store::repo::set_pin(s.conn(), user_id, device_id, identity_b64, cl_net::api::now_ms())); }
            ChannelAuthor::Unchecked => {
                memo.unchecked += 1;
                let mut c = unchecked_cache().lock().unwrap();
                if c.len() >= 512 { c.clear(); }
                c.insert(ck, Instant::now());
            }
            ChannelAuthor::Contradicted => {}
        }
        verdict
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn listed_contradicted_and_unlisted() {
        let l = json!([{ "device_id": "d1", "identity_pub_b64": "K1" }, { "device_id": "d2", "identity_pub_b64": "K2" }]);
        assert_eq!(classify(&l, "d1", "K1"), ChannelAuthor::Listed);
        assert_eq!(classify(&l, "d1", "MALLORY"), ChannelAuthor::Contradicted, "another member's key under Alice's device id");
        assert_eq!(classify(&l, "d9", "K1"), ChannelAuthor::Unchecked, "an unlisted device is not rejected (history of reinstalled contacts)");
        assert_eq!(classify(&json!({}), "d1", "K1"), ChannelAuthor::Unchecked);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_directory_decides_for_a_sender_never_seen_before_and_listed_ones_are_pinned() {
        use std::sync::{Arc, Mutex};
        let log = Arc::new(Mutex::new(vec![]));
        let port = crate::key_pacing::tests::serve(log.clone(), |m, p, _| match (m, p) {
            ("GET", p) if p.contains("/members/alice/devices") => (200, json!([{ "device_id": "a1", "identity_pub_b64": "KA" }]).to_string()),
            _ => (200, "{}".into()),
        }).await;
        let dir = tempfile::tempdir().unwrap();
        let e = crate::key_owed::tests::open_at(port, &dir.path().join("v.db"));
        let mut memo = AuthorMemo::default();
        // The server relabels Mallory's message as Alice's device: contradicted, not pinned.
        assert_eq!(e.judge_channel_sender("s1", "alice", "a1", "MALLORY", &mut memo).await, ChannelAuthor::Contradicted);
        assert!(e.with_store(|s| cl_store::repo::pin(s.conn(), "alice", "a1")).unwrap().is_none());
        // The genuine row: listed, and pinned so the next page needs no request.
        assert_eq!(e.judge_channel_sender("s1", "alice", "a1", "KA", &mut memo).await, ChannelAuthor::Listed);
        assert_eq!(e.with_store(|s| cl_store::repo::pin(s.conn(), "alice", "a1")).unwrap().as_deref(), Some("KA"));
        assert_eq!(log.lock().unwrap().iter().filter(|l| l.contains("/members/alice/devices")).count(), 1, "one lookup per sender per page");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn lookups_per_page_are_bounded() {
        let dir = tempfile::tempdir().unwrap();
        let e = crate::key_owed::tests::open_at(1, &dir.path().join("v.db")); // nothing listens: every ask fails
        let mut memo = AuthorMemo::default();
        for i in 0..(MAX_LOOKUPS + 3) { assert_eq!(e.judge_channel_sender("s1", &format!("u{i}"), "d", "K", &mut memo).await, ChannelAuthor::Unchecked); }
        assert!(memo.devices.len() <= MAX_LOOKUPS);
    }
}
