//! Desktop's two "nobody holds this key" paths, ported 1:1 (owner decision 2026-11-19: server-channel keys behave exactly like
//! desktop's, no deliberate differences; this supersedes the earlier "fallback rotation is not ported" line of key-parity.md).
//!
//!  * **Fallback ("recovery") rotation** (`Dashboard.tsx attemptFallbackRotation` + the 75 s retry timer): a channel this device holds
//!    NO key for (a "gated" channel, never a stale one that holds an older epoch), that has been asked for for >= 10 minutes with
//!    nobody answering, is re-keyed at `server latest + 1` by this device so SENDING works again. History stays locked until an
//!    old-epoch holder returns. The epoch is recorded with `rotation_reason: 'recovery'`, arbitrated by the server like any mint
//!    (a holder that answered first wins; this device then discards its attempt and asks for the winner's), and, on a win, EVERY
//!    epoch this device holds is distributed to `recipient-devices` with reason `recovery`.
//!  * **Bootstrap mint** (`bootstrapAndDistributeChannelKey`): a channel nobody ever keyed (`latest_epoch` 0) is minted at epoch 1 by
//!    whoever opens it, or whose key request the API answers with `latest_epoch: 0`, never by a member who may not send.
//!
//! Mint on a COPY of the keyring, install only on a won claim (desktop installs first and discards on a lost claim; the outcome is the
//! same, and a lost claim never leaves a key a send could use). Only the primitives channel keys already use are involved.
use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

use cl_crypto::channel::keyring::key_fingerprint;
use cl_net::api::now_ms;
use serde_json::{json, Value};

use crate::engine::{Engine, EngineEvent};
use crate::key_rotation::{resolve_claim, ClaimOutcome};

/// Desktop `FALLBACK_ROTATION_AFTER_MS`: how long a gated channel waits for a holder before this device re-keys it.
pub const FALLBACK_ROTATION_AFTER_MS: i64 = 10 * 60 * 1000;

/// Desktop `pickJitterMs` (`utils/channelKeyDistribution.ts:275`): `500 + floor(random * 3000)` = 500..=3499 ms.
pub fn bootstrap_jitter_ms(r: f64) -> u64 { 500 + (r.clamp(0.0, 0.999_999_999) * 3000.0) as u64 }

fn rand01() -> f64 {
    (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0) % 1_000_000) as f64 / 1_000_000.0
}

/// Desktop `computeUnmintedChannels` + the active-channel condition at `Dashboard.tsx` 10900-10906: the open channel, if it carries
/// sender keys, the server says it was never minted (`latest_epoch` exactly 0), this device holds nothing, and the member may mint.
pub fn active_unminted_channel(channels: &[crate::key_prefetch::PrefetchChannel], active: Option<&str>, holds: &dyn Fn(&str) -> bool) -> Option<String> {
    let a = active?;
    channels.iter().find(|c| c.channel_id == a
        && crate::key_serve::carries_sender_keys(&c.kind) && c.latest_epoch == Some(0) && !holds(a)
        && crate::key_rotation::can_mint_channel_key(&c.kind, c.my_permissions.parse::<u64>().ok())).map(|c| c.channel_id.clone())
}

/// Whether the first unanswered ask of a gated channel is old enough (desktop `now - first >= FALLBACK_ROTATION_AFTER_MS`).
pub fn fallback_due(first_ask_at: Option<i64>, now: i64) -> bool {
    first_ask_at.is_some_and(|t| now - t >= FALLBACK_ROTATION_AFTER_MS)
}

/// What a recovery push carries: the minted epoch, nothing older (sec-crypto C-07).
pub fn recovery_epochs(held: &[u32], minted: u32) -> Vec<u32> {
    held.iter().copied().filter(|e| *e == minted).collect()
}

