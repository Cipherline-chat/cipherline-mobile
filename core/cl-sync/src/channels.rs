//! Server channel E2EE, stage 2 (docs/inventory/servers.md): channel keys IN.
//!
//! Desktop Dashboard ~9700–10070 (`pullChannelKeys`): pull this device's pending key envelopes,
//! install newest epoch first, attribute every distributor, validate, store, ACK in batches of
//! 200 (a REPLAY still ACKs, and re-asks when the epoch is not held), and file a key request
//! for gaps.
use std::collections::HashMap;
use std::sync::atomic::Ordering;

use cl_crypto::channel::keyring::{key_fingerprint, parse_key_b64, ChannelKeyring, SetKeyResult};
use cl_crypto::envelope::{self, EnvelopeError};
use cl_net::api::now_ms;
use cl_store::repo;
use serde_json::{json, Value};

use crate::engine::{Engine, EngineEvent};
use crate::{Result, SyncError};

const MAX_CHANNEL_EPOCH: i64 = 1_000_000;
const ACK_BATCH: usize = 200;

fn keyring_key(channel_id: &str) -> String {
    format!("channel_keys:{channel_id}")
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct KeyPullOutcome {
    pub installed: u32,
    pub acked: u32,
    pub rejected: u32,
    /// Envelopes left on the server because a check they need could not be answered (offline / 5xx / 429): retried, never judged.
    pub deferred: u32,
}

/// A distributor check that could not be answered is not a verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Judged { No(&'static str), Unknown }

/// Pauses before the follow-up pulls of an envelope that had to wait (missed-on-reconnect). Bounded: after these the ordinary
/// timers (75 s keyless retry, 5-minute tick, foreground nudge) pull again anyway, and the envelope is still on the server.
pub(crate) const DEFERRED_PULL_RETRY_MS: [u64; 4] = [4_000, 15_000, 45_000, 120_000];

/// The most follow-up pulls one chain makes while each keeps installing part of a big backlog (a 42-channel server with every epoch
/// asked for is ~1 000 envelopes; with the lookups kept across pulls a round installs every channel whose checks are answered).
pub(crate) const DEFERRED_PULL_MAX_ROUNDS: u32 = 40;

/// Did a follow-up pull settle anything (installed, refused or acknowledged an envelope)? A round that only deferred is no progress.
pub(crate) fn deferred_round_progressed(o: &KeyPullOutcome) -> bool { o.installed + o.rejected + o.acked > 0 }

/// Most epochs ONE key request may pull (newest first).
pub(crate) const MAX_EPOCHS_PER_REQUEST: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq)]
enum ViewersAnswer { All, Some(Vec<String>), Unknown }

fn viewers_answer(v: &Value) -> ViewersAnswer {
    if v.get("all").and_then(Value::as_bool) == Some(true) { return ViewersAnswer::All; }
    ViewersAnswer::Some(v.get("user_ids").and_then(Value::as_array).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect()).unwrap_or_default())
}

/// What one key pull has already asked the server (channel-blank). Every envelope used to repeat its distributor's device list,
/// its channel's viewers and the epoch registry: a fresh sign-in pulling a few hundred envelopes made a few hundred calls, hit
/// the per-user rate limit, and every envelope after that was deferred (`[E2EE:UNANSWERED] distributor lookup`, twenty a second
/// in the owner's report) while the thread stayed blank. `Err(true)` = could not be answered (offline / 5xx / 429).
#[derive(Default)]
pub(crate) struct PullLookups {
    devices: HashMap<String, std::result::Result<Value, bool>>,
    viewers: HashMap<String, std::result::Result<Value, bool>>,
    registry: HashMap<String, std::result::Result<Option<i64>, ()>>,
    /// A check could not be answered in this pull: no further request goes to a server that just said "not now". signin-keys: the
    /// envelopes whose checks ARE answered (memoised in this pull, or kept from an earlier one) still install; only those that would
    /// need a new request wait for the follow-up pull. (It used to stop the whole pull: one epoch per channel per pull on a big server.)
    pub(crate) unanswered: bool,
    /// Entries of `devices` / `viewers` that came from [`crate::key_lookup_cache`] (an earlier pull): good for a yes, re-asked before a no.
    from_cache: std::collections::HashSet<String>,
}

impl Engine {
    /// The stored keyring for one channel (keys live only in the encrypted store).
    pub(crate) fn keyring(&self, channel_id: &str) -> ChannelKeyring {
        let mut kr = ChannelKeyring::new();
        if let Ok(Some(json)) = self.with_store(|s| repo::meta_get(s.conn(), &keyring_key(channel_id))) {
            let json = zeroize::Zeroizing::new(json); // the stored form carries every key as hex
            kr.load_json(channel_id, &json);
        }
        kr
    }

    pub(crate) fn save_keyring(&self, channel_id: &str, kr: &ChannelKeyring) -> Result<()> {
        let json = zeroize::Zeroizing::new(kr.to_json(channel_id));
        Ok(self.with_store(|s| repo::meta_set(s.conn(), &keyring_key(channel_id), &json))?)
    }

    /// The epochs this device holds for a channel.
    pub fn held_epochs(&self, channel_id: &str) -> Vec<u32> {
        self.keyring(channel_id).epochs(channel_id)
    }

