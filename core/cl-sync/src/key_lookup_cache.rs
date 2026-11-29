//! The answers a key pull's checks got from the server, kept for a short while ACROSS pulls (signin-keys).
//!
//! Every envelope a pull installs needs its distributor's device list (`GET /servers/:sid/members/:uid/devices`) and, for a channel not
//! open to every member, its viewer list (`GET /servers/:sid/channels/:cid/viewers`, 20 per 10 s per account, shared with the account's
//! other devices). A pull already memoised them for its own duration (channel-blank); the next pull started from nothing. Owner, fresh
//! sign-in into a 42-channel server (prod, 2026-11-29): the holders answered every request within 1-8 s (~1 000 envelopes), but each pull
//! re-asked the same channels' viewers, ran into the bucket after about twenty of them, and stopped: one epoch per channel per pull, the
//! rest left on the server, the follow-up chain spent, "server latest #N, held none" a minute and a half later.
//!
//! Only ANSWERS are kept (never "could not ask"), for [`TTL_MS`] (desktop revalidates a channel's viewers at most every ~30 s). A kept
//! answer is only ever used to say YES: when it would refuse (a device not listed, a distributor not among the viewers) the caller asks
//! the server again, so a member or device that appeared since is never refused on a stale list. Sign-out clears it with the pacing state.
use std::collections::HashMap;

use serde_json::Value;

/// How long an answer is reused.
pub const TTL_MS: i64 = 30_000;

#[derive(Default)]
pub struct LookupCache {
    devices: HashMap<(String, String), (Value, i64)>,
    viewers: HashMap<(String, String), (Value, i64)>,
}

fn fresh(at: i64, now: i64) -> bool { now >= at && now - at < TTL_MS }

impl LookupCache {
    pub fn devices(&self, server_id: &str, user_id: &str, now: i64) -> Option<Value> {
        self.devices.get(&(server_id.to_owned(), user_id.to_owned())).filter(|(_, at)| fresh(*at, now)).map(|(v, _)| v.clone())
    }
    pub fn put_devices(&mut self, server_id: &str, user_id: &str, v: &Value, now: i64) {
        self.devices.insert((server_id.to_owned(), user_id.to_owned()), (v.clone(), now));
        self.prune(now);
    }
    pub fn viewers(&self, server_id: &str, channel_id: &str, now: i64) -> Option<Value> {
        self.viewers.get(&(server_id.to_owned(), channel_id.to_owned())).filter(|(_, at)| fresh(*at, now)).map(|(v, _)| v.clone())
    }
    pub fn put_viewers(&mut self, server_id: &str, channel_id: &str, v: &Value, now: i64) {
        self.viewers.insert((server_id.to_owned(), channel_id.to_owned()), (v.clone(), now));
        self.prune(now);
    }
    pub fn clear(&mut self) { self.devices.clear(); self.viewers.clear(); }
    fn prune(&mut self, now: i64) {
        if self.devices.len() + self.viewers.len() < 512 { return; }
        self.devices.retain(|_, (_, at)| fresh(*at, now));
        self.viewers.retain(|_, (_, at)| fresh(*at, now));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn answers_are_reused_for_the_ttl_only_and_per_server() {
        let mut c = LookupCache::default();
        c.put_viewers("s", "c", &json!({ "all": true }), 1_000);
        assert_eq!(c.viewers("s", "c", 1_000 + TTL_MS - 1), Some(json!({ "all": true })));
        assert_eq!(c.viewers("s", "c", 1_000 + TTL_MS), None, "expired");
        assert_eq!(c.viewers("other", "c", 1_001), None, "keyed by server too");
        assert_eq!(c.viewers("s", "c", 999), None, "a clock that went back is not 'fresh'");
        c.put_devices("s", "u", &json!([]), 5);
        assert!(c.devices("s", "u", 6).is_some());
        c.clear();
        assert!(c.devices("s", "u", 6).is_none());
    }
}