/// The listed devices a recovery push may go to: those whose (user, device) this phone has pinned to exactly the key the list shows.
/// A device with no pin, or a pin for another key, is left out (it can ask; it is not pushed a key on the server's say-so).
pub fn recovery_recipients(devices: &[Value], pin_of: &dyn Fn(&str, &str) -> Option<String>) -> Vec<Value> {
    devices.iter().filter(|d| {
        let (Some(u), Some(dev), Some(key)) = (d.get("user_id").and_then(Value::as_str), d.get("device_id").and_then(Value::as_str), d.get("identity_pub_b64").and_then(Value::as_str)) else { return false };
        pin_of(u, dev).as_deref() == Some(key)
    }).cloned().collect()
}

/// The epoch a fallback rotation mints: one past the server's latest (desktop `serverLatest + 1`).
pub fn fallback_epoch(server_latest: i64) -> Option<u32> {
    let next = server_latest.checked_add(1)?;
    (1..=1_000_000).contains(&next).then_some(next as u32)
}

fn in_flight() -> &'static Mutex<HashSet<(usize, String)>> {
    static M: OnceLock<Mutex<HashSet<(usize, String)>>> = OnceLock::new();
    M.get_or_init(Default::default)
}

struct Slot((usize, String));
impl Slot {
    fn take(engine: usize, channel: &str) -> Option<Slot> {
        in_flight().lock().unwrap_or_else(|e| e.into_inner()).insert((engine, channel.to_owned())).then(|| Slot((engine, channel.to_owned())))
    }
}
impl Drop for Slot { fn drop(&mut self) { in_flight().lock().unwrap_or_else(|e| e.into_inner()).remove(&self.0); } }

impl Engine {
    /// Desktop `mayMintChannelKey`: unknown channel / permissions -> true (the server stays the authority).
    pub(crate) fn may_mint_channel_key(&self, server_id: &str, channel_id: &str) -> bool {
        let Some(ch) = self.server_layout(server_id).and_then(|l| l.channels.into_iter().find(|c| c.channel_id == channel_id)) else { return true };
        crate::key_rotation::can_mint_channel_key(&ch.kind, ch.my_permissions.parse::<u64>().ok())
    }

    /// First unanswered ask of a channel (desktop `firstKeyRequestTimeRef`): set once, cleared when a key is held.
    pub(crate) fn note_first_key_ask(&self, channel_id: &str) {
        self.first_key_ask.lock().unwrap().entry(channel_id.to_owned()).or_insert_with(now_ms);
    }
    pub(crate) fn clear_first_key_ask(&self, channel_id: &str) { self.first_key_ask.lock().unwrap().remove(channel_id); }
    pub(crate) fn first_key_ask_at(&self, channel_id: &str) -> Option<i64> { self.first_key_ask.lock().unwrap().get(channel_id).copied() }

    /// The keyless (gated) minted channels of a server this device may hold a key of, from the cached layout.
    pub(crate) fn keyless_minted_channels(&self, server_id: &str) -> Vec<String> {
        self.server_layout(server_id).map(|l| l.channels.into_iter().filter(|c| {
            crate::key_serve::carries_sender_keys(&c.kind) && c.latest_epoch > 0
                && crate::key_prefetch::may_hold_channel_key(&c.kind, &c.my_permissions)
                && self.keyring(&c.channel_id).latest_epoch(&c.channel_id).is_none()
        }).map(|c| c.channel_id).collect()).unwrap_or_default()
    }

    /// The 75 s retry timer's recovery half (desktop: `for cid of gated: first >= 10 min -> attemptFallbackRotation`).
    pub(crate) async fn fallback_rotation_sweep(&self, server_id: &str) {
        let keyless: HashSet<String> = self.keyless_minted_channels(server_id).into_iter().collect();
        let known: Vec<String> = self.first_key_ask.lock().unwrap().keys().cloned().collect();
        for cid in known {
            // Held now (a key arrived by any route): nothing to recover.
            if self.keyring(&cid).latest_epoch(&cid).is_some() { self.clear_first_key_ask(&cid); continue; }
            if !keyless.contains(&cid) || !fallback_due(self.first_key_ask_at(&cid), now_ms()) { continue; }
            self.attempt_fallback_rotation(server_id, &cid).await;
        }
    }