    /// Is `user_id`'s device `device_id` a member of the server with this identity key? (The
    /// distributor attribution desktop does with pinAndDetect + the member roster.)
    pub(crate) async fn attribute_distributor(&self, server_id: &str, user_id: &str, device_id: &str, identity_b64: &str) -> std::result::Result<(), &'static str> {
        match self.attribute_distributor_checked(server_id, user_id, device_id, identity_b64).await {
            Ok(()) => Ok(()),
            Err(Judged::No(why)) => Err(why),
            Err(Judged::Unknown) => Err("distributor could not be checked (no answer)"),
        }
    }

    /// `attribute_distributor` that tells "the server said no" from "the server could not be asked" (offline, timeout, 5xx, 429):
    /// the second must never be read as a verdict (missed-on-reconnect: a key envelope opened in the first seconds after a link came
    /// back was rejected AND acked on a failed lookup, so the server deleted the only copy).
    pub(crate) async fn attribute_distributor_checked(&self, server_id: &str, user_id: &str, device_id: &str, identity_b64: &str) -> std::result::Result<(), Judged> {
        self.attribute_distributor_memo(server_id, user_id, device_id, identity_b64, &mut PullLookups::default()).await
    }

    /// [`Self::attribute_distributor_checked`] reading the member's device list through `memo`: ONE
    /// `GET /servers/:sid/members/:uid/devices` per distributor per pull, not one per envelope (channel-blank: a fresh phone
    /// pulling a few hundred envelopes made a few hundred calls, ran into the route's per-user limit, and every envelope after
    /// that was deferred, so its channels sat blank).
    async fn attribute_distributor_memo(&self, server_id: &str, user_id: &str, device_id: &str, identity_b64: &str, memo: &mut PullLookups) -> std::result::Result<(), Judged> {
        if let Some(pinned) = self.with_store(|s| repo::pin(s.conn(), user_id, device_id)).ok().flatten() {
            if pinned != identity_b64 {
                return Err(Judged::No("identity key differs from the pinned key"));
            }
        }
        let listed = |v: &Value| v.as_array().into_iter().flatten().any(|d| {
            d.get("device_id").and_then(Value::as_str) == Some(device_id) && d.get("identity_pub_b64").and_then(Value::as_str) == Some(identity_b64)
        });
        let memo_key = format!("d:{user_id}");
        if !memo.devices.contains_key(user_id) {
            if let Some(v) = self.pacing().lock().unwrap_or_else(|e| e.into_inner()).lookups.devices(server_id, user_id, now_ms()) {
                memo.devices.insert(user_id.to_owned(), Ok(v));
                memo.from_cache.insert(memo_key.clone());
            }
        }
        // A kept list that does not name this device is not a verdict: ask the server (the device may be new since).
        let stale_no = memo.from_cache.contains(&memo_key) && matches!(&memo.devices.get(user_id), Some(Ok(v)) if !listed(v));
        if !memo.devices.contains_key(user_id) || stale_no {
            if memo.unanswered { return Err(Judged::Unknown); }
            let got = match self.api.request::<Value>(cl_net::reqwest::Method::GET, &format!("/servers/{server_id}/members/{user_id}/devices"), None::<&()>, true).await {
                Ok(v) => { self.pacing().lock().unwrap_or_else(|e| e.into_inner()).lookups.put_devices(server_id, user_id, &v, now_ms()); Ok(v) }
                Err(e) => { self.cooldown_note_error(&e); Err(e.is_transient()) }
            };
            memo.from_cache.remove(&memo_key);
            memo.devices.insert(user_id.to_owned(), got);
        }
        let devices = match &memo.devices[user_id] {
            Ok(v) => v,
            Err(true) => return Err(Judged::Unknown),
            Err(false) => return Err(Judged::No("distributor is not a member of this server")),
        };
        if !listed(devices) {
            return Err(Judged::No("distributor device is not listed with that key"));
        }
        let _ = self.with_store(|s| repo::set_pin(s.conn(), user_id, device_id, identity_b64, now_ms()));
        Ok(())
    }

    /// Desktop judgeKeyDistributor: for a restricted channel the distributor must be a viewer.
    pub(crate) async fn distributor_can_view(&self, server_id: &str, channel_id: &str, user_id: &str) -> bool {
        self.distributor_can_view_checked(server_id, channel_id, user_id).await.unwrap_or(false)
    }

    /// `None` = the viewers could not be read right now (transient), not "no".
    pub(crate) async fn distributor_can_view_checked(&self, server_id: &str, channel_id: &str, user_id: &str) -> Option<bool> {
        self.distributor_can_view_memo(server_id, channel_id, user_id, &mut PullLookups::default()).await
    }

    /// The same, with the channel's viewer list read once per pull (`memo`).
    async fn distributor_can_view_memo(&self, server_id: &str, channel_id: &str, user_id: &str, memo: &mut PullLookups) -> Option<bool> {
        let scope = self.server_layout(server_id).and_then(|l| l.channels.into_iter().find(|c| c.channel_id == channel_id)).map(|c| c.view_scope);
        if scope.as_deref() == Some("all") {
            return Some(true);
        }
        let can = |v: &Value| v.get("all").and_then(Value::as_bool) == Some(true)
            || v.get("user_ids").and_then(Value::as_array).is_some_and(|a| a.iter().any(|x| x.as_str() == Some(user_id)));
        let memo_key = format!("v:{channel_id}");
        if !memo.viewers.contains_key(channel_id) {
            if let Some(v) = self.pacing().lock().unwrap_or_else(|e| e.into_inner()).lookups.viewers(server_id, channel_id, now_ms()) {
                memo.viewers.insert(channel_id.to_owned(), Ok(v));
                memo.from_cache.insert(memo_key.clone());
            }
        }
        // A kept list without this distributor is re-asked before it refuses anything.
        let stale_no = memo.from_cache.contains(&memo_key) && matches!(&memo.viewers.get(channel_id), Some(Ok(v)) if !can(v));
        if !memo.viewers.contains_key(channel_id) || stale_no {
            if memo.unanswered { return None; }
            let got = match self.api.request::<Value>(cl_net::reqwest::Method::GET, &format!("/servers/{server_id}/channels/{channel_id}/viewers"), None::<&()>, true).await {
                Ok(v) => { self.pacing().lock().unwrap_or_else(|e| e.into_inner()).lookups.put_viewers(server_id, channel_id, &v, now_ms()); Ok(v) }
                Err(e) => { self.cooldown_note_error(&e); Err(e.is_transient()) }
            };
            memo.from_cache.remove(&memo_key);
            memo.viewers.insert(channel_id.to_owned(), got);
        }
        let v = match &memo.viewers[channel_id] {
            Ok(v) => v,
            Err(true) => return None,
            Err(false) => return Some(false),
        };
        Some(can(v))
    }

    /// `GET /channels/:cid/epoch` — the server's registered latest epoch.
    pub(crate) async fn registered_epoch(&self, channel_id: &str) -> Option<i64> {
        self.registered_epoch_checked(channel_id).await.ok().flatten()
    }

    /// `Err(())` = could not be read right now (transient); `Ok(None)` = the server named no epoch.
    pub(crate) async fn registered_epoch_checked(&self, channel_id: &str) -> std::result::Result<Option<i64>, ()> {
        match self.api.request::<Value>(cl_net::reqwest::Method::GET, &format!("/channels/{channel_id}/epoch"), None::<&()>, true).await {
            Ok(v) => Ok(v.get("epoch").and_then(Value::as_i64)),
            Err(e) if e.is_transient() => { self.cooldown_note_error(&e); Err(()) }
            Err(_) => Ok(None),
        }
    }

    /// `GET /servers/:sid/key-epochs` — the arbitrated fingerprint for an epoch with a conflict.
    /// `Err(())` = the registry could not be read right now (transient).
    async fn arbitrated_fingerprint(&self, server_id: &str, channel_id: &str, epoch: i64) -> std::result::Result<Option<String>, ()> {
        let v: Value = match self.api.request(cl_net::reqwest::Method::GET, &format!("/servers/{server_id}/key-epochs"), None::<&()>, true).await {
            Ok(v) => v,
            Err(e) if e.is_transient() => { self.cooldown_note_error(&e); return Err(()) }
            Err(_) => return Ok(None),
        };
        Ok((|| v.as_array()?.iter().find(|c| c.get("channel_id").and_then(Value::as_str) == Some(channel_id))?
            .get("epochs")?.as_array()?.iter().find(|e| e.get("epoch").and_then(Value::as_i64) == Some(epoch))?
            .get("fingerprint_b64").and_then(Value::as_str).map(str::to_owned))())
    }

    /// File a key request for epochs this device is missing (`POST …/channels/:cid/key-request`). Paced
    /// like desktop's ask queue: not twice inside a minute, not while the channel cools off after
    /// giving up on an install, not past 30 asks a minute (`key_pacing::AskLedger`).
    pub async fn request_channel_keys(&self, server_id: &str, channel_id: &str, epochs: &[u32]) -> Result<()> {
        self.request_channel_keys_opt(server_id, channel_id, epochs, false).await
    }

    /// The same, for a person's "Ask again" and for the few bounded callers that must not be deduped
    /// (a lost rotation naming the winner's epoch, a stale-epoch send retry).
    pub async fn request_channel_keys_forced(&self, server_id: &str, channel_id: &str, epochs: &[u32]) -> Result<()> {
        self.request_channel_keys_opt(server_id, channel_id, epochs, true).await
    }

    async fn request_channel_keys_opt(&self, server_id: &str, channel_id: &str, epochs: &[u32], force: bool) -> Result<()> {
        self.file_key_request(server_id, channel_id, epochs, if force { crate::key_reask::AskMode::Force } else { crate::key_reask::AskMode::Normal }).await
    }

    /// The one place a single-channel key request is POSTed. After it: the ledger and the key-wait pane know
    /// it was filed, and a request filed (or failed) while this device holds NO key for the channel makes the
    /// channel a fast re-ask target (`key_reask.rs`), as desktop's `finishKeyAsk` does.
    pub(crate) async fn file_key_request(&self, server_id: &str, channel_id: &str, epochs: &[u32], mode: crate::key_reask::AskMode) -> Result<()> {
        let verdict = { let p = self.pacing(); let mut g = p.lock().unwrap_or_else(|e| e.into_inner()); mode.verdict(&mut g.asks, channel_id, now_ms()) };
        if verdict != crate::key_pacing::AskVerdict::Go { return Ok(()); }
        let keyless = self.keyring(channel_id).latest_epoch(channel_id).is_none();
        self.note_first_key_ask(channel_id);
        let body = if epochs.is_empty() { json!({}) } else { json!({ "epochs": epochs }) };
        self.prefetch_note_post();
        let sent: std::result::Result<Value, _> = self.api.request(cl_net::reqwest::Method::POST, &format!("/servers/{server_id}/channels/{channel_id}/key-request"), Some(&body), true).await;
        match &sent { Ok(_) => self.prefetch_note_accepted(), Err(e) => self.prefetch_note_error(e) }
        match sent {
            Ok(v) => {
                // The server accepted it: the key-wait pane moves from "asking" to "asked" (a real signal).
                self.asks().note_ask(channel_id, now_ms());
                crate::key_wait_pane::note_key_request_acked(channel_id, now_ms());
                if keyless { crate::key_wait_pane::note_newest_key_pending(channel_id, true); }
                // `latest_epoch` 0 = nobody ever minted a key: nothing to wait for. Absent = any key will do.
                let latest = v.get("latest_epoch").and_then(Value::as_u64);
                // Desktop `shouldMintAfterKeyRequest`: nobody ever minted a key here, so no holder exists to answer: mint.
                if latest == Some(0) { self.spawn_bootstrap_channel_key(server_id, channel_id); }
                if keyless && latest != Some(0) { self.reask_arm(server_id, channel_id, latest.map_or(1, |l| l.min(u32::MAX as u64) as u32)); }
                Ok(())
            }
            Err(e) => {
                // A failed POST still spent a try (budget, dedup) and honours a throttle's Retry-After. It names no epoch: any
                // key satisfies the target; the point is to ask again soon, unless the refusal is permanent.
                self.asks().note_failed_ask(channel_id, now_ms(), crate::key_pacing::retry_after_of(&e));
                // key-link: a refused / failed ask used to vanish (every caller drops the Result); keep a status-only line (no ids).
                self.emit(EngineEvent::Diagnostic(format!("key request failed: {}", e.status().map_or_else(|| "no answer".to_string(), |s| s.to_string()))));
                if keyless && crate::key_pacing::retryable(&e) { self.reask_arm(server_id, channel_id, 1); }
                Err(e.into())
            }
        }
    }

    /// Pull and install this device's pending channel-key envelopes for one server.
    pub async fn pull_channel_keys(&self, server_id: &str) -> Result<KeyPullOutcome> { self.pull_channel_keys_opt(server_id, true).await }

    /// [`Self::pull_channel_keys`] that ignores the shared cool-down (`key_cooldown.rs`): the push wake pass pulls a key a message it
    /// is about to ring for is waiting on, and a notification must not wait on a back-off earned by a screen-only pass.
    pub(crate) async fn pull_channel_keys_ungated(&self, server_id: &str) -> Result<KeyPullOutcome> { self.pull_channel_keys_opt(server_id, false).await }

    async fn pull_channel_keys_opt(&self, server_id: &str, gated: bool) -> Result<KeyPullOutcome> {
        // One pull per server at a time: the connect sweep, the server-open sweep and the re-ask loop would otherwise install the
        // same envelopes concurrently (a second open of a spent one-time prekey counts as a failed install).
        let lock = self.pull_lock(server_id);
        let _pulling = lock.lock().await;
        let my_device = self.device_id().unwrap_or_default();
        let me = self.user_id().unwrap_or_default();
        // phone-battery-keys: the server (or the link) just said "not now" to some key / count request: this pull makes no request and
        // writes no log line (the envelopes stay on the server); ONE follow-up chain per server pulls them when the block ends.
        let mut permit = if gated {
            match self.key_pass_enter().await {
                Some(p) => Some(p),
                None => { self.schedule_deferred_key_pull(server_id); return Ok(KeyPullOutcome { deferred: 1, ..Default::default() }); }
            }
        } else { None };
        let listed = self.api.request::<Value>(cl_net::reqwest::Method::GET, &format!("/servers/{server_id}/channel-keys/pending"), None::<&()>, true).await;
        let v: Value = match listed {
            Ok(v) => { self.cooldown_note_ok(); v }
            Err(e) => {
                self.cooldown_note_error(&e);
                // signin-keys: a throttled / failed listing used to drop the pass (every caller ignores the Result): the envelopes sat on the
                // server until the next trigger. Same follow-up chain as envelopes left behind (a no-op inside a running chain).
                if e.is_transient() { self.schedule_deferred_key_pull(server_id); }
                return Err(e.into());
            }
        };
        let mut envs: Vec<(String, String, i64, String)> = v.as_array().into_iter().flatten().filter_map(|e| Some((
            e.get("envelope_id")?.as_str()?.to_owned(),
            e.get("channel_id")?.as_str()?.to_owned(),
            e.get("epoch")?.as_i64()?,
            e.get("ciphertext_b64")?.as_str()?.to_owned(),
        ))).collect();
        // orderEnvelopesForInstall: each channel's newest epoch first, then the rest newest-first. join-history: the channel open on
        // screen goes first, its history included (`install_order`): a big server's pull can stop part-way (a throttled lookup leaves the
        // rest on the server for the follow-up pull) and the channel the person is looking at must not be the one left waiting.
        let mut newest: HashMap<String, i64> = HashMap::new();
        for (_, c, e, _) in &envs { let n = newest.entry(c.clone()).or_insert(*e); *n = (*n).max(*e); }
        let open_channel = crate::key_wait_pane::active_channel();
        envs.sort_by(|a, b| install_order((&a.1, a.2), (&b.1, b.2), &newest, open_channel.as_deref()));
        let latest_known: HashMap<String, u32> = self.server_layout(server_id).map(|l| l.channels.into_iter().map(|c| (c.channel_id, c.latest_epoch)).collect()).unwrap_or_default();

        let mut out = KeyPullOutcome::default();
        let mut ack: Vec<String> = Vec::new();
        let mut reask: HashMap<String, Vec<u32>> = HashMap::new();
        let mut changed = std::collections::BTreeSet::new();
        // The early ack goes out once every channel's newest envelope has been handled (the open channel's history may sit among them).
        let newest_count = envs.iter().rposition(|(_, c, e, _)| newest.get(c) == Some(e)).map_or(0, |i| i + 1);
        let mut memo = PullLookups::default();
        for (env_idx, (envelope_id, channel_id, epoch, ct)) in envs.into_iter().enumerate() {
            // The slot is held until the pass's first lookup (devices / viewers) has been answered, so the answer that would stop the other
            // servers' passes arrives before they start (a reconnect starts one pass per server).
            if permit.is_some() && (!memo.devices.is_empty() || !memo.viewers.is_empty() || memo.unanswered) { drop(permit.take()); }
            // Desktop acks every channel's NEWEST epoch before it starts on history, so each request closes as soon as the channel is
            // usable and the holders that have not answered yet stand down.
            if env_idx == newest_count && !ack.is_empty() {
                for batch in std::mem::take(&mut ack).chunks(ACK_BATCH) {
                    if self.api.request::<Value>(cl_net::reqwest::Method::POST, &format!("/servers/{server_id}/channel-keys/ack"), Some(&json!({ "envelope_ids": batch })), true).await.is_ok() {
                        out.acked += batch.len() as u32;
                    }
                }
            }
            // Replay: an ephemeral key this device has already opened.
            let eph = envelope::peek_eph_key(&ct).ok();
            if eph.as_deref().is_some_and(|e| self.with_store(|s| repo::eph_seen(s.conn(), e)).unwrap_or(false)) {
                if !self.keyring(&channel_id).epochs(&channel_id).contains(&(epoch as u32)) {
                    reask.entry(channel_id.clone()).or_default().push(epoch as u32);
                }
                ack.push(envelope_id);
                continue;
            }
            // A check already went unanswered in this pull: the memo functions make no further request (signin-keys), so an envelope
            // whose checks are already answered still installs and one that needs a new request is left (unspent) for the follow-up.
            // Set once the envelope has AUTHENTICATED (its AEAD opened): only then is its ephemeral key spent and its one-time
            // prekey burned. A junk envelope that merely copies a real one's ephemeral key must not be able to mark the real
            // one as a replay (L1).
            let opened_otp: std::sync::Mutex<Option<Option<u32>>> = std::sync::Mutex::new(None);
            // Set when a check this envelope needs could not be ANSWERED (offline, timeout, 5xx, 429): the envelope is then neither
            // judged, spent nor acknowledged. The server keeps it, and this device pulls again shortly.
            let unanswered = std::sync::atomic::AtomicBool::new(false);
            let res: std::result::Result<bool, String> = async {
                let mut dec = self.open_envelope(&ct, &my_device).map_err(|e: EnvelopeError| format!("[E2EE:DECRYPT] {e}"))?;
                *opened_otp.lock().unwrap() = Some(dec.otp_consumed);
                // The decrypted content holds the channel key: it lives in a wiping wrapper, and the parsed form is a
                // typed struct that wipes its key on drop (no `serde_json::Value` copy of the key lingers).
                let content_json = zeroize::Zeroizing::new(std::mem::take(&mut dec.content_json));
                let (Some(su), Some(sd)) = (dec.sender_user_id.clone(), dec.sender_device_id.clone()) else { return Err("[E2EE:KEY_DISTRIBUTOR_REJECTED] unattributed".into()) };
                if su == me && sd == my_device {
                    return Err("[E2EE:KEY_DISTRIBUTOR_REJECTED] claims to be this device".into());
                }
                if let Err(j) = self.attribute_distributor_memo(server_id, &su, &sd, &dec.sender_identity_pub_b64, &mut memo).await {
                    return Err(match j {
                        Judged::No(e) => format!("[E2EE:KEY_DISTRIBUTOR_REJECTED] {e}"),
                        Judged::Unknown => { unanswered.store(true, Ordering::Relaxed); "[E2EE:UNANSWERED] distributor lookup".to_string() }
                    });
                }
                let content: KeyContent = serde_json::from_str(&content_json).map_err(|_| "[E2EE:KEY_MALFORMED] content".to_string())?;
                if content.kind.as_deref() != Some("channel_key") {
                    return Ok(false); // not key material; nothing to install
                }
                // The content's own channel/epoch must equal the envelope's routing (audit 21/H-5).
                if content.channel_id.as_deref() != Some(channel_id.as_str()) || content.epoch != Some(epoch) {
                    return Err("[E2EE:KEY_ENVELOPE_MISMATCH]".into());
                }
                if !(1..=MAX_CHANNEL_EPOCH).contains(&epoch) {
                    return Err("[E2EE:KEY_MALFORMED] epoch out of range".into());
                }
                let key_b64 = content.key_b64.as_deref().unwrap_or_default();
                if parse_key_b64(key_b64).is_none() {
                    return Err("[E2EE:KEY_MALFORMED] key is not 32 bytes".into());
                }
                match self.distributor_can_view_memo(server_id, &channel_id, &su, &mut memo).await {
                    Some(true) => {}
                    Some(false) => return Err("[E2EE:KEY_DISTRIBUTOR_NOT_AUTHORIZED]".into()),
                    None => { unanswered.store(true, Ordering::Relaxed); return Err("[E2EE:UNANSWERED] viewers".into()); }
                }
                // An epoch more than one ahead of what we know must exist in the server registry.
                if epoch > latest_known.get(&channel_id).copied().unwrap_or(0) as i64 + 1 {
                    if !memo.registry.contains_key(&channel_id) {
                        if memo.unanswered { unanswered.store(true, Ordering::Relaxed); return Err("[E2EE:UNANSWERED] registry".into()); }
                        let r = self.registered_epoch_checked(&channel_id).await; memo.registry.insert(channel_id.clone(), r);
                    }
                    match memo.registry[&channel_id] {
                        Ok(Some(r)) if epoch <= r => {}
                        Ok(r) => return Err(format!("[E2EE:EPOCH_IMPLAUSIBLE] epoch {epoch} is ahead of the registry ({r:?})")),
                        Err(()) => { unanswered.store(true, Ordering::Relaxed); return Err("[E2EE:UNANSWERED] registry".into()); }
                    }
                }
                // The distributor's `rotates_at` is a claim, not a fact: clamp it into [now, now + 7 d + skew].
                let rotates_at = crate::key_rotation::clamp_rotates_at(content.rotates_at.as_deref(), now_ms());
                let mut stored = self.update_keyring(&channel_id, |kr| kr.set(&channel_id, epoch, key_b64, &rotates_at, None))
                    .map_err(|e| e.to_string())?.map_err(|e| format!("[E2EE:KEY_MALFORMED] {e}"))?;
                if stored == SetKeyResult::Conflict {
                    if memo.unanswered { unanswered.store(true, Ordering::Relaxed); return Err("[E2EE:UNANSWERED] epoch registry".into()); }
                    match self.arbitrated_fingerprint(server_id, &channel_id, epoch).await {
                        Ok(Some(winner)) => {
                            stored = self.update_keyring(&channel_id, |kr| kr.set(&channel_id, epoch, key_b64, &rotates_at, Some(&winner)))
                                .map_err(|e| e.to_string())?.map_err(|e| format!("{e}"))?;
                        }
                        Ok(None) => {}
                        Err(()) => { unanswered.store(true, Ordering::Relaxed); return Err("[E2EE:UNANSWERED] epoch registry".into()); }
                    }
                }
                if stored == SetKeyResult::Conflict {
                    return Err("[E2EE:EPOCH_CONFLICT]".into());
                }
                let _ = key_fingerprint; // fingerprints are reported when this device distributes
                Ok(stored == SetKeyResult::Stored)
            }.await;
            let unanswered = unanswered.load(Ordering::Relaxed);
            // An unanswered check leaves the one-time prekey and the replay ledger alone: the next pull must be able to open it again.
            if let (Some(e), Some(otp), false) = (&eph, *opened_otp.lock().unwrap(), unanswered) {
                let _ = self.with_store(|s| -> cl_store::Result<()> {
                    let c = s.conn();
                    repo::eph_mark(c, e, now_ms())?;
                    if let Some(id) = otp { repo::delete_prekey(c, "otp", id)?; }
                    Ok(())
                });
            }
            if unanswered {
                // One line per pull, not one per envelope left behind (a big server leaves hundreds).
                if !memo.unanswered { if let Err(why) = &res { self.emit(EngineEvent::Diagnostic(format!("channel key {channel_id}#{epoch}: kept on the server, will retry ({why})"))); } }
                memo.unanswered = true;
                // The key is on the server for this device: the open channel's wait says "received", not "nobody answered".
                crate::key_wait_pane::note_keys_arriving(&channel_id, now_ms());
                out.deferred += 1;
                continue;
            }
            match res {
                Ok(installed) => {
                    if installed {
                        out.installed += 1;
                        changed.insert(channel_id.clone());
                        self.clear_first_key_ask(&channel_id);
                        crate::key_wait_pane::note_channel_key_received(&channel_id, now_ms());
                        crate::key_wait_pane::note_newest_key_pending(&channel_id, false);
                    }
                    self.asks().note_installed(&channel_id, epoch as u32);
                    ack.push(envelope_id);
                }
                Err(why) => {
                    out.rejected += 1;
                    self.emit(EngineEvent::Diagnostic(format!("channel key {channel_id}#{epoch}: {why}")));
                    // A rejected envelope is acked too (desktop gives up on unattributable keys);
                    // a missing epoch is asked for again from someone else.
                    ack.push(envelope_id);
                    // Three failed installs of the same (channel, epoch): give up and cool the channel off
                    // for 10 minutes instead of re-asking forever (desktop shouldGiveUpOnChannelKey).
                    let gave_up = self.asks().note_install_failure_why(&channel_id, epoch as u32, crate::key_pacing::install_failure_code(&why), now_ms());
                    if !gave_up { reask.entry(channel_id.clone()).or_default().push(epoch as u32); }
                }
            }
        }
        for batch in ack.chunks(ACK_BATCH) {
            if self.api.request::<Value>(cl_net::reqwest::Method::POST, &format!("/servers/{server_id}/channel-keys/ack"), Some(&json!({ "envelope_ids": batch })), true).await.is_ok() {
                out.acked += batch.len() as u32;
            }
        }
        let mut asks: Vec<(String, Vec<u32>)> = Vec::new();
        for (channel_id, mut epochs) in reask {
            let held = self.held_epochs(&channel_id);
            epochs.retain(|e| !held.contains(e));
            epochs.sort_unstable();
            epochs.dedup();
            if !epochs.is_empty() { asks.push((channel_id, epochs)); }
        }
        if out.deferred > 0 { self.schedule_deferred_key_pull(server_id); }
        // One POST for the whole server (the ask ledger inside dedups, cools off and budgets each channel).
        if !asks.is_empty() { let _ = self.request_keys_batch(server_id, &asks, false).await; }
        // A key just landed: the channel's stored "couldn't decrypt" rows can be read now. Heal them
        // at once (by id, like desktop's healChannelPlaceholders) rather than whenever a page is next read.
        for cid in &changed {
            let (e, sid, cid) = (self.arc(), server_id.to_owned(), cid.clone());
            tokio::spawn(async move { let _ = e.heal_channel_placeholders(&sid, &cid).await; });
        }
        if !changed.is_empty() {
            self.emit(EngineEvent::ChannelKeysChanged(changed.into_iter().collect()));
        }
        Ok(out)
    }
}

