//! Channel-key lifecycle extras (desktop `refreshProtectedEpochs` / RC-10 / `decideGapReask`):
//! `GET /servers/:sid/pinned-epochs` names the `(channel, epoch)` pairs an active pin references. A
//! pinned message is only readable if this device holds (or can get) that epoch's key, so every
//! pinned epoch we do NOT hold is asked for from the holders — with a back-off, so an epoch nobody
//! keeps any more is not re-asked on every open. Metadata only: no keys or ciphertext travel here.
use std::collections::{BTreeMap, BTreeSet};

use cl_net::api::now_ms;
use cl_net::reqwest::Method;
use cl_store::repo;
use serde_json::Value;

use crate::engine::{Engine, EngineEvent};

/// Don't re-fetch a server's pinned epochs more often than hourly (desktop: on open + hourly).
pub const PINNED_CHECK_MS: i64 = 60 * 60 * 1000;
/// Don't re-ask for the same channel's missing pinned epochs more often than this.
pub const PINNED_ASK_BACKOFF_MS: i64 = 10 * 60 * 1000;

/// `[{channel_id, epoch}]` → channel → sorted unique epochs.
pub fn parse_pinned_epochs(v: &Value) -> BTreeMap<String, BTreeSet<u32>> {
    let mut out: BTreeMap<String, BTreeSet<u32>> = BTreeMap::new();
    for p in v.as_array().into_iter().flatten() {
        let (Some(c), Some(e)) = (p.get("channel_id").and_then(Value::as_str), p.get("epoch").and_then(Value::as_u64)) else { continue };
        if (1..=1_000_000).contains(&e) { out.entry(c.to_owned()).or_default().insert(e as u32); }
    }
    out
}

/// The pinned epochs this device does not hold (`computeEpochsToDistribute`'s `unservable`, per channel).
pub fn missing_pinned(pinned: &BTreeMap<String, BTreeSet<u32>>, held: impl Fn(&str) -> Vec<u32>) -> BTreeMap<String, Vec<u32>> {
    pinned.iter().filter_map(|(c, eps)| {
        let h = held(c);
        let miss: Vec<u32> = eps.iter().copied().filter(|e| !h.contains(e)).collect();
        (!miss.is_empty()).then(|| (c.clone(), miss))
    }).collect()
}

fn checked_key(server_id: &str) -> String { format!("pinned_epochs_checked:{server_id}") }
fn asked_key(channel_id: &str) -> String { format!("pinned_epochs_asked:{channel_id}") }
pub fn protected_key(server_id: &str) -> String { format!("protected_epochs:{server_id}") }

impl Engine {
    /// The protected (pinned) epochs last fetched for a server, per channel.
    pub fn protected_epochs(&self, server_id: &str) -> BTreeMap<String, BTreeSet<u32>> {
        self.with_read(|s| repo::meta_get(s.conn(), &protected_key(server_id))).ok().flatten()
            .and_then(|raw| serde_json::from_str(&raw).ok()).unwrap_or_default()
    }

    /// Fetch + remember the pinned epochs, and ask the holders for any this device lacks. `force`
    /// skips the hourly gate. 404 (an API without the route) just means nothing is protected.
    /// Returns the `(channel, missing epochs)` it asked about.
    pub async fn refresh_protected_epochs(&self, server_id: &str, force: bool) -> BTreeMap<String, Vec<u32>> {
        let now = now_ms();
        if !force {
            let last = self.with_store(|s| repo::meta_get(s.conn(), &checked_key(server_id))).ok().flatten().and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
            if now - last < PINNED_CHECK_MS { return BTreeMap::new(); }
        }
        let Ok(v) = self.api.request::<Value>(Method::GET, &format!("/servers/{server_id}/pinned-epochs"), None::<&()>, true).await else { return BTreeMap::new() };
        let _ = self.with_store(|s| repo::meta_set(s.conn(), &checked_key(server_id), &now.to_string()));
        let pinned = parse_pinned_epochs(&v);
        if let Ok(j) = serde_json::to_string(&pinned) { let _ = self.with_store(|s| repo::meta_set(s.conn(), &protected_key(server_id), &j)); }
        let missing = missing_pinned(&pinned, |c| self.held_epochs(c));
        for (channel_id, epochs) in &missing {
            let last = self.with_store(|s| repo::meta_get(s.conn(), &asked_key(channel_id))).ok().flatten().and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
            if now - last < PINNED_ASK_BACKOFF_MS { continue; }
            let _ = self.with_store(|s| repo::meta_set(s.conn(), &asked_key(channel_id), &now.to_string()));
            let _ = self.request_channel_keys(server_id, channel_id, epochs).await;
            self.emit(EngineEvent::Diagnostic(format!("pinned epochs {channel_id}: asked holders for {epochs:?}")));
        }
        missing
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_dedups_and_drops_garbage() {
        let v = json!([{"channel_id": "c1", "epoch": 2}, {"channel_id": "c1", "epoch": 2}, {"channel_id": "c1", "epoch": 1}, {"channel_id": "c2", "epoch": 0}, {"epoch": 3}, {"channel_id": "c3", "epoch": "x"}]);
        let p = parse_pinned_epochs(&v);
        assert_eq!(p.get("c1").unwrap().iter().copied().collect::<Vec<_>>(), [1, 2]);
        assert!(!p.contains_key("c2") && !p.contains_key("c3"));
        assert!(parse_pinned_epochs(&json!({"message": "Not Found"})).is_empty());
    }

    #[test]
    fn missing_is_pinned_minus_held() {
        let pinned = parse_pinned_epochs(&json!([{"channel_id": "a", "epoch": 1}, {"channel_id": "a", "epoch": 3}, {"channel_id": "b", "epoch": 2}]));
        let m = missing_pinned(&pinned, |c| if c == "a" { vec![1, 2] } else { vec![2] });
        assert_eq!(m.get("a"), Some(&vec![3]));
        assert!(!m.contains_key("b"));
    }
}