    /// Desktop `attemptFallbackRotation`. Quiet on every failure (a later 75 s tick tries again).
    pub(crate) async fn attempt_fallback_rotation(&self, server_id: &str, channel_id: &str) -> bool {
        let Some(_slot) = Slot::take(self as *const Engine as usize, channel_id) else { return false };
        if !self.may_mint_channel_key(server_id, channel_id) { return false; }
        // A key arrived while we waited for the slot: nothing to recover.
        if self.keyring(channel_id).latest_epoch(channel_id).is_some() { return false; }
        let Ok(server_latest) = self.registered_epoch_checked(channel_id).await else { return false };
        let Some(target) = fallback_epoch(server_latest.unwrap_or(0)) else { return false };
        let mut copy = self.keyring(channel_id);
        let Ok(mut minted) = copy.rotate(channel_id, Some(target), now_ms()) else { return false };
        let Some(key) = copy.key(channel_id, minted.epoch) else { return false };
        let fp = key_fingerprint(&key);
        drop(copy);
        let claim: Option<Value> = self.api.request(cl_net::reqwest::Method::POST, &format!("/channels/{channel_id}/epoch"),
            Some(&json!({ "epoch": minted.epoch, "fingerprint_b64": fp, "rotation_reason": "recovery" })), true).await.ok();
        let outcome = resolve_claim(claim.as_ref(), &fp);
        let mut key_b64 = std::mem::take(&mut minted.key_b64);
        match outcome {
            ClaimOutcome::Failed => { zeroize::Zeroize::zeroize(&mut key_b64); return false; }
            ClaimOutcome::Lost => {
                // A holder answered first: its epoch is the truth. Discard the attempt (never installed) and ask for the winner's.
                zeroize::Zeroize::zeroize(&mut key_b64);
                let _ = self.request_channel_keys_forced(server_id, channel_id, &[minted.epoch]).await;
                return false;
            }
            ClaimOutcome::Won => {}
        }
        let (epoch, rotates_at) = (i64::from(minted.epoch), minted.rotates_at.clone());
        let saved = self.update_keyring(channel_id, |kr| kr.set(channel_id, epoch, &key_b64, &rotates_at, None).is_ok());
        zeroize::Zeroize::zeroize(&mut key_b64);
        if !matches!(saved, Ok(true)) { return false; }
        // Won: no holder is needed any more for sending.
        self.clear_first_key_ask(channel_id);
        crate::key_wait::clear_waiting(channel_id);
        crate::key_wait_pane::note_channel_key_received(channel_id, now_ms());
        crate::key_wait_pane::note_newest_key_pending(channel_id, false);
        self.emit(EngineEvent::ChannelKeysChanged(vec![channel_id.to_owned()]));
        // Every epoch held (desktop `listChannelEpochs`), to every recipient device, reason `recovery`.
        // sec-crypto C-07: the recovery push is only ever the epoch MINTED here (never a history of older epochs, whatever the
        // keyring holds by then) and only to devices this phone already authenticated (a pin that matches the listed key). Anyone
        // else asks, and `key_serve` answers a requester it has judged individually. The server-supplied list alone decides nothing.
        let epochs = recovery_epochs(&self.held_epochs(channel_id), minted.epoch);
        if let Ok(devices) = self.api.request::<Value>(cl_net::reqwest::Method::GET, &format!("/servers/{server_id}/channels/{channel_id}/recipient-devices"), None::<&()>, true).await {
            let all = devices.as_array().map(|a| a.as_slice()).unwrap_or(&[]);
            let pins = |u: &str, d: &str| self.with_store(|s| cl_store::repo::pin(s.conn(), u, d)).ok().flatten();
            let trusted = recovery_recipients(all, &pins);
            let _ = self.distribute_channel_keys(server_id, channel_id, &epochs, &trusted, "recovery").await;
        }
        true
    }