/// Install order of a pull's envelopes (desktop `orderEnvelopesForInstall` plus the open channel first): the open channel's envelopes
/// (newest epoch first), then every other channel's newest epoch, then the rest, newest epoch first.
pub(crate) fn install_order(a: (&str, i64), b: (&str, i64), newest: &HashMap<String, i64>, open: Option<&str>) -> std::cmp::Ordering {
    let ao = open == Some(a.0);
    let bo = open == Some(b.0);
    let an = newest.get(a.0) == Some(&a.1);
    let bn = newest.get(b.0) == Some(&b.1);
    bo.cmp(&ao).then(bn.cmp(&an)).then(b.1.cmp(&a.1))
}

impl Engine {
    /// Pull again soon after a pull that left envelopes on the server (`KeyPullOutcome::deferred`), on a short bounded schedule
    /// (`DEFERRED_PULL_RETRY_MS`), one chain per server.
    pub(crate) fn schedule_deferred_key_pull(&self, server_id: &str) {
        if !self.deferred_key_pulls.lock().unwrap().insert(server_id.to_owned()) { return; }
        let (e, sid) = (self.arc(), server_id.to_owned());
        tokio::spawn(async move {
            let mut step = 0usize;
            let mut rounds = 0u32;
            while step < DEFERRED_PULL_RETRY_MS.len() && rounds < DEFERRED_PULL_MAX_ROUNDS {
                rounds += 1;
                // signin-keys: never wake inside the shared cool-down. A follow-up that woke while the block still ran was held off
                // (no request), yet spent one of the four steps: on a fresh sign-in the whole chain ran out inside the cool-downs the
                // other servers' passes kept earning, and the envelopes waited for the 5-minute tick.
                tokio::time::sleep(std::time::Duration::from_millis(e.follow_up_wait_ms(DEFERRED_PULL_RETRY_MS[step]))).await;
                if !e.is_signed_in() { break; }
                // The chain is still registered while it pulls, so the pull's own scheduling call is a no-op.
                match e.pull_channel_keys(&sid).await {
                    // A pull that installed (or settled) something and still left some behind is progress on a big backlog: keep going at
                    // the first pace (each such round settles at least one envelope, so this ends). Only rounds that move nothing climb.
                    Ok(o) if o.deferred > 0 => { if deferred_round_progressed(&o) { step = 0; } else { step += 1; } }
                    // The listing itself was throttled / failed for a transient reason: a round that moved nothing, not the end.
                    Err(crate::SyncError::Net(n)) if n.is_transient() => { step += 1; }
                    _ => break,
                }
            }
            e.deferred_key_pulls.lock().unwrap().remove(&sid);
        });
    }
}

/// The decrypted content of a `channel_key` envelope. The key is wiped when this drops (the plain `Value` it replaces
/// kept an unwiped copy of the base64 key until the allocator reused it).
#[derive(serde::Deserialize)]
struct KeyContent {
    #[serde(rename = "type")]
    kind: Option<String>,
    channel_id: Option<String>,
    epoch: Option<i64>,
    key_b64: Option<String>,
    rotates_at: Option<String>,
}
impl Drop for KeyContent {
    fn drop(&mut self) { if let Some(k) = self.key_b64.as_mut() { zeroize::Zeroize::zeroize(k); } }
}

// ── stage 3: history ─────────────────────────────────────────────────────────────────

/// One page of `GET /channels/:cid/messages`, as served.
#[derive(Debug, Clone)]
struct Row {
    id: String,
    kind: String,
    sender_device_id: Option<String>,
    sender_user_id: Option<String>,
    sender_identity_pub_b64: String,
    epoch: u32,
    nonce_b64: String,
    ciphertext_b64: String,
    signature_b64: String,
    created_at: String,
    deleted: bool,
    /// The relay's `{c, t, kid, ts}` (message franking), when it vouched for this row.
    franking: Option<Value>,
    /// The server-checked `styled` flag: a card style counts only on a row that has it (card_style.rs).
    styled: bool,
    /// The server's IMPORT MARK (Discord import): only rows an import session's batch endpoint inserted carry it. An imported
    /// author is shown ONLY on a marked row (discord_claims.rs, desktop plan B6.2).
    import_mark: Option<crate::discord_claims::ImportMark>,
}

fn row(v: &Value) -> Option<Row> {
    let st = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
    Some(Row {
        id: st("id")?,
        kind: st("kind").unwrap_or_else(|| "message".into()),
        sender_device_id: st("sender_device_id"),
        sender_user_id: st("sender_user_id"),
        sender_identity_pub_b64: st("sender_identity_pub_b64").unwrap_or_default(),
        epoch: v.get("epoch").and_then(Value::as_u64).unwrap_or(0) as u32,
        nonce_b64: st("nonce_b64").unwrap_or_default(),
        ciphertext_b64: st("ciphertext_b64").unwrap_or_default(),
        signature_b64: st("signature_b64").unwrap_or_default(),
        created_at: st("created_at").unwrap_or_default(),
        // Desktop `isChannelTombstone`: `deleted: true`, OR a cleared payload (an API that predates the flag). A deleted message needs no
        // key, ever: it must never be stored as "waiting for this channel's key".
        deleted: v.get("deleted").and_then(Value::as_bool).unwrap_or(false) || (v.get("kind").and_then(Value::as_str) != Some("system") && v.get("nonce_b64").and_then(Value::as_str) == Some("") && v.get("ciphertext_b64").and_then(Value::as_str) == Some("")),
        franking: v.get("franking").filter(|f| f.is_object()).cloned(),
        styled: v.get("styled").and_then(Value::as_bool).unwrap_or(false),
        import_mark: crate::discord_claims::import_mark_of(v),
    })
}


fn is_uuid(s: &str) -> bool {
    s.len() == 36 && s.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

/// Which of `targets` (local id, server id) the server reports as tombstoned (`deleted: true`).
/// A member-event ("system") row the server REMOVED is simply absent from the response, which
/// also confirms it (desktop `confirmModeratorDelete`: `row ? row.deleted === true : isMemberEvent`).
pub(crate) fn confirmed_deleted(targets: &[(String, String)], response: &Value, system_locals: &[String]) -> Vec<String> {
    let rows = response.as_array().map(Vec::as_slice).unwrap_or(&[]);
    targets.iter().filter(|(local, sid)| {
        match rows.iter().find(|r| r.get("id").and_then(Value::as_str) == Some(sid.as_str())) {
            Some(r) => r.get("deleted").and_then(Value::as_bool) == Some(true),
            None => system_locals.contains(local),
        }
    }).map(|(local, _)| local.clone()).collect()
}

impl Engine {
    /// `pruneVanishedPlaceholders` (see the call site). The window is the response's proven range; an open top (a newest page) is
    /// bounded by the newest row it returned, so a live placeholder that landed while the request was in flight is never read as
    /// "absent from the server". An empty response proves nothing here (conservative; desktop opens the window fully).
    pub(crate) fn prune_vanished_placeholders(&self, channel_id: &str, req: &crate::history_cov::PageRequest, returned: &[crate::history_cov::RowRef]) {
        if returned.is_empty() { return; }
        let Some(seg) = crate::history_cov::range_for_page(req, returned) else { return };
        let newest = returned.iter().map(|r| r.ts).max().unwrap_or(i64::MIN);
        let (lo, hi) = (seg.lo.as_ref().map_or(i64::MIN, |b| b.ts), seg.hi.as_ref().map_or(newest, |b| b.ts));
        let ids: std::collections::HashSet<&str> = returned.iter().map(|r| r.id.as_str()).collect();
        let _ = self.with_store(|s| -> cl_store::Result<()> {
            let c = s.conn();
            for (_, server_id, order_at) in repo::placeholder_refs(c, channel_id)? {
                let Some(t) = cl_crypto::time::parse_iso_ms(&order_at) else { continue };
                // Half-open like desktop: [from, to). A bound row itself is in the response, so its id is in `ids` anyway.
                if ids.contains(server_id.as_str()) || t < lo || t >= hi { continue; }
                repo::remove_placeholder_by_server_id(c, channel_id, &server_id)?;
            }
            Ok(())
        });
    }

    async fn confirm_moderator_deletes(&self, channel_id: &str, targets: &[(String, String)]) {
        let targets = &targets[..targets.len().min(100)];
        let ids: Vec<&str> = targets.iter().map(|(_, s)| s.as_str()).collect();
        let path = format!("/channels/{channel_id}/messages?ids={}&include_system=1&limit={}", ids.join(","), ids.len());
        let v: std::result::Result<Value, _> = self.api.request(cl_net::reqwest::Method::GET, &path, None::<&()>, true).await;
        let Ok(v) = v else { return };
        let system_locals: Vec<String> = targets.iter().filter(|(l, _)| {
            self.with_store(|s| repo::message(s.conn(), l)).ok().flatten().is_some_and(|m| m.kind == "system")
        }).map(|(l, _)| l.clone()).collect();
        for local in confirmed_deleted(targets, &v, &system_locals) {
            let _ = self.with_store(|s| -> cl_store::Result<()> {
                let c = s.conn();
                c.execute("DELETE FROM reactions WHERE message_id = ?1", [&local])?;
                c.execute("DELETE FROM messages WHERE id = ?1 AND conversation_id = ?2", [&local, channel_id])?;
                Ok(())
            });
        }
    }
}

fn ledger_key(channel_id: &str) -> String {
    format!("channel_ledger:{channel_id}")
}

impl Engine {
    /// Fetch the newest page (or the page before `before_id`) of a channel, verify + decrypt it,
    /// and store it in the thread table under the channel id. Returns the rows read.
    pub async fn sync_channel(&self, server_id: &str, channel_id: &str, before_id: Option<&str>) -> Result<u32> {
        let page = match before_id {
            None => crate::history_cov::Page::Newest,
            Some(b) => match self.bound_of_server_id(channel_id, b) {
                Some(bound) => crate::history_cov::Page::Before(bound),
                None => return self.sync_channel_raw(server_id, channel_id, &format!("/channels/{channel_id}/messages?limit=50&before_id={b}&include_system=1"), None).await,
            },
        };
        self.sync_channel_page(server_id, channel_id, page).await
    }

    /// One page of a channel's history by cursor; the range it proves complete is recorded
    /// (history_cov.rs) so the holes can be shown and filled.
    pub async fn sync_channel_page(&self, server_id: &str, channel_id: &str, page: crate::history_cov::Page) -> Result<u32> {
        use crate::history_cov::{Page, PageRequest, HISTORY_PAGE_SIZE as LIMIT};
        // Desktop `decideChannelEntryAction`: opening a channel nobody ever keyed (`latest_epoch` 0) while holding no key mints it.
        if matches!(page, Page::Newest) && self.keyring(channel_id).latest_epoch(channel_id).is_none()
            && self.server_layout(server_id).and_then(|l| l.channels.into_iter().find(|c| c.channel_id == channel_id)).is_some_and(|c| c.latest_epoch == 0 && crate::key_serve::carries_sender_keys(&c.kind)) {
            self.spawn_bootstrap_channel_key(server_id, channel_id);
        }
        let (path, req) = match page {
            Page::Newest => (format!("/channels/{channel_id}/messages?limit={LIMIT}&include_system=1"), PageRequest::Newest { limit: LIMIT }),
            Page::Before(b) => (format!("/channels/{channel_id}/messages?limit={LIMIT}&before_id={}&include_system=1", b.id), PageRequest::Before { limit: LIMIT, cursor: b }),
            Page::After(b) => (format!("/channels/{channel_id}/messages?limit={LIMIT}&after_id={}&include_system=1", b.id), PageRequest::After { limit: LIMIT, cursor: b }),
        };
        self.sync_channel_raw(server_id, channel_id, &path, Some(req)).await
    }

    /// Re-read this channel's stored "couldn't decrypt" rows by id now that keys arrived (desktop
    /// `healChannelPlaceholders`: newest 100 retryable placeholders whose epoch key is held). A
    /// placeholder keeps no ciphertext, so the rows are fetched again and run through the normal
    /// decrypt path, which replaces each placeholder with its real row and emits `MessagesChanged`
    /// (the open thread updates live). One pass per channel at a time. Returns how many it asked for.
    pub async fn heal_channel_placeholders(&self, server_id: &str, channel_id: &str) -> Result<u32> {
        let lock = { let mut locks = self.media_locks.lock().unwrap(); locks.entry(format!("heal:{channel_id}")).or_default().clone() };
        // key-parity: a second key arriving while a pass is in flight used to be SKIPPED (`try_lock`): that pass had already decided
        // which epochs were held, so rows only the newer key opens stayed "waiting" until the person left the chat and came back
        // (owner: "when the channel keys loaded I had to go out of a chat and back in"). It now waits its turn and decides again.
        let _one = lock.lock().await;
        let mut asked = 0;
        // More than 100 waiting rows heal in rounds (each pass takes the newest 100 the held keys open); stop when a pass opens nothing.
        for _ in 0..5 {
            let held = self.held_epochs(channel_id);
            let rows = self.with_read(|s| repo::messages_before(s.conn(), channel_id, None, u32::MAX)).unwrap_or_default();
            let mut ids: Vec<String> = rows.iter().rev().filter(|m| m.placeholder && is_uuid(&m.id)).filter(|m| {
                let v: Value = serde_json::from_str(&m.content_json).unwrap_or(Value::Null);
                v.get("reason").and_then(Value::as_str) != Some("history_restricted")
                    && v.get("epoch").and_then(Value::as_u64).is_some_and(|e| held.contains(&(e as u32)))
            }).map(|m| m.id.clone()).take(100).collect();
            ids.sort();
            ids.dedup();
            if ids.is_empty() { break; }
            asked += ids.len() as u32;
            let path = format!("/channels/{channel_id}/messages?ids={}&limit=100&include_system=1", ids.join(","));
            self.sync_channel_raw(server_id, channel_id, &path, None).await?;
            // Rows a held key cannot open (a different key for that epoch) stay placeholders: do not loop on them.
            let left = self.with_read(|s| repo::messages_before(s.conn(), channel_id, None, u32::MAX)).unwrap_or_default().iter().filter(|m| m.placeholder && ids.contains(&m.id)).count();
            if left >= ids.len() { break; }
        }
        Ok(asked)
    }

    /// Fetch specific channel rows by SERVER id (`GET …/messages?ids=`, at most 100): the pinned messages a phone
    /// has never paged to (older than the newest page, or pinned before this device joined). No coverage is recorded
    /// (these rows prove nothing about the range around them). Returns how many rows came back.
    /// Server ids being fetched because the server pinned them: a retention tombstone does not apply to these (per engine).
    fn is_wanted(&self, server_id: &str) -> bool { self.wanted_ids.lock().unwrap().contains(server_id) }

    pub(crate) async fn fetch_channel_rows_by_ids(&self, server_id: &str, channel_id: &str, ids: &[String]) -> Result<u32> {
        let ids: Vec<&str> = ids.iter().map(String::as_str).filter(|i| is_uuid(i)).take(100).collect();
        if ids.is_empty() { return Ok(0); }
        let path = format!("/channels/{channel_id}/messages?ids={}&limit=100&include_system=1", ids.join(","));
        // These are PINNED on the server: server-saved rows are exempt from retention, so a tombstone left by an earlier
        // sweep (the message was pinned after this phone purged it) must not keep it out.
        { let mut w = self.wanted_ids.lock().unwrap(); w.extend(ids.iter().map(|i| (*i).to_owned())); }
        let r = self.sync_channel_raw(server_id, channel_id, &path, None).await;
        { let mut w = self.wanted_ids.lock().unwrap(); for i in &ids { w.remove(*i); } }
        r
    }

    async fn sync_channel_raw(&self, server_id: &str, channel_id: &str, path: &str, cov: Option<crate::history_cov::PageRequest>) -> Result<u32> {
        // Age-restricted and unconfirmed (channel_moderation.rs): nothing is requested at all; the UI shows the gate.
        if self.channel_age_gated(channel_id) { return Ok(0); }
        let v: Value = match self.api.request(cl_net::reqwest::Method::GET, path, None::<&()>, true).await {
            Ok(v) => v,
            Err(e) => {
                // The server says this account has not confirmed 18+ (a stale cached list): show the gate for that channel.
                if crate::channel_moderation::is_age_gate_error(&e) { self.mark_channel_age_gated(channel_id); return Ok(0); }
                return Err(e.into());
            }
        };
        self.ingest_channel_page(server_id, channel_id, v, cov).await
    }

    /// A `channel:message_new` carries the whole message (desktop decrypts it inline, no REST read). A member WITHOUT Read
    /// Message History cannot page the channel at all (the list route is a 403 for them), so this is the only way they ever
    /// see a live message: it is decrypted when they hold its key, or stored as the "history restricted" / "waiting for key"
    /// row desktop shows. Also covers a page read that failed (offline). The ledger makes a later page read of the same
    /// row a no-op.
    pub(crate) async fn ingest_live_channel_message(&self, server_id: &str, data: &Value) -> Result<u32> {
        let (Some(channel_id), Some(id)) = (data.get("channel_id").and_then(Value::as_str), data.get("message_id").and_then(Value::as_str)) else { return Ok(0) };
        let mut r = serde_json::Map::new();
        r.insert("id".into(), id.into());
        r.insert("kind".into(), "message".into());
        for k in ["sender_device_id", "sender_user_id", "sender_identity_pub_b64", "epoch", "nonce_b64", "ciphertext_b64", "signature_b64", "created_at", "franking", "styled", "import_id", "import_author_id", "import_claimed_user_id"] {
            if let Some(v) = data.get(k) { r.insert(k.into(), v.clone()); }
        }
        self.ingest_channel_page(server_id, channel_id, Value::Array(vec![Value::Object(r)]), None).await
    }

    async fn ingest_channel_page(&self, server_id: &str, channel_id: &str, v: Value, cov: Option<crate::history_cov::PageRequest>) -> Result<u32> {
        use cl_crypto::channel::{open_channel_message, ChannelArrival, ChannelError};
        use cl_crypto::channel::ledger::ReplayLedger;
        use crate::content::{classify, Effect};
        // Age-restricted and unconfirmed: the message is not decrypted, stored, shown or notified (the API does not send it
        // to unconfirmed accounts either; this covers a stale cached list). Desktop handleChannelMessage.
        if self.channel_age_gated(channel_id) { return Ok(0); }
        // The page is being decrypted until this returns: the key-wait pane shows "building" meanwhile.
        let _decrypting = crate::key_wait_pane::begin_page_decrypt(channel_id);
        if let Some(req) = &cov {
            let raw: Vec<crate::history_cov::RowRef> = v.as_array().into_iter().flatten().filter_map(|r| Some(crate::history_cov::RowRef {
                id: r.get("id")?.as_str()?.to_owned(), ts: cl_crypto::time::parse_iso_ms(r.get("created_at")?.as_str()?)? })).collect();
            self.record_coverage(channel_id, req, &raw);
        }
        // Member-event rows (join / leave / kick / ban, `include_system=1`): ids only, the line is built at read time. This used to
        // happen right after the page read; the split into read + ingest (4a18e7f) dropped the loop and left the `continue` below
        // pointing at code that no longer existed, so a persisted row was never stored from history (only a live frame while online).
        let me = self.user_id().unwrap_or_default();
        // The server's unread count (asked with `include_system=1`, like desktop) counts a member event that is not about / by
        // the viewer; the newest-page verdict has to say the same or the reconcile would read it as a ghost and lower the badge.
        let mut system_counted: std::collections::HashSet<String> = std::collections::HashSet::new();
        for raw in v.as_array().into_iter().flatten().filter(|r| r.get("kind").and_then(Value::as_str) == Some("system")) {
            if let (Some(id), Some(at)) = (raw.get("id").and_then(Value::as_str), raw.get("created_at").and_then(Value::as_str)) {
                self.store_system_row(channel_id, id, at, raw);
                let involves_me = ["system_subject_user_id", "system_actor_user_id"].iter().any(|k| raw.get(*k).and_then(Value::as_str) == Some(me.as_str()));
                if !involves_me { system_counted.insert(id.to_owned()); }
            }
        }
        let rows: Vec<Row> = v.as_array().into_iter().flatten().filter_map(row).collect();
        let kr = self.keyring(channel_id);
        let mut ledger: ReplayLedger = self.with_store(|s| repo::meta_get(s.conn(), &ledger_key(channel_id))).ok().flatten()
            .and_then(|j| serde_json::from_str(&j).ok()).map(ReplayLedger::from_entries).unwrap_or_default();
        let mut missing: Vec<u32> = Vec::new();
        let mut author_memo = crate::channel_author::AuthorMemo::default();
        // Deletes of SOMEONE ELSE's message: applied only once the server confirms it tombstoned
        // the target (desktop F3 confirmModeratorDelete; the server checks MANAGE_MESSAGES).
        let mut moderator_targets: Vec<(String, String)> = Vec::new();
        let n = rows.len() as u32;
        // Oldest first, so an edit / reaction finds its target when both are on the page.
        let mut rows = rows;
        rows.sort_by(|a, b| a.created_at.cmp(&b.created_at));
        // An imported row already stored keeps its claim current even when the replay ledger skips it below (a claim made while the
        // `import:author_claim` event was missed).
        for r in rows.iter().filter(|r| r.import_mark.is_some() && !r.deleted) {
            if let Some(m) = &r.import_mark { let _ = self.with_store(|s| repo::refresh_import_claim(s.conn(), &r.id, m.claimed_user_id.as_deref())); }
        }
        let order = |r: &Row| cl_crypto::time::parse_iso_ms(&r.created_at).map(cl_crypto::time::to_iso).unwrap_or_else(|| r.created_at.clone());
        // What the server's unread count counts is every row from someone else (a message, but also an edit, a delete, a
        // reaction, and the tombstoned original): this records, for each such row oldest first, whether it is something a
        // person would call a new message (`server_ext::unread_tail`).
        let newest_page = crate::server_ext::is_newest_page(&cov);
        let mut revealed = 0u32;
        let mut tail: Vec<bool> = Vec::new();
        let others = |r: &Row| r.sender_user_id.as_deref().is_some_and(|u| u != me);
        for r in &rows {
            if r.kind == "system" {
                if system_counted.contains(&r.id) { tail.push(true); }
                continue; // stored above, before the loop (system_rows.rs)
            }
            if r.deleted {
                let _ = self.with_store(|s| repo::remove_by_server_id(s.conn(), channel_id, &r.id));
                if others(r) { tail.push(false); }
                continue;
            }
            // Removed here by the retention sweep: the server still has it, this device does not want it back.
            if self.with_store(|s| repo::is_purged(s.conn(), channel_id, &r.id)).unwrap_or(false) {
                if !self.is_wanted(&r.id) {
                    if others(r) { tail.push(false); }
                    continue;
                }
                let _ = self.with_store(|s| repo::unmark_purged(s.conn(), channel_id, &r.id));
            }
            // The server-supplied identity must agree with what this device pinned for that sender.
            if let (Some(u), Some(d)) = (&r.sender_user_id, &r.sender_device_id) {
                if self.with_store(|s| repo::pin(s.conn(), u, d)).ok().flatten().is_some_and(|p| p != r.sender_identity_pub_b64) {
                    if others(r) { tail.push(false); }
                    continue;
                }
            }
            // sec-crypto C-02: a sender this device has no pin for is checked against the server's member-device directory (a device
            // listed with ANOTHER key is a relabelled row: dropped like a pin mismatch). See channel_author.rs.
            if let (Some(u), Some(d)) = (&r.sender_user_id, &r.sender_device_id) {
                // Not on a delta ("after") page: that is the background wake pass, whose request budget is pinned by wake_cost_tests; the
                // sender is checked the first time a screen page (newest / older / by id) carries a row of theirs.
                if u != &me && !matches!(&cov, Some(crate::history_cov::PageRequest::After { .. })) && self.with_store(|s| repo::pin(s.conn(), u, d)).ok().flatten().is_none()
                    && self.judge_channel_sender(server_id, u, d, &r.sender_identity_pub_b64, &mut author_memo).await == crate::channel_author::ChannelAuthor::Contradicted {
                    self.emit(EngineEvent::Diagnostic("channel message dropped: sender key contradicts the member directory".into()));
                    if others(r) { tail.push(false); }
                    continue;
                }
            }
            let opened = open_channel_message(&ChannelArrival {
                channel_id, epoch: r.epoch, nonce_b64: &r.nonce_b64, ciphertext_b64: &r.ciphertext_b64, signature_b64: &r.signature_b64,
                sender_identity_pub_b64: &r.sender_identity_pub_b64, sender_user_id: r.sender_user_id.as_deref(), sender_device_id: r.sender_device_id.as_deref(),
            }, |e| kr.key(channel_id, e));
            let placeholder = |reason: &str| cl_store::repo::Message {
                id: r.id.clone(), conversation_id: channel_id.to_owned(), author_user_id: r.sender_user_id.clone(), author_device_id: r.sender_device_id.clone(),
                kind: "placeholder".into(), content_json: json!({ "type": "placeholder", "reason": reason, "epoch": r.epoch }).to_string(), body_text: None,
                sent_at: order(r), order_at: order(r), status: "received".into(), edited_at: None, deleted: false, placeholder: true, saved: false, reply_to_id: None,
            };
            let opened = match opened {
                Ok(o) => o,
                Err(ChannelError::KeyMissing { .. }) => {
                    // Without Read Message History the server withholds older epochs: say so, and
                    // never ask other members for a key that cannot be given.
                    let perms = self.channel_perms(server_id, channel_id);
                    let can_read = (perms != 0).then(|| perms & crate::server_admin::bits::READ_MESSAGE_HISTORY != 0);
                    // The channel's latest epoch as the SERVER lists it (desktop `latestKnownEpoch`), or our own newest key if higher: a
                    // member who holds no key yet must still tell "withheld history" from "key on its way".
                    let listed = self.server_layout(server_id).and_then(|l| l.channels.into_iter().find(|c| c.channel_id == channel_id)).map(|c| c.latest_epoch).filter(|e| *e > 0);
                    let latest_known = kr.latest_epoch(channel_id).max(listed);
                    let reason = crate::placeholders::key_missing_reason(can_read, r.epoch, latest_known);
                    if reason == "waiting_key" { missing.push(r.epoch); }
                    let p = placeholder(reason);
                    let _ = self.with_store(|s| -> cl_store::Result<()> { repo::insert_message(s.conn(), &p)?; repo::set_server_id(s.conn(), &p.id, &r.id) });
                    if others(r) { tail.push(true); } // a message we cannot read yet is still a message
                    continue;
                }
                Err(e) => {
                    let p = placeholder(crate::placeholders::channel_reason(&e));
                    let _ = self.with_store(|s| -> cl_store::Result<()> { repo::insert_message(s.conn(), &p)?; repo::set_server_id(s.conn(), &p.id, &r.id) });
                    if others(r) { tail.push(true); }
                    continue;
                }
            };
            if ledger.claim(channel_id, &opened.nonce_canon, &r.id).is_err() {
                if others(r) { tail.push(false); }
                continue; // a re-post of an existing ciphertext under a new id
            }
            let mut content: Value = serde_json::from_str(&opened.content_json).unwrap_or(Value::Null);
            // Personal emoji images: verified, filed, and stripped before anything is stored.
            let mut opened = opened;
            // Imported history: `imported_from` survives only when it matches the server's mark on THIS row (desktop gateImportedFrom,
            // plan B6.2 rules 1-3); anything else that claims an alternate author is dropped and renders as its real sender.
            if crate::discord_claims::gate_imported_from(&mut content, r.import_mark.as_ref()) { opened.content_json = content.to_string(); }
            // A card style counts only on a row the SERVER flagged `styled` (desktop gateCardStyleByFlag, at ingest).
            if content.get("card_style").is_some_and(|c| !c.is_null()) && !r.styled {
                crate::card_style::gate_by_flag(&mut content, true, r.styled);
                opened.content_json = content.to_string();
            }
            if self.take_personal_emojis(&mut content) { opened.content_json = content.to_string(); }
            if self.take_sticker(&mut content) { opened.content_json = content.to_string(); }
            // Franking: lift the sealed `_fk` out of the content before anything is stored, and join
            // it with the relay's tag for this row (the tag is bound to the row's server id).
            let sealed = cl_crypto::franking::take_sealed(&mut content);
            if opened.content_json.contains("\"_fk\"") { opened.content_json = content.to_string(); }
            // Local-only (`_`-prefixed) fields are never a sender's (security-1 F-01: a peer-chosen `_local_path` is a file delete).
            if crate::media::strip_private_keys(&mut content) { opened.content_json = content.to_string(); }
            let franking: Option<String> = match (&r.sender_user_id, &r.sender_device_id) {
                (Some(u), Some(d)) => cl_crypto::franking::build_stored(sealed.as_ref(), r.franking.as_ref(), cl_crypto::franking::Context::Channel, channel_id, u, d, Some(&r.id)).map(|v| v.to_string()),
                _ => None,
            };
            let author = r.sender_user_id.clone().unwrap_or_default();
            // A reaction counts toward the unread tail only when the reaction rule says so (never in a channel): the server's raw
            // count includes the row, this verdict is what lowers it back.
            if others(r) {
                tail.push(match classify(&content) {
                    Effect::Row { .. } => true,
                    Effect::Reaction { add, .. } => crate::reaction_rule::decide(crate::reaction_rule::ReactionInput {
                        op: if add { crate::reaction_rule::ReactionOp::Add } else { crate::reaction_rule::ReactionOp::Remove },
                        conv: crate::reaction_rule::ConvKind::Channel, on_my_message: false, muted: false, from_me: false, newer_than_read: true, duplicate: false,
                    }).affects_unread,
                    _ => false,
                });
            }
            let _ = self.with_store(|s| -> cl_store::Result<()> {
                let c = s.conn();
                // An edit / delete / reaction / pin that once could NOT be decrypted was stored as a placeholder under its own id (nothing
                // could tell it was an action). Now that it decrypts it is applied below and, like every action envelope, is not a row: drop
                // its placeholder (desktop foldChannelHistory), or the pill stays in the middle of readable history even after the key arrives.
                if matches!(classify(&content), Effect::Edit { .. } | Effect::Delete { .. } | Effect::Reaction { .. } | Effect::Pin { .. }) {
                    repo::remove_placeholder_by_server_id(c, channel_id, &r.id)?;
                }
                match classify(&content) {
                    Effect::Row { kind, client_msg_id, body_text } => {
                        let id = client_msg_id.clone().unwrap_or_else(|| r.id.clone());
                        if author != me && repo::message(c, &id)?.is_none() && repo::message(c, &r.id)?.is_none() { revealed += 1; }
                        if repo::is_purged(c, channel_id, &id)? {
                            if !self.is_wanted(&r.id) { return Ok(()); }
                            repo::unmark_purged(c, channel_id, &id)?;
                        }
                        // A placeholder stored under the server id is replaced by the real row.
                        if id != r.id { let _ = repo::remove_by_server_id(c, channel_id, &r.id); }
                        repo::insert_message(c, &cl_store::repo::Message {
                            id: id.clone(), conversation_id: channel_id.to_owned(), author_user_id: r.sender_user_id.clone(), author_device_id: r.sender_device_id.clone(),
                            kind: kind.clone(), content_json: opened.content_json.clone(), body_text: body_text.clone(),
                            sent_at: content.get("sent_at").and_then(Value::as_str).map(str::to_owned).unwrap_or_else(|| order(r)),
                            order_at: order(r), status: if author == me { "sent".into() } else { "received".into() },
                            edited_at: None, deleted: false, placeholder: false, saved: false,
                            reply_to_id: content.get("reply_to_id").and_then(Value::as_str).map(str::to_owned),
                        })?;
                        repo::set_server_id(c, &id, &r.id)?;
                        if let Some(f) = &franking { repo::set_franking(c, &id, Some(f.as_str()))?; }
                        // The server's import mark rides beside the row (never inside its content).
                        if let Some(m) = &r.import_mark { repo::set_import_mark(c, &r.id, channel_id, &m.into())?; }
                        if kind == "attachment" { Engine::note_received_attachment(c, &id, channel_id, &content)?; }
                    }
                    Effect::Edit { target_id, text } => {
                        if let Some(t) = repo::resolve_target(c, channel_id, &target_id)? {
                            if let Some(target) = repo::message(c, &t)? {
                                // A placeholder target (the original is under an epoch this reader lacks, the edit decrypted): the edit's complete
                                // text becomes the message, not a placeholder with text merged into it (desktop editedContent).
                                let was_placeholder = target.placeholder;
                                let mut tv: Value = if was_placeholder { json!({ "type": "text" }) } else { serde_json::from_str(&target.content_json).unwrap_or(json!({})) };
                                tv["text"] = text.clone().into();
                                // The edit's font / size replace the original's (desktop withEditFont).
                                crate::format::style::with_edit_style(&mut tv, &content);
                                // The edit's card style: absent = keep, null = remove, valid = replace (desktop withEditCardStyle).
                                crate::card_style::with_edit(&mut tv, &content);
                                // Its link previews: an array replaces, null / [] removes, absent keeps (desktop withEditEmbeds).
                                crate::link_embeds::with_edit(&mut tv, &content);
                                // The edit's own `channel_refs` REPLACE the original's (absent = none).
                                let refs = crate::channel_refs::sanitize_refs(content.get("channel_refs").unwrap_or(&Value::Null));
                                if let Some(o) = tv.as_object_mut() { o.remove("channel_refs"); }
                                if !refs.is_empty() { tv["channel_refs"] = crate::channel_refs::refs_json(&refs); }
                                if was_placeholder {
                                    repo::upgrade_placeholder_with_edit(c, channel_id, &t, &author, &tv.to_string(), &text, &order(r))?;
                                } else if crate::link_embeds::store_edit(c, channel_id, &t, &author, &target.content_json, &tv, &text, &content, &order(r))? {
                                    // (store_edit: a late link preview, an embeds-only edit, is not marked "(edited)"; every other edit is.)
                                    // The edit's own franking replaces the original's (or clears it).
                                    repo::set_franking(c, &t, franking.as_deref())?;
                                }
                            }
                        }
                    }
                    Effect::Delete { target_id } => {
                        if let Some(t) = repo::resolve_target(c, channel_id, &target_id)? {
                            if !repo::apply_delete(c, channel_id, &t, &author)? {
                                if let (Some(m), Some(sid)) = (repo::message(c, &t)?, repo::server_id_of(c, &t)?) {
                                    if !m.deleted && m.author_user_id.as_deref() != Some(author.as_str()) && is_uuid(&sid) {
                                        moderator_targets.push((t, sid));
                                    }
                                }
                            }
                        }
                    }
                    Effect::Reaction { target_id, emoji, add } => {
                        if let Some(t) = repo::resolve_target(c, channel_id, &target_id)? { repo::set_reaction(c, &t, &author, &emoji, add)?; }
                    }
                    // A personal pin never travels in a channel (channel pins are server state).
                    Effect::Pin { .. } | Effect::Unhandled { .. } | Effect::Invalid(_) => {}
                }
                Ok(())
            });
        }
        if let Ok(j) = serde_json::to_string(ledger.entries()) {
            let _ = self.with_store(|s| repo::meta_set(s.conn(), &ledger_key(channel_id), &j));
        }
        if !moderator_targets.is_empty() {
            self.confirm_moderator_deletes(channel_id, &moderator_targets).await;
        }
        // Desktop `pruneVanishedPlaceholders`: a "couldn't decrypt" row inside the stretch of history this page PROVES complete that
        // the server no longer returns was hard-deleted there (expiry sweep): no decrypted copy can ever arrive, so the pill is
        // unhealable. Removal, not a tombstone. All three guards: it is a placeholder, its id is not in this response, its time is
        // inside the proven window (a still-undecryptable row the server DID return stays: a live key gap).
        if let Some(req) = &cov {
            let refs: Vec<crate::history_cov::RowRef> = rows.iter().filter_map(|r| Some(crate::history_cov::RowRef { id: r.id.clone(), ts: cl_crypto::time::parse_iso_ms(&r.created_at)? })).collect();
            self.prune_vanished_placeholders(channel_id, req, &refs);
            // wake-cost: only now (every row of the page stored) may the delta cursor move: a process killed mid-page re-reads it.
            if matches!(req, crate::history_cov::PageRequest::Newest { .. } | crate::history_cov::PageRequest::After { .. }) { self.set_wake_cursor(channel_id, &refs); }
        }
        missing.sort_unstable();
        missing.dedup();
        if !missing.is_empty() && self.keyring(channel_id).latest_epoch(channel_id).is_none() {
            crate::key_wait::mark_waiting(channel_id);
        }
        if !missing.is_empty() {
            // Desktop `askForRowEpochs`: what is newer than the newest held key is asked at once; older epochs are a history gap on the
            // repair sweep's back-off (and no 60 s dedup of an earlier "everything" ask may swallow them).
            self.ask_for_row_epochs(server_id, channel_id, &missing).await;
        } else if newest_page && kr.latest_epoch(channel_id).is_none() {
            // key-link: a keyed channel whose readable page holds no row to fail on (deleted / system rows only, history older than
            // this phone keeps, or nothing yet) used to file NO ask at all: the page looked "empty", the composer unlocked, and the
            // phone sat keyless until the person typed. The server's own list says a key exists (latest epoch > 0): ask for it now.
            let listed = self.server_layout(server_id).and_then(|l| l.channels.into_iter().find(|c| c.channel_id == channel_id)).map(|c| c.latest_epoch).unwrap_or(0);
            if listed > 0 {
                crate::key_wait::mark_waiting(channel_id);
                let _ = self.request_channel_keys(server_id, channel_id, &[]).await;
            }
        }
        // Only the NEWEST page says anything about what is unread now; an older page, a heal by ids or one inline row would
        // describe other rows and could hide a real message.
        if newest_page { self.note_open_reveal(channel_id, revealed); }
        if matches!(&cov, Some(crate::history_cov::PageRequest::Newest { .. } | crate::history_cov::PageRequest::After { .. })) { crate::wake_pass::note_revealed(channel_id, revealed); }
        if newest_page { crate::server_ext::remember_unread_tail(&self.stamp_key(channel_id), tail, now_ms()); }
        else if matches!(&cov, Some(crate::history_cov::PageRequest::After { .. })) { crate::wake_pass::note_delta_tail(channel_id, tail); }
        self.emit(EngineEvent::MessagesChanged(vec![channel_id.to_owned()]));
        Ok(n)
    }
}

// ── stage 4: send (and the first key of a channel) ───────────────────────────────────

impl Engine {
    /// Wrap `epoch`'s key for every listed device (one envelope each) and post it per recipient user.
    pub(crate) async fn distribute_channel_key(&self, server_id: &str, channel_id: &str, epoch: u32, devices: &[Value], reason: &str) -> Result<u32> {
        self.distribute_channel_keys(server_id, channel_id, &[epoch], devices, reason).await
    }

    /// Wrap each of `epochs` for every listed device and post them paced and batched
    /// (`key_pacing::post_handshakes`: <= 100 envelopes a POST on the batch route, the single route
    /// otherwise; a 429 / 5xx backs off, a 4xx is dropped, what the server could not take is resumed
    /// later with a bounded number of retries). Devices without a usable bundle are skipped.
    pub(crate) async fn distribute_channel_keys(&self, server_id: &str, channel_id: &str, epochs: &[u32], devices: &[Value], reason: &str) -> Result<u32> {
        self.distribute_channel_keys_at(server_id, channel_id, epochs, devices, reason, 0, None).await
    }

    /// `attempt` = how many resumes of this delivery already ran (0 = a first delivery); `until` = the expiry
    /// of the owed record a resume inherits (`key_owed.rs`).
    pub(crate) async fn distribute_channel_keys_at(&self, server_id: &str, channel_id: &str, epochs: &[u32], devices: &[Value], reason: &str, attempt: u32, until: Option<i64>) -> Result<u32> {
        let (sent, owed) = self.distribute_channel_keys_inner(server_id, channel_id, epochs, devices, reason).await?;
        // What the server could not take is remembered (persisted: it survives a restart) and resumed
        // later with a bounded number of retries.
        self.owed_record(server_id, channel_id, &owed, reason, attempt, until);
        Ok(sent)
    }

    /// Wrap and post; returns how many envelopes went out and what the server could not take (owed).
    pub(crate) async fn distribute_channel_keys_inner(&self, server_id: &str, channel_id: &str, epochs: &[u32], devices: &[Value], reason: &str) -> Result<(u32, Vec<crate::key_pacing::HandshakeItem>)> {
        use cl_crypto::envelope::{encrypt_for_devices, RecipientDevice, SenderIdentity};
        use crate::key_pacing::HandshakeItem;
        let (Some(me), Some(my_device)) = (self.user_id(), self.device_id()) else { return Ok((0, vec![])) };
        let identity = self.identity()?;
        let identity_pub = cl_crypto::encoding::b64(identity.verifying_key().as_bytes());
        let sender = SenderIdentity { signing_key: &identity, identity_pub_b64: &identity_pub, user_id: &me, device_id: Some(&my_device) };
        // Stamped at DISTRIBUTION time (desktop buildChannelKeyContent): never the minter's value, which
        // for a back-filled older epoch is meaningless to the receiver.
        let rotates_at = cl_crypto::time::to_iso(now_ms() + 7 * 86_400_000);
        let kr = self.keyring(channel_id);
        let mut items: Vec<HandshakeItem> = Vec::new();
        for &epoch in epochs {
            let Some(key) = kr.key(channel_id, epoch) else { continue };
            let key_b64 = zeroize::Zeroizing::new(cl_crypto::encoding::b64(key.as_ref()));
            let mut by_user: Vec<(String, Vec<Value>)> = Vec::new();
            for d in devices {
                let (Some(u), Some(dev)) = (d.get("user_id").and_then(Value::as_str), d.get("device_id").and_then(Value::as_str)) else { continue };
                if dev == my_device { continue; }
                let recipient = RecipientDevice {
                    device_id: dev.to_owned(),
                    identity_pub_b64: d.get("identity_pub_b64").and_then(Value::as_str).unwrap_or_default().to_owned(),
                    spk_pub_b64: d.get("spk_pub_b64").and_then(Value::as_str).unwrap_or_default().to_owned(),
                    spk_sig_b64: d.get("sig_b64").and_then(Value::as_str).unwrap_or_default().to_owned(),
                    otp: None,
                };
                // Built as ONE string (no serde_json::Value that would hold a second copy of the key) and wiped
                // after use; every other field goes through serde_json's escaping.
                let q = |s: &str| serde_json::to_string(s).unwrap_or_default();
                let plain = zeroize::Zeroizing::new(format!(
                    r#"{{"client_msg_id":{},"type":"channel_key","channel_id":{},"epoch":{epoch},"key_b64":"{}","rotates_at":{},"rotation_reason":{}}}"#,
                    q(&format!("ck-{channel_id}-{epoch}-{dev}")), q(channel_id), key_b64.as_str(), q(&rotates_at), q(reason)));
                if let Ok(enc) = encrypt_for_devices(&plain, &sender, &[recipient], None) {
                    if !enc.wrapped_device_ids.is_empty() {
                        let env = json!({ "device_id": dev, "ciphertext_b64": enc.envelope_b64 });
                        match by_user.iter_mut().find(|(uu, _)| uu == u) { Some((_, v)) => v.push(env), None => by_user.push((u.to_owned(), vec![env])) }
                    }
                }
            }
            items.extend(by_user.into_iter().map(|(user_id, envelopes)| HandshakeItem { user_id, epoch, envelopes }));
        }
        if items.is_empty() { return Ok((0, vec![])); }
        let d = self.post_handshakes(server_id, channel_id, items).await;
        Ok((d.sent, d.owed))
    }

    /// Mint + claim + distribute a never-keyed channel's first key now (a new server's #general),
    /// instead of at the first send. A channel that already has a key is left alone.
    pub(crate) async fn mint_first_channel_key(&self, server_id: &str, channel_id: &str) -> Result<()> {
        self.sending_key(server_id, channel_id).await.map(|_| ()).map_err(SyncError::State)
    }

    /// The epoch + key to post under: the newest held. A channel nobody ever keyed is minted
    /// here (desktop bootstrap: mint → claim the epoch → distribute to recipient devices).
    pub(crate) async fn sending_key(&self, server_id: &str, channel_id: &str) -> std::result::Result<u32, String> {
        if let Some(e) = self.keyring(channel_id).latest_epoch(channel_id) {
            return Ok(e);
        }
        // A failed lookup is NOT "keyed elsewhere": it used to read as epoch -1, which put a brand-new
        // channel's first send into "waiting for this channel's key" (and filed a key request nobody
        // can answer). Retry the lookup; if it still fails the send simply retries later.
        let Some(registered) = self.registered_epoch_ladder(channel_id).await else { return Err("couldn't reach the server to check this channel's key; will retry".into()) };
        if registered != 0 {
            // Keyed elsewhere: ask a holder and wait for the envelope.
            crate::key_wait::mark_waiting(channel_id);
            let _ = self.request_channel_keys(server_id, channel_id, &[]).await;
            return Err("waiting for this channel's key".into());
        }
        // Desktop `bootstrapAndDistributeChannelKey` (Dashboard.tsx 10547-10551): a member who may not record an epoch (no
        // SEND_MESSAGES on a text channel, no VIEW_CHANNEL|CONNECT on a Calls channel) never mints: the server would 403 the record.
        // Desktop's send does not mint at all; a send with no key fails "No channel key" -> the user waits for a holder (the composer
        // gate / toast "Channel key not received yet"), and the key request it files is what a holder answers. Same here.
        if !self.may_mint_channel_key(server_id, channel_id) {
            crate::key_wait::mark_waiting(channel_id);
            let _ = self.request_channel_keys(server_id, channel_id, &[]).await;
            return Err("waiting for this channel's key".into());
        }
        // Mint on a COPY; the key enters the keyring (and the sending path) only when the server says it won the epoch.
        let mut kr = self.keyring(channel_id);
        let minted = kr.rotate(channel_id, None, now_ms()).map_err(|e| e.to_string())?;
        let key = kr.key(channel_id, minted.epoch).ok_or("key vanished")?;
        let fp = key_fingerprint(&key);
        // Desktop records the epoch with retries (0 / 500 / 1500 ms): this table also decides arbitration, so one lost POST must not
        // leave a genuine two-minter race unresolved.
        let mut claim: Option<Value> = None;
        for delay_ms in [0u64, 500, 1500] {
            if delay_ms > 0 { tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await; }
            if let Ok(c) = self.api.request::<Value>(cl_net::reqwest::Method::POST, &format!("/channels/{channel_id}/epoch"),
                Some(&json!({ "epoch": minted.epoch, "fingerprint_b64": fp, "rotation_reason": "create" })), true).await { claim = Some(c); break; }
        }
        match crate::key_rotation::resolve_claim(claim.as_ref(), &fp) {
            crate::key_rotation::ClaimOutcome::Won => {
                let (epoch, rotates_at) = (i64::from(minted.epoch), minted.rotates_at.clone());
                let mut kb = minted.key_b64.clone();
                let saved = self.update_keyring(channel_id, |kr| kr.set(channel_id, epoch, &kb, &rotates_at, None).is_ok());
                zeroize::Zeroize::zeroize(&mut kb);
                if !matches!(saved, Ok(true)) { return Err("couldn't store the new channel key".into()); }
            }
            crate::key_rotation::ClaimOutcome::Lost => {
                // Lost the race (or the server's answer named no key of ours): ask for the winner's.
                // Desktop `bootstrapAndDistributeChannelKey`: discard, gate, `fileKeyRequest(serverId, channelId)` (names no epoch).
                let _ = self.request_channel_keys_forced(server_id, channel_id, &[]).await;
                crate::key_wait::mark_waiting(channel_id);
                return Err("another device keyed this channel first; waiting for its key".into());
            }
            crate::key_rotation::ClaimOutcome::Failed => return Err("couldn't register the new channel key".into()),
        }
        if let Ok(devices) = self.api.request::<Value>(cl_net::reqwest::Method::GET, &format!("/servers/{server_id}/channels/{channel_id}/recipient-devices"), None::<&()>, true).await {
            let _ = self.distribute_channel_key(server_id, channel_id, minted.epoch, devices.as_array().map(|a| a.as_slice()).unwrap_or(&[]), "create").await;
        }
        Ok(minted.epoch)
    }

    /// The outbox's channel path: encrypt under the channel key, sign, bind, post.
    pub(crate) async fn transmit_channel(&self, server_id: &str, item: &cl_store::repo::OutboxItem) -> crate::send::Outcome {
        use cl_crypto::channel::{binding::ChannelSender, encrypt_channel_message};
        use crate::send::Outcome;
        let (Some(me), Some(my_device)) = (self.user_id(), self.device_id()) else { return Outcome::Retry("not signed in".into()) };
        let identity = match self.identity() { Ok(i) => i, Err(e) => return Outcome::Failed(e.to_string()) };
        // An attachment uploads first (desktop uploadFileToChannel), so the outbox's retry rules cover it.
        let prepared = match self.prepare_outgoing(&item.id, &item.conversation_id, &item.content_json).await {
            Ok(c) => c,
            Err((true, why)) => return Outcome::Retry(why),
            Err((false, why)) => return Outcome::Failed(why),
        };
        let epoch = match self.sending_key(server_id, &item.conversation_id).await { Ok(e) => e, Err(why) => return Outcome::Retry(why) };
        let Some(key) = self.keyring(&item.conversation_id).key(&item.conversation_id, epoch) else { return Outcome::Retry("channel key missing".into()) };
        let content: Value = serde_json::from_str(&prepared).unwrap_or(Value::Null);
        let content_json = self.attach_stickers(&self.attach_personal_emojis(&prepared));
        let franked = cl_crypto::franking::frank_for_send(&content_json, cl_crypto::franking::Context::Channel, &item.conversation_id, &me, &my_device, now_ms() as u64);
        let content_json = franked.content_json;
        let wire = match encrypt_channel_message(&key, &item.conversation_id, epoch, &content_json,
            ChannelSender { user_id: Some(&me), device_id: Some(&my_device) }, &identity) {
            Ok(w) => w,
            Err(e) => return Outcome::Failed(e.to_string()),
        };
        let mut body = json!({
            "sender_device_id": my_device, "epoch": wire.epoch, "nonce_b64": wire.nonce_b64,
            "ciphertext_b64": wire.ciphertext_b64, "signature_b64": wire.signature_b64,
        });
        // The one plaintext hint the server routes @everyone notifications on (it checks the permission).
        if content.get("mentions").and_then(Value::as_array).is_some_and(|m| crate::server_ext::mentions_everyone(m)) {
            body["mentions_everyone"] = true.into();
        }
        // A card style (a message or an edit that sets one) declares itself: the server checks STYLE_MESSAGES
        // and stores the flag that readers gate the style on (desktop cardStyledFlag).
        if crate::card_style::styled_flag(&content) {
            body["styled"] = true.into();
        }
        // The other plaintext hint: the server enforces EMBED_LINKS from it without reading the text.
        if content.get("type").and_then(Value::as_str) == Some("text") && content.get("text").and_then(Value::as_str).is_some_and(crate::chat_perms::has_url) {
            body["contains_url"] = true.into();
        }
        // Actions (edit / delete / reaction) declare themselves so the server can permission-gate
        // them without reading the ciphertext (a moderator delete needs MANAGE_MESSAGES, a
        // reaction ADD_REACTIONS). `action_target_id` is the target's SERVER row id.
        if let Some(kind) = content.get("type").and_then(Value::as_str).filter(|k| matches!(*k, "edit" | "delete" | "reaction")) {
            if let Some(t) = content.get("target_id").and_then(Value::as_str) {
                let sid = self.with_store(|s| repo::server_id_of(s.conn(), t)).ok().flatten().unwrap_or_else(|| t.to_owned());
                body["action_type"] = kind.into();
                body["action_target_id"] = sid.into();
            }
        }
        if let Some(r) = content.get("reply_to_id").and_then(Value::as_str) {
            if let Ok(Some(t)) = self.with_store(|s| repo::message(s.conn(), r)) {
                // The server's reply pointer is its own row id.
                if let Some(sid) = self.with_store(|s| repo::server_id_of(s.conn(), &t.id)).ok().flatten() { body["reply_to_id"] = sid.into(); }
            }
        }
        let fh: Vec<(&str, &str)> = franked.commitment_b64.as_deref().map(|c| (cl_crypto::franking::FRANKING_HEADER, c)).into_iter().collect();
        match self.api.request_with_headers::<Value>(cl_net::reqwest::Method::POST, &format!("/channels/{}/messages", item.conversation_id), Some(&body), true, &fh).await {
            Ok(r) => {
                let order_at = r.get("created_at").and_then(Value::as_str).and_then(cl_crypto::time::parse_iso_ms).map(cl_crypto::time::to_iso)
                    .unwrap_or_else(|| cl_crypto::time::to_iso(now_ms()));
                let server_id = r.get("id").or_else(|| r.get("message_id")).and_then(Value::as_str).map(str::to_owned);
                Outcome::Sent { order_at, server_id }
            }
            // Slowmode (429 SLOWMODE_ACTIVE) is not the throttler's few-second window: it can be an hour long, so it is not
            // retried and does not start the global send cooldown. The message fails saying how long (desktop deliveryQueue /
            // pendingSend), and the composer's clock takes the server's `retry_after_ms`.
            Err(e) if crate::channel_moderation::is_slowmode_error(&e) => {
                self.note_slowmode_error(&item.conversation_id, &e);
                Outcome::Failed(crate::channel_moderation::failure_reason(&e).unwrap_or_default())
            }
            // 403 AGE_RESTRICTED_UNCONFIRMED: the gate shows for this channel (a stale list said it was open).
            Err(e) if crate::channel_moderation::is_age_gate_error(&e) => {
                self.note_slowmode_error(&item.conversation_id, &e);
                self.mark_channel_age_gated(&item.conversation_id);
                Outcome::Failed(crate::channel_moderation::failure_reason(&e).unwrap_or_default())
            }
            Err(e) if e.is_transient() || crate::send::is_session_expiry(&e) => { self.note_rate_limited(&e); Outcome::Retry(e.to_string()) }
            // 409 STALE_EPOCH: this device missed a rotation. Fetch the newest key and try again (desktop:
            // "treated exactly like no channel key"); capped, so a key nobody answers fails with desktop's wording.
            Err(e) if crate::key_rotation::is_stale_epoch(&e) => {
                let ck = format!("stale_epoch_retries:{}", item.id);
                let n = self.with_store(|s| repo::meta_get(s.conn(), &ck)).ok().flatten().and_then(|v| v.parse::<u32>().ok()).unwrap_or(0) + 1;
                let _ = self.with_store(|s| repo::meta_set(s.conn(), &ck, &n.to_string()));
                let why = "This channel\u{2019}s newest key hasn\u{2019}t arrived yet";
                if n > crate::key_rotation::STALE_EPOCH_RETRY_CAP { return Outcome::Failed(why.into()); }
                crate::key_wait::mark_waiting(&item.conversation_id);
                let _ = self.request_channel_keys_forced(server_id, &item.conversation_id, &[]).await;
                let _ = self.pull_channel_keys(server_id).await;
                Outcome::Retry(why.into())
            }
            Err(e) => { self.note_slowmode_error(&item.conversation_id, &e); Outcome::Failed(crate::send::refusal_text(&e, true)) }
        }
    }
}

// ── stage 5: serve other devices' key requests ───────────────────────────────────────

impl Engine {
    /// Desktop keyServePass: answer this server's open key requests for epochs this device holds.
    /// The key goes only to the requesting device, and only when that user can view the channel.
    /// `GET /servers/:sid/channels/:cid/viewers`, no cache. `Unknown` = the server could not answer right now (offline / 5xx / 429):
    /// that is not "nobody may view it" (channel-blank: the route allows 20 calls per 10 s, a pass over a server with more channels
    /// than that read every 429 as an empty viewer list and refused every member asking for keys, "refused: 368" in the owner's
    /// key diagnostics — including other members' fresh devices waiting on exactly those keys).
    async fn fetch_viewers(&self, server_id: &str, channel_id: &str) -> ViewersAnswer {
        match self.api.request::<Value>(cl_net::reqwest::Method::GET, &format!("/servers/{server_id}/channels/{channel_id}/viewers"), None::<&()>, true).await {
            Ok(v) => viewers_answer(&v),
            Err(e) if e.is_transient() => { self.cooldown_note_error(&e); ViewersAnswer::Unknown }
            Err(_) => ViewersAnswer::Some(vec![]),
        }
    }

    /// One line per refusal / delivery for Key diagnostics and the (scrubbed) delivery log: counts and a reason, never an id.
    fn note_key_serve(&self, what: &str) {
        // A note, not a failure (see `diagnostics::record_note`): it must not show up as `recent_errors`.
        crate::diagnostics::record_note("key_serve", what);
        let _ = self.with_store(|s| -> cl_store::Result<()> {
            let c = s.conn();
            let n: u64 = repo::meta_get(c, "key_serve_refused")?.and_then(|v| v.parse().ok()).unwrap_or(0);
            repo::meta_set(c, "key_serve_refused", &(n + 1).to_string())
        });
    }

    /// Record a served request: totals for Key diagnostics, and a diagnostic the first time a device this phone never served
    /// before asks for keys on behalf of a member it HAS served before (a new device of a known member).
    fn note_key_serve_done(&self, user: &str, device: &str, epochs: usize) {
        let _ = self.with_store(|s| -> cl_store::Result<()> {
            let c = s.conn();
            let (n, e): (u64, u64) = repo::meta_get(c, "key_serve_totals")?.and_then(|v| v.split_once(',').map(|(a, b)| (a.parse().unwrap_or(0), b.parse().unwrap_or(0)))).unwrap_or((0, 0));
            repo::meta_set(c, "key_serve_totals", &format!("{},{}", n + 1, e + epochs as u64))
        });
        let mut set: Vec<String> = self.meta("key_served_devices").ok().flatten().and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
        let key = format!("{user}:{device}");
        if !set.contains(&key) {
            if set.iter().any(|k| k.starts_with(&format!("{user}:"))) {
                crate::diagnostics::record_note("key_serve", "channel keys served to a NEW device of a member served before");
            }
            set.push(key);
            if set.len() > 500 { set.remove(0); }
            let _ = self.with_store(|s| repo::meta_set(s.conn(), "key_served_devices", &serde_json::to_string(&set).unwrap_or_default()));
        }
        crate::diagnostics::record_note("key_serve", &format!("served {epochs} epoch(s) of a channel to a member device"));
    }

    pub async fn serve_key_requests(&self, server_id: &str) -> Result<u32> { self.serve_key_requests_opt(server_id, true).await }

    /// [`Self::serve_key_requests`] that ignores the shared cool-down (the push wake pass's own, bounded serve step).
    pub(crate) async fn serve_key_requests_ungated(&self, server_id: &str) -> Result<u32> { self.serve_key_requests_opt(server_id, false).await }

    async fn serve_key_requests_opt(&self, server_id: &str, gated: bool) -> Result<u32> {
        // One pass per server at a time (push + reconnect + timer can race); later passes list again
        // and the delivery ledger skips what the first one already sent.
        let lock = { let mut locks = self.media_locks.lock().unwrap(); locks.entry(format!("keyserve:{server_id}")).or_default().clone() };
        let _one_at_a_time = lock.lock().await;
        // `routed=1` (desktop's serve pass, Dashboard `params: { epochs: 1, routed: 1 }`): only the requests the API routed to this member
        // (or escalated to everyone). Without it the API lists EVERY open request of the server, so this phone answered requests routed to
        // another holder as well, usually first (owner's phone 2026-11-28: 44 requests / 125 epochs served in one session), duplicating the
        // routed holder's envelopes and racing it. A request routed elsewhere reaches this phone at its escalation (push + listing).
        let pending_path = format!("/servers/{server_id}/key-requests/pending?epochs=1&routed=1");
        // phone-battery-keys: while the server (or the link) is holding the key passes off, no request and no log line: the requests stay
        // open on the server and ONE follow-up pass per server runs when the block ends. At most a few passes make their first request at once.
        let mut permit = if gated {
            match self.key_pass_enter().await {
                Some(p) => Some(p),
                None => { self.schedule_key_serve_retry(server_id); return Ok(0); }
            }
        } else { None };
        let listed = self.api.request::<Value>(cl_net::reqwest::Method::GET, &pending_path, None::<&()>, true).await;
        let v: Value = match listed {
            Ok(v) => { self.cooldown_note_ok(); v }
            Err(e) => { self.cooldown_note_error(&e); if e.is_transient() && gated { self.schedule_key_serve_retry(server_id); } return Err(e.into()); }
        };
        let layout = self.server_layout(server_id);
        let target_of = |r: &Value| Some(format!("{}:{}", r.get("channel_id").and_then(Value::as_str)?, r.get("requester_device_id").and_then(Value::as_str)?));
        let mut open_targets: std::collections::HashSet<String> = v.as_array().into_iter().flatten().filter_map(target_of).collect();
        // What each open request wants, newest epoch first (desktop `wholeRequestPhases`).
        struct Item { channel: String, user: String, device: String, request_id: String, wanted: Vec<u32> }
        let mut open: Vec<Item> = Vec::new();
        for r in v.as_array().into_iter().flatten() {
            let (Some(channel_id), Some(user), Some(device)) = (
                r.get("channel_id").and_then(Value::as_str),
                r.get("requester_user_id").and_then(Value::as_str),
                r.get("requester_device_id").and_then(Value::as_str),
            ) else { continue };
            let held = self.held_epochs(channel_id);
            if held.is_empty() { continue; }
            let kind = layout.as_ref().and_then(|l| l.channels.iter().find(|c| c.channel_id == channel_id)).map(|c| c.kind.clone()).unwrap_or_else(|| "text".into());
            let wanted: Vec<u32> = match r.get("epochs").and_then(Value::as_array) {
                Some(list) => list.iter().filter_map(|e| e.as_u64().map(|e| e as u32)).filter(|e| held.contains(e)).collect(),
                None => held.clone(),
            };
            let mut wanted = crate::key_serve::epochs_for_kind(&kind, wanted);
            wanted.sort_unstable_by(|a, b| b.cmp(a));
            // One request can pull at most this many epochs (newest first): a request that names none ("every epoch you hold")
            // is no longer an unbounded history grab. Weekly rotation makes 100 epochs about two years of history.
            wanted.truncate(MAX_EPOCHS_PER_REQUEST);
            if wanted.is_empty() { continue; }
            open.push(Item { channel: channel_id.to_owned(), user: user.to_owned(), device: device.to_owned(), request_id: r.get("request_id").and_then(Value::as_str).unwrap_or("").to_owned(), wanted });
        }
        // Several holders answer one joiner: each starts at its own point of the ring (desktop walkOffsetFor),
        // re-lists now and then, and drops what another holder already answered (answeredElsewhere).
        let my_device = self.device_id().unwrap_or_default();
        let open = crate::key_serve::rotate_walk(open, |i| format!("{}:{}", i.channel, i.device), crate::key_serve::walk_offset_for(&my_device));
        let owed_now = self.owed_load();
        let mut last_list = cl_net::api::now_ms();
        let mut served = 0;
        let mut answered = 0usize;
        let mut viewers_seen: std::collections::HashMap<String, ViewersAnswer> = Default::default();
        // One device list per requesting member per pass (a fresh device asks for every channel: it was one call per channel).
        let mut devices_seen: std::collections::HashMap<String, Value> = Default::default();
        for (i, it) in open.iter().enumerate() {
            let (channel_id, user, device, request_id) = (it.channel.as_str(), it.user.as_str(), it.device.as_str(), it.request_id.as_str());
            let now = cl_net::api::now_ms();
            if i > 0 && now - last_list >= crate::key_serve::RELIST_INTERVAL_MS {
                // A failed list keeps the last view: never skip a request on the strength of a failed GET.
                match self.api.request::<Value>(cl_net::reqwest::Method::GET, &pending_path, None::<&()>, true).await {
                    Ok(v2) => { open_targets = v2.as_array().into_iter().flatten().filter_map(target_of).collect(); }
                    Err(e) => self.cooldown_note_error(&e),
                }
                last_list = cl_net::api::now_ms();
            }
            let newest = it.wanted.iter().copied().max().unwrap_or(0);
            let owed = owed_now.iter().any(|o| o.channel_id == channel_id && o.device_id == device);
            if crate::key_serve::answered_elsewhere(open_targets.contains(&format!("{channel_id}:{device}")), owed, crate::key_serve::has_delivered(channel_id, device, newest, now)) { continue; }
            // Already refused a moment ago: same answer, no network, no log line.
            if crate::key_serve::refused_recently(channel_id, user, device, now) { continue; }
            // Always ask the server who may VIEW this channel (once per channel per pass): the cached layout's "all" is a
            // server answer from earlier, and a key is the one thing that cannot be taken back.
            if !viewers_seen.contains_key(channel_id) {
                let ans = self.fetch_viewers(server_id, channel_id).await;
                viewers_seen.insert(channel_id.to_owned(), ans);
                drop(permit.take()); // the pass's first lookup is answered: the next server's pass may start (it sees a block if there is one)
            }
            match crate::key_serve::serve_view_verdict(match &viewers_seen[channel_id] { ViewersAnswer::All => Some(None), ViewersAnswer::Some(ids) => Some(Some(ids.as_slice())), ViewersAnswer::Unknown => None }, user) {
                crate::key_serve::ViewVerdict::Serve => {}
                crate::key_serve::ViewVerdict::Refuse => {
                    if crate::key_serve::note_refused(channel_id, user, device, now) { self.note_key_serve("refused: requester cannot view the channel"); }
                    continue;
                }
                // Not answered: neither a refusal nor a serve. Stop this pass (the server is limiting or away) and come back after
                // a jittered pause; the requests stay open on the server.
                crate::key_serve::ViewVerdict::Unanswered => { self.schedule_key_serve_retry(server_id); break; }
            }
            if !devices_seen.contains_key(user) {
                match self.api.request::<Value>(cl_net::reqwest::Method::GET, &format!("/servers/{server_id}/members/{user}/devices"), None::<&()>, true).await {
                    Ok(d) => { devices_seen.insert(user.to_owned(), d); }
                    Err(e) if e.is_transient() => { self.cooldown_note_error(&e); self.schedule_key_serve_retry(server_id); break; }
                    Err(_) => continue,
                }
            }
            let devices = &devices_seen[user];
            let target: Vec<Value> = devices.as_array().into_iter().flatten()
                .filter(|d| d.get("device_id").and_then(Value::as_str) == Some(device))
                .map(|d| { let mut d = d.clone(); d["user_id"] = user.into(); d })
                .collect();
            if target.is_empty() { continue; }
            // The server named this device's key; a device this phone has PINNED (it exchanged signed envelopes with it) must
            // still present that key. A different one is a swapped bundle: never wrap a channel key to it.
            let listed = target[0].get("identity_pub_b64").and_then(Value::as_str).unwrap_or_default();
            if self.with_store(|s| repo::pin(s.conn(), user, device)).ok().flatten().is_some_and(|p| p != listed) {
                if crate::key_serve::note_refused(channel_id, user, device, now) { self.note_key_serve("refused: requester device key differs from the pinned key"); }
                continue;
            }
            // Exactly once per (request, epoch): a request with no id (old API) is never deduped.
            let claimed: Vec<u32> = it.wanted.iter().copied().filter(|epoch| request_id.is_empty() || crate::key_serve::claim_delivery(request_id, *epoch, cl_net::api::now_ms())).collect();
            if claimed.is_empty() { continue; }
            match self.distribute_channel_keys(server_id, channel_id, &claimed, &target, "request").await {
                Ok(n) => { served += n; self.note_key_serve_done(user, device, claimed.len()); for e in &claimed { crate::key_serve::note_delivered(channel_id, device, *e, cl_net::api::now_ms()); } }
                Err(_) => { if !request_id.is_empty() { for e in &claimed { crate::key_serve::release_delivery(request_id, *e); } } }
            }
            // One pass is bounded: after 40 requests it stops and continues a second later (the rest
            // stays pending on the server and the delivery ledger skips what already went out).
            answered += 1;
            if answered >= crate::key_pacing::SERVE_PASS_SUBMISSION_CAP {
                self.on_key_requested(server_id); // a jittered follow-up pass (key_serve.rs)
                break;
            }
        }
        Ok(served)
    }
}

#[cfg(test)]
mod moderator_delete_tests {
    use super::*;

    #[test]
    fn only_server_tombstoned_targets_are_confirmed() {
        let targets = vec![("a".to_string(), "sid-a".to_string()), ("b".to_string(), "sid-b".to_string())];
        let resp = json!([{ "id": "sid-a", "deleted": true }, { "id": "sid-b", "deleted": false }]);
        assert_eq!(confirmed_deleted(&targets, &resp, &[]), vec!["a".to_string()]);
        assert!(confirmed_deleted(&targets, &json!({ "error": "x" }), &[]).is_empty());
        assert!(confirmed_deleted(&targets, &json!([]), &[]).is_empty());
        // a member-event row the server REMOVED is absent from the response: confirmed; a missing ordinary row is not
        let both = vec![("a".to_string(), "sa".to_string()), ("b".to_string(), "sb".to_string())];
        assert_eq!(confirmed_deleted(&both, &json!([]), &["b".to_string()]), vec!["b".to_string()]);
    }

    #[test]
    fn uuid_shape_gate() {
        assert!(is_uuid("3b81b51b-6ea0-43e6-9873-0b310ae4db1a"));
        assert!(!is_uuid("client-msg-1"));
    }

    // ── a member without Read Message History: the live message the event carries ──────────

    fn restricted_layout(e: &Engine, channel: &str, perms: u64, latest: u32) {
        let layout = crate::servers::ServerLayout { channels: vec![crate::servers::Channel {
            channel_id: channel.into(), server_id: "s".into(), kind: "text".into(), name: "x".into(), my_permissions: perms.to_string(), latest_epoch: latest, ..Default::default() }], ..Default::default() };
        e.cache_put_pub("server_layout_v1:s", &layout).unwrap();
    }

    /// A genuine channel message (valid signature) under a key the receiving device does not hold.
    fn live(channel: &str, id: &str, epoch: u32) -> Value {
        use cl_crypto::channel::{binding::ChannelSender, encrypt_channel_message};
        let key = cl_crypto::blob::generate_file_key();
        let identity = cl_crypto::keys::generate_ed25519();
        let wire = encrypt_channel_message(&key, channel, epoch, r#"{"type":"text","text":"hi"}"#, ChannelSender { user_id: Some("u9"), device_id: Some("d9") }, &identity).unwrap();
        json!({ "channel_id": channel, "server_id": "s", "message_id": id, "sender_device_id": "d9", "sender_user_id": "u9",
                "sender_identity_pub_b64": cl_crypto::encoding::b64(identity.verifying_key().as_bytes()),
                "epoch": wire.epoch, "nonce_b64": wire.nonce_b64, "ciphertext_b64": wire.ciphertext_b64, "signature_b64": wire.signature_b64, "created_at": "2026-11-16T15:00:00.000Z" })
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_live_message_under_an_older_epoch_is_history_restricted_for_a_member_who_cannot_read_history() {
        let log = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
        let e = crate::key_pacing::tests::engine_on(crate::key_pacing::tests::serve(log.clone(), |_, _, _| (200, "{}".into())).await);
        // VIEW + SEND, no READ_MESSAGE_HISTORY (1 << 21); the server lists epoch 3 as the channel's latest and we hold nothing.
        restricted_layout(&e, "ch-r", (1 << 16) | (1 << 17), 3);
        e.ingest_live_channel_message("s", &live("ch-r", "11111111-1111-1111-1111-111111111111", 1)).await.unwrap();
        let rows = e.with_store(|s| repo::messages_before(s.conn(), "ch-r", None, 10)).unwrap();
        assert_eq!(rows.len(), 1, "the live message is stored: the page route would have been a 403 for this member");
        assert!(rows[0].placeholder && rows[0].content_json.contains("history_restricted"), "{}", rows[0].content_json);
        assert!(!log.lock().unwrap().iter().any(|l| l.contains("key-request")), "and nobody is asked for a key that cannot be given");
        // The same row again (a later page read) is a no-op, and a member who CAN read history is simply waiting for the key.
        restricted_layout(&e, "ch-w", (1 << 16) | (1 << 17) | (1 << 21), 3);
        e.ingest_live_channel_message("s", &live("ch-w", "22222222-2222-2222-2222-222222222222", 1)).await.unwrap();
        let rows = e.with_store(|s| repo::messages_before(s.conn(), "ch-w", None, 10)).unwrap();
        assert!(rows[0].content_json.contains("waiting_key"), "{}", rows[0].content_json);
    }

    /// key-link: opening a keyed channel whose newest page has nothing this device could fail to decrypt (only a deleted row) must still
    /// file a key request (and mark the channel waiting); before the fix the phone stayed silent and keyless. A channel the server says
    /// nobody ever keyed (latest epoch 0) files nothing.
    #[tokio::test(flavor = "multi_thread")]
    async fn opening_a_keyed_channel_with_no_readable_rows_still_asks_for_its_key() {
        let log = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
        let page = |_: &str, p: &str, _: usize| if p.contains("/messages") { (200, r#"[{"id":"33333333-3333-3333-3333-333333333333","deleted":true,"epoch":1}]"#.to_string()) } else { (200, r#"{"latest_epoch":3}"#.to_string()) };
        let e = crate::key_pacing::tests::engine_on(crate::key_pacing::tests::serve(log.clone(), page).await);
        restricted_layout(&e, "ch-k", (1 << 16) | (1 << 17) | (1 << 21), 3);
        e.sync_channel("s", "ch-k", None).await.unwrap();
        assert!(log.lock().unwrap().iter().any(|l| l.starts_with("POST") && l.contains("/channels/ch-k/key-request")), "asked: {:?}", log.lock().unwrap());
        assert!(crate::key_wait::is_marked("ch-k"));
        restricted_layout(&e, "ch-n", (1 << 16) | (1 << 17) | (1 << 21), 0);
        e.sync_channel("s", "ch-n", None).await.unwrap();
        assert!(!log.lock().unwrap().iter().any(|l| l.contains("ch-n/key-request")), "never keyed: nothing to ask for");
    }
}

#[cfg(test)]
mod styled_flag_tests {
    use super::*;

    /// msg-styles: the row's server-checked `styled` flag is read exactly (true only for boolean true), and the ingest
    /// gate then keeps or drops the content's card style (desktop gateCardStyleByFlag; vectors in card_style/tests.rs).
    #[test]
    fn styled_flag_is_read_from_the_row_and_gates_the_style() {
        let base = json!({ "id": "r1", "epoch": 1 });
        for (v, want) in [(json!(true), true), (json!(false), false), (json!("true"), false), (Value::Null, false)] {
            let mut r = base.clone();
            r["styled"] = v;
            assert_eq!(row(&r).unwrap().styled, want);
        }
        assert!(!row(&base).unwrap().styled, "an API that predates the flag: no styles in channels");
        let styled = json!({ "type": "text", "text": "x", "card_style": { "v": 1, "text": "#fff" } });
        let mut c = styled.clone();
        crate::card_style::gate_by_flag(&mut c, true, false);
        assert!(c.get("card_style").is_none());
        let mut c = styled.clone();
        crate::card_style::gate_by_flag(&mut c, true, true);
        assert!(c.get("card_style").is_some());
    }
}

/// key-parity: what desktop does with channel rows it cannot (or no longer need to) decrypt, and the phone matching it.
#[cfg(test)]
mod undecryptable_rows_tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    const KEY: [u8; 32] = [5u8; 32];
    const CH: &str = "chan-1";

    fn identity() -> &'static ed25519_dalek::SigningKey {
        static I: std::sync::OnceLock<ed25519_dalek::SigningKey> = std::sync::OnceLock::new();
        I.get_or_init(cl_crypto::keys::generate_ed25519)
    }
    /// A genuine row from member u9 under KEY at `epoch` whose plaintext is `content`.
    fn wire(id: &str, epoch: u32, content: &str, at: &str) -> Value {
        use cl_crypto::channel::{binding::ChannelSender, encrypt_channel_message};
        let w = encrypt_channel_message(&KEY, CH, epoch, content, ChannelSender { user_id: Some("u9"), device_id: Some("d9") }, identity()).unwrap();
        json!({ "id": id, "kind": "message", "sender_device_id": "d9", "sender_user_id": "u9", "deleted": false,
                "sender_identity_pub_b64": cl_crypto::encoding::b64(identity().verifying_key().as_bytes()),
                "epoch": w.epoch, "nonce_b64": w.nonce_b64, "ciphertext_b64": w.ciphertext_b64, "signature_b64": w.signature_b64, "created_at": at })
    }
    fn hold(e: &Engine, epoch: i64) {
        e.update_keyring(CH, |kr| kr.set(CH, epoch, &cl_crypto::encoding::b64(&KEY), &cl_crypto::time::to_iso(cl_net::api::now_ms() + 86_400_000), None).unwrap()).unwrap();
    }
    async fn engine(page: Arc<Mutex<Value>>) -> Arc<Engine> {
        let log = Arc::new(Mutex::new(vec![]));
        let e = crate::key_pacing::tests::engine_on(crate::key_pacing::tests::serve(log, move |_, p, _| if p.contains("/messages") { (200, page.lock().unwrap().to_string()) } else { (200, "{}".into()) }).await);
        e.cache_put_pub("server_layout_v1:s", &crate::servers::ServerLayout { channels: vec![crate::servers::Channel {
            channel_id: CH.into(), server_id: "s".into(), kind: "text".into(), name: "x".into(), my_permissions: ((1u64 << 16) | (1 << 17) | (1 << 21)).to_string(), latest_epoch: 3, ..Default::default() }], ..Default::default() }).unwrap();
        e
    }
    fn rows(e: &Engine) -> Vec<repo::Message> { e.with_store(|s| repo::messages_before(s.conn(), CH, None, 50)).unwrap() }
    const A: &str = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
    const B: &str = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";
    const C: &str = "cccccccc-cccc-cccc-cccc-cccccccccccc";

    /// A server-flagged deleted row (or an API's cleared payload) never renders as "waiting for a key", and takes a cached pill with it.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_deleted_row_is_never_a_waiting_for_key_pill_and_removes_one_already_cached() {
        let page = Arc::new(Mutex::new(json!([wire(A, 1, r#"{"type":"text","text":"x"}"#, "2026-11-10T10:00:00.000Z")])));
        let e = engine(page.clone()).await;
        e.sync_channel("s", CH, None).await.unwrap();
        assert!(rows(&e)[0].placeholder, "no key yet: the row is a pill");
        // the server now serves it as a tombstone WITHOUT the flag (cleared payload only): still removed
        *page.lock().unwrap() = json!([{ "id": A, "kind": "message", "epoch": 1, "nonce_b64": "", "ciphertext_b64": "", "signature_b64": "", "created_at": "2026-11-10T10:00:00.000Z" }]);
        e.sync_channel("s", CH, None).await.unwrap();
        assert!(rows(&e).is_empty(), "{:?}", rows(&e).iter().map(|r| r.content_json.clone()).collect::<Vec<_>>());
        // and a tombstone that was never cached is not stored as a pill either
        *page.lock().unwrap() = json!([{ "id": B, "kind": "message", "deleted": true, "epoch": 1, "created_at": "2026-11-10T10:01:00.000Z" }]);
        e.sync_channel("s", CH, None).await.unwrap();
        assert!(rows(&e).is_empty());
    }

    /// An edit / delete / reaction stored as a pill (the epoch was missing) is dropped once the key arrives and it decrypts as the action it is.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_action_that_was_a_pill_disappears_once_its_key_arrives() {
        let msg = wire(A, 2, r#"{"type":"text","text":"hello"}"#, "2026-11-10T10:00:00.000Z");
        let reaction = wire(B, 1, r#"{"type":"reaction","target_id":"aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa","emoji":"+1","action":"add"}"#, "2026-11-10T10:01:00.000Z");
        let del = wire(C, 1, r#"{"type":"delete","target_id":"dddddddd-dddd-dddd-dddd-dddddddddddd"}"#, "2026-11-10T10:02:00.000Z");
        let page = Arc::new(Mutex::new(json!([msg, reaction, del])));
        let e = engine(page).await;
        hold(&e, 2); // the newest epoch is held; epoch 1 (older history) is not: the "3 messages in #rules" shape
        e.sync_channel("s", CH, None).await.unwrap();
        let r = rows(&e);
        assert_eq!(r.len(), 3, "the message decrypts; the two actions under epoch 1 are pills");
        assert_eq!(r.iter().filter(|m| m.placeholder).count(), 2);
        hold(&e, 1);
        e.heal_channel_placeholders("s", CH).await.unwrap();
        let r = rows(&e);
        assert_eq!(r.len(), 1, "keys arrived: the actions are applied and are not rows: {:?}", r.iter().map(|m| m.content_json.clone()).collect::<Vec<_>>());
        assert!(!r[0].placeholder && r[0].content_json.contains("hello"));
    }

    /// An edit whose original is a pill (older epoch) but which itself decrypts BECOMES the message (desktop editedContent).
    #[tokio::test(flavor = "multi_thread")]
    async fn an_edit_of_a_message_we_cannot_read_becomes_the_message() {
        let orig = wire(A, 1, r#"{"type":"text","text":"old"}"#, "2026-11-10T10:00:00.000Z");
        let edit = wire(B, 2, r#"{"type":"edit","target_id":"aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa","text":"the newest text"}"#, "2026-11-10T10:05:00.000Z");
        let e = engine(Arc::new(Mutex::new(json!([orig, edit])))).await;
        hold(&e, 2);
        e.sync_channel("s", CH, None).await.unwrap();
        let r = rows(&e);
        assert_eq!(r.len(), 1, "the edit itself is not a row");
        assert!(!r[0].placeholder, "the reader holds the edit's text: no 'waiting on the key' for it");
        assert!(r[0].body_text.as_deref() == Some("the newest text") && r[0].content_json.contains(r#""type":"text""#), "{:?}", r[0]);
    }

    /// A pill whose ciphertext is gone from the server (inside a window the response proves complete) is dropped; one the server DID
    /// return, or one newer than everything returned, stays.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_pill_the_server_no_longer_holds_is_dropped_but_a_live_key_gap_stays() {
        let old = wire(A, 1, r#"{"type":"text","text":"x"}"#, "2026-11-10T10:00:00.000Z");
        let gap = wire(B, 1, r#"{"type":"text","text":"y"}"#, "2026-11-10T10:02:00.000Z");
        let readable = wire(C, 2, r#"{"type":"text","text":"ok"}"#, "2026-11-10T10:03:00.000Z");
        let page = Arc::new(Mutex::new(json!([old, gap, readable])));
        let e = engine(page.clone()).await;
        hold(&e, 2);
        e.sync_channel("s", CH, None).await.unwrap();
        assert_eq!(rows(&e).iter().filter(|m| m.placeholder).count(), 2);
        // the server expired row A; B is still served (still a key gap), and a live pill newer than the response is not in it
        let newer = wire("eeeeeeee-eeee-eeee-eeee-eeeeeeeeeeee", 1, r#"{"type":"text","text":"z"}"#, "2026-11-10T10:09:00.000Z");
        *page.lock().unwrap() = json!([newer.clone()]);
        e.sync_channel("s", CH, None).await.unwrap(); // stores the newer pill
        *page.lock().unwrap() = json!([wire(B, 1, r#"{"type":"text","text":"y"}"#, "2026-11-10T10:02:00.000Z"), readable.clone()]);
        e.sync_channel("s", CH, None).await.unwrap();
        let ids: Vec<String> = e.with_store(|s| repo::placeholder_refs(s.conn(), CH)).unwrap().into_iter().map(|(_, sid, _)| sid).collect();
        assert!(!ids.contains(&A.to_string()), "A is gone from the server: its pill is unhealable and must go");
        assert!(ids.contains(&B.to_string()), "B was returned: a live key gap stays");
        assert!(ids.contains(&"eeeeeeee-eeee-eeee-eeee-eeeeeeeeeeee".to_string()), "a pill newer than the response is never read as 'absent'");
        // CONTROL: the same sweep with nothing proven (a page by ids carries no coverage) removes nothing
        *page.lock().unwrap() = json!([wire(B, 1, r#"{"type":"text","text":"y"}"#, "2026-11-10T10:02:00.000Z")]);
        e.heal_channel_placeholders("s", CH).await.unwrap();
        assert!(e.with_store(|s| repo::placeholder_refs(s.conn(), CH)).unwrap().iter().any(|(_, sid, _)| sid == B));
    }

    /// Owner: "when the channel keys loaded I had to go out of a chat and back in". Keys arrive one envelope at a time; a heal started by the
    /// first must not make the heal for the second a no-op: rows only the second key opens heal live, on the open channel.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_key_arriving_while_a_heal_is_running_still_heals_the_rows_it_opens() {
        let r1 = wire(A, 1, r#"{"type":"text","text":"under one"}"#, "2026-11-10T10:00:00.000Z");
        let r2 = wire(B, 2, r#"{"type":"text","text":"under two"}"#, "2026-11-10T10:01:00.000Z");
        let page = Arc::new(Mutex::new(json!([r1.clone(), r2.clone()])));
        let log = Arc::new(Mutex::new(vec![]));
        let (pg, first) = (page.clone(), Arc::new(std::sync::atomic::AtomicBool::new(true)));
        let e = crate::key_pacing::tests::engine_on(crate::key_pacing::tests::serve(log, move |_, p, _| {
            if p.contains("ids=") && first.swap(false, std::sync::atomic::Ordering::SeqCst) { std::thread::sleep(std::time::Duration::from_millis(700)); }
            if p.contains("/messages") {
                // `ids=` serves exactly the rows asked for, like the API (so a pass cannot heal rows it did not name).
                let all = pg.lock().unwrap().clone();
                match p.split("ids=").nth(1).map(|r| r.split('&').next().unwrap_or("").to_owned()) {
                    Some(want) => (200, Value::Array(all.as_array().unwrap().iter().filter(|r| want.contains(r["id"].as_str().unwrap())).cloned().collect()).to_string()),
                    None => (200, all.to_string()),
                }
            } else { (200, "{}".into()) }
        }).await);
        e.cache_put_pub("server_layout_v1:s", &crate::servers::ServerLayout { channels: vec![crate::servers::Channel {
            channel_id: CH.into(), server_id: "s".into(), kind: "text".into(), name: "x".into(), my_permissions: ((1u64 << 16) | (1 << 17) | (1 << 21)).to_string(), latest_epoch: 2, ..Default::default() }], ..Default::default() }).unwrap();
        e.sync_channel("s", CH, None).await.unwrap();
        assert_eq!(rows(&e).iter().filter(|m| m.placeholder).count(), 2, "no keys yet: both rows wait");
        hold(&e, 2);
        let e2 = e.clone();
        let first_heal = tokio::spawn(async move { e2.heal_channel_placeholders("s", CH).await });
        tokio::time::sleep(std::time::Duration::from_millis(250)).await; // pass one is in flight, blocked on its read
        hold(&e, 1); // the older epoch's key lands now
        e.heal_channel_placeholders("s", CH).await.unwrap();
        first_heal.await.unwrap().unwrap();
        let left: Vec<_> = rows(&e).into_iter().filter(|m| m.placeholder).collect();
        assert!(left.is_empty(), "both keys held: nothing may still be waiting ({} left)", left.len());
    }
}