    /// Desktop `bootstrapAndDistributeChannelKey` entry: a channel that was never minted (opened, or a key request answered
    /// `latest_epoch: 0`) is minted here, unless this member may not record an epoch. One in flight per channel.
    pub(crate) async fn bootstrap_channel_key(&self, server_id: &str, channel_id: &str) {
        let Some(_slot) = Slot::take(self as *const Engine as usize, &format!("boot:{channel_id}")) else { return };
        if self.keyring(channel_id).latest_epoch(channel_id).is_some() || !self.may_mint_channel_key(server_id, channel_id) { return; }
        let _ = self.mint_first_channel_key(server_id, channel_id).await;
    }

    /// Desktop `requestMissingChannelKeys` self-heal (`Dashboard.tsx` 10916-10925): the sweep finds the OPEN channel never minted
    /// (server `latest_epoch` 0, nothing held here, member may mint) and mints it after `pickJitterMs()`, so several members
    /// with it open at once do not all mint in the same instant. Nothing is re-checked after the wait except what
    /// `bootstrap_channel_key` itself checks (one in flight, a key held now, `may_mint_channel_key` read live) and what
    /// `sending_key` re-reads (the server's registered epoch): a key another device recorded meanwhile means ask, not mint.
    pub(crate) fn spawn_jittered_bootstrap(&self, server_id: &str, channel_id: &str) {
        let (e, s, c) = (self.arc(), server_id.to_owned(), channel_id.to_owned());
        let delay = bootstrap_jitter_ms(rand01());
        // Desktop `Dashboard.tsx:10907-10914`: the sweep sets `awaitingChannelKeys[active]` for this channel BEFORE the jitter
        // timer, so the composer is greyed through the wait; only a held key clears it.
        crate::key_wait::mark_waiting(channel_id);
        self.emit(EngineEvent::MessagesChanged(vec![channel_id.to_owned()]));
        tokio::spawn(async move { e.bootstrap_after(&s, &c, delay).await });
    }

    pub(crate) async fn bootstrap_after(&self, server_id: &str, channel_id: &str, delay_ms: u64) {
        tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
        self.bootstrap_channel_key(server_id, channel_id).await;
    }

    pub(crate) fn spawn_bootstrap_channel_key(&self, server_id: &str, channel_id: &str) {
        let (e, s, c) = (self.arc(), server_id.to_owned(), channel_id.to_owned());
        tokio::spawn(async move { e.bootstrap_channel_key(&s, &c).await });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn due_exactly_ten_minutes_after_the_first_ask() {
        let t = 1_000_000;
        assert!(!fallback_due(None, t));
        assert!(!fallback_due(Some(t - FALLBACK_ROTATION_AFTER_MS + 1), t));
        assert!(fallback_due(Some(t - FALLBACK_ROTATION_AFTER_MS), t), "boundary: exactly 10 min");
        assert_eq!(FALLBACK_ROTATION_AFTER_MS, 600_000);
    }

    #[test]
    fn recovery_pushes_only_the_minted_epoch_to_pinned_devices_with_the_listed_key() {
        assert_eq!(recovery_epochs(&[1, 2, 5], 5), vec![5], "never the older epochs");
        assert!(recovery_epochs(&[1, 2], 5).is_empty());
        let devs = vec![
            json!({ "user_id": "u1", "device_id": "d1", "identity_pub_b64": "K1" }),
            json!({ "user_id": "u2", "device_id": "d2", "identity_pub_b64": "SERVER_ADDED" }),
            json!({ "user_id": "u3", "device_id": "d3", "identity_pub_b64": "K3" }),
            json!({ "user_id": "u4", "device_id": "d4" }),
        ];
        let pins = |u: &str, d: &str| match (u, d) { ("u1", "d1") => Some("K1".to_owned()), ("u3", "d3") => Some("OTHER".to_owned()), _ => None };
        let got = recovery_recipients(&devs, &pins);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0]["device_id"], "d1", "unpinned, key-swapped and keyless devices get nothing");
    }

    #[test]
    fn the_recovery_epoch_is_one_past_the_servers_latest_and_bounded() {
        assert_eq!(fallback_epoch(0), Some(1));
        assert_eq!(fallback_epoch(4), Some(5));
        assert_eq!(fallback_epoch(1_000_000), None, "epoch ceiling");
        assert_eq!(fallback_epoch(-3), None);
    }
}
