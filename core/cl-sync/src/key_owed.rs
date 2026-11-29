//! Key deliveries the server could not take, remembered across a process restart (desktop
//! `recordOwed` / `takeOwed` in `utils/keyDistributionThrottle.ts`, 15-minute `OWED_SERVE_TTL_MS`).
//!
//! Why it exists: a delivery attempt that ends part-way (a 429 / 5xx run, the pass budget) leaves
//! envelopes unsent, and the server closes a key request as soon as the requester ACKs the channel's
//! NEWEST epoch, so a holder that stopped after the newest epoch would never finish the history: no
//! pending request lists it any more. Desktop keeps an in-memory map; native additionally persists it,
//! because a phone is killed and relaunched far more often than a desktop window.
//!
//! What is persisted is the INTENT, never key material and never an envelope: (account, server, channel,
//! recipient user, recipient device, epochs, reason, resume count, due time, expiry). On resume the
//! delivery is rebuilt from scratch: the recipient is re-validated exactly as a serve pass does it
//! (`distributor_can_view` + the member's CURRENT device list), keys are re-wrapped from the keyring with
//! a fresh ephemeral key, and only epochs this device still holds are sent. A member who was removed, a
//! device that was revoked, or a channel that became invisible to them while the app was closed gets
//! nothing, which a stored envelope would not have guaranteed.
//!
//! Bounds: at most `OWED_MAX_ENTRIES` entries, each lives at most `OWED_TTL_MS` from the failure that
//! created it, and each is retried at most `MAX_DISTRIBUTION_RESUMES` times (resume delays from
//! `key_pacing::resume_delay_ms`, which grow to 30 s) whether or not the app restarted in between; every
//! resume goes through the same pacer, back-off and give-up as a first delivery.
use std::collections::HashMap;
use std::sync::Mutex;

use cl_net::api::now_ms;
use cl_net::reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::engine::Engine;
use crate::key_pacing::{resume_delay_ms, HandshakeItem, MAX_DISTRIBUTION_RESUMES};

pub const OWED_TTL_MS: i64 = 15 * 60 * 1000;
pub const OWED_MAX_ENTRIES: usize = 200;
const META_KEY: &str = "key_owed_v1";
/// A relaunch waits this long before resuming (the gateway and the first pulls go first).
pub const RESUME_AFTER_START_MS: i64 = 4_000;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct OwedEntry {
    pub account: String,
    pub server_id: String,
    pub channel_id: String,
    pub user_id: String,
    pub device_id: String,
    /// Newest first.
    pub epochs: Vec<u32>,
    pub reason: String,
    /// Resumes already tried (0 = fresh).
    pub attempt: u32,
    /// Do not resume before this.
    pub next_at: i64,
    /// Forget after this.
    pub until: i64,
}

impl OwedEntry {
    fn target(&self) -> (&str, &str, &str, &str, &str) { (&self.account, &self.server_id, &self.channel_id, &self.user_id, &self.device_id) }
}

/// Add `new`, merging with an entry for the same (account, server, channel, user, device): the union of
/// epochs (newest first), the EARLIER expiry (never extended), the earlier due time. Bounded: past `OWED_MAX_ENTRIES` the
/// entries that expire soonest are dropped.
pub fn record(list: &mut Vec<OwedEntry>, new: OwedEntry) {
    if new.epochs.is_empty() { return; }
    if let Some(prev) = list.iter_mut().find(|o| o.target() == new.target()) {
        let mut e: Vec<u32> = prev.epochs.iter().chain(new.epochs.iter()).copied().collect();
        e.sort_unstable_by(|a, b| b.cmp(a));
        e.dedup();
        prev.epochs = e;
        // A merge never EXTENDS the life of what was owed before (the 15 minutes run from the first failure).
        prev.until = prev.until.min(new.until);
        prev.next_at = prev.next_at.min(new.next_at);
        prev.attempt = prev.attempt.max(new.attempt);
        prev.reason = new.reason;
    } else {
        list.push(new);
    }
    if list.len() > OWED_MAX_ENTRIES {
        list.sort_by_key(|o| std::cmp::Reverse(o.until));
        list.truncate(OWED_MAX_ENTRIES);
    }
}

/// Drop what expired, ran out of resumes, or belongs to another account. Returns how many went.
pub fn prune(list: &mut Vec<OwedEntry>, account: &str, now: i64) -> usize {
    let before = list.len();
    list.retain(|o| o.account == account && now <= o.until && o.attempt < MAX_DISTRIBUTION_RESUMES && !o.epochs.is_empty());
    before - list.len()
}

/// How long a resume pass may hold an entry before another pass (or the next launch) may take it over.
pub const RESUME_LEASE_MS: i64 = 90_000;

/// Return the entries due at `now` and LEASE them: they stay in the list (so a process killed in the middle of the pass
/// loses nothing) with their due time pushed out by `RESUME_LEASE_MS`; the pass settles each one when it is done.
pub fn lease_due(list: &mut [OwedEntry], now: i64, cap: usize) -> Vec<OwedEntry> {
    let mut out = Vec::new();
    for o in list.iter_mut().filter(|o| o.next_at <= now).take(cap) { out.push(o.clone()); o.next_at = now + RESUME_LEASE_MS; }
    out
}

/// One resume pass handles at most this many entries (the live serve pass stops after 40 requests too); the rest stay due.
pub const RESUME_PASS_CAP: usize = 40;

/// A pass finished with `done` (delivered, refused, or no longer valid): take its epochs off the stored entry and drop the
/// entry when nothing is left. Epochs recorded by a failure that landed meanwhile stay.
pub fn settle(list: &mut Vec<OwedEntry>, done: &OwedEntry) {
    for o in list.iter_mut().filter(|o| o.target() == done.target()) { o.epochs.retain(|e| !done.epochs.contains(e)); }
    list.retain(|o| !o.epochs.is_empty());
}

/// When the earliest remaining entry is due.
pub fn earliest_due(list: &[OwedEntry]) -> Option<i64> { list.iter().map(|o| o.next_at).min() }

/// The owed entries of one failed delivery: one per (user, device) named in an unsent item's envelopes.
pub fn entries_from(account: &str, server_id: &str, channel_id: &str, owed: &[HandshakeItem], reason: &str, attempt: u32, now: i64, until: i64) -> Vec<OwedEntry> {
    let Some(delay) = resume_delay_ms(attempt) else { return vec![] };
    let mut by: HashMap<(String, String), Vec<u32>> = HashMap::new();
    for item in owed {
        for env in &item.envelopes {
            let Some(dev) = env.get("device_id").and_then(Value::as_str) else { continue };
            by.entry((item.user_id.clone(), dev.to_owned())).or_default().push(item.epoch);
        }
    }
    let mut out: Vec<OwedEntry> = by.into_iter().map(|((user_id, device_id), mut epochs)| {
        epochs.sort_unstable_by(|a, b| b.cmp(a));
        epochs.dedup();
        OwedEntry { account: account.to_owned(), server_id: server_id.to_owned(), channel_id: channel_id.to_owned(), user_id, device_id, epochs, reason: reason.to_owned(), attempt, next_at: now + delay as i64, until }
    }).collect();
    out.sort_by(|a, b| (&a.user_id, &a.device_id).cmp(&(&b.user_id, &b.device_id)));
    out
}

// ── engine glue ─────────────────────────────────────────────────────────────────────────

static RMW: Mutex<()> = Mutex::new(());
/// Engines (by address) with a resume timer armed, and when it fires.
fn timers() -> &'static Mutex<HashMap<usize, i64>> { static T: std::sync::OnceLock<Mutex<HashMap<usize, i64>>> = std::sync::OnceLock::new(); T.get_or_init(Default::default) }

impl Engine {
    /// The persisted owed deliveries (ids and epoch numbers only; for diagnostics and the dev CLI).
    pub fn owed_load(&self) -> Vec<OwedEntry> {
        let raw = self.with_store(|s| cl_store::repo::meta_get(s.conn(), META_KEY).ok().flatten());
        raw.and_then(|r| serde_json::from_str(&r).ok()).unwrap_or_default()
    }

    fn owed_save(&self, list: &[OwedEntry]) {
        let _ = self.with_store(|s| -> cl_store::Result<()> {
            if list.is_empty() { cl_store::repo::meta_delete(s.conn(), META_KEY) } else { cl_store::repo::meta_set(s.conn(), META_KEY, &serde_json::to_string(list).unwrap_or_default()) }
        });
    }

    /// Load, change and save the list under one lock (a delivery and a resume can end at the same moment).
    fn owed_update<R>(&self, f: impl FnOnce(&mut Vec<OwedEntry>) -> R) -> R {
        let _g = RMW.lock().unwrap_or_else(|e| e.into_inner());
        let mut l = self.owed_load();
        let r = f(&mut l);
        self.owed_save(&l);
        r
    }

    /// Remember what a delivery attempt could not hand to the server, and arrange a resume.
    /// `attempt` is the resume count of THIS attempt (0 for a first delivery).
    /// `until` is the expiry inherited from the first failure (None = a fresh one, 15 minutes from now).
    pub(crate) fn owed_record(&self, server_id: &str, channel_id: &str, owed: &[HandshakeItem], reason: &str, attempt: u32, until: Option<i64>) {
        if owed.is_empty() { return; }
        let Some(account) = self.user_id() else { return };
        let now = now_ms();
        let entries = entries_from(&account, server_id, channel_id, owed, reason, attempt, now, until.unwrap_or(now + OWED_TTL_MS));
        let Some(delay) = resume_delay_ms(attempt) else { return };
        if entries.is_empty() { return; }
        if std::env::var_os("CL_OWED_DEBUG").is_some() { eprintln!("[owed] record {} entries for {channel_id} attempt {attempt}", entries.len()); }
        self.owed_update(|l| { for e in entries { record(l, e); } prune(l, &account, now); });
        self.schedule_owed_resume(delay as i64);
    }

    /// Resume in `delay_ms` unless a sooner resume is already armed. One timer per engine.
    pub(crate) fn schedule_owed_resume(&self, delay_ms: i64) {
        let key = self as *const Engine as usize;
        let at = now_ms() + delay_ms;
        {
            let mut t = timers().lock().unwrap_or_else(|e| e.into_inner());
            if t.get(&key).is_some_and(|armed| *armed <= at && *armed >= now_ms()) { return; }
            t.insert(key, at);
        }
        let me = self.me.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(delay_ms.max(0) as u64)).await;
            { let mut t = timers().lock().unwrap_or_else(|x| x.into_inner()); if t.get(&key) == Some(&at) { t.remove(&key); } }
            let Some(e) = me.upgrade() else { return };
            e.resume_owed_now().await;
        });
    }

    /// After a (re)start: finish what a previous run left owed.
    pub(crate) fn resume_owed_after_start(&self) {
        let Some(account) = self.user_id() else { return };
        let left = self.owed_update(|l| { prune(l, &account, now_ms()); l.len() });
        if left > 0 { self.schedule_owed_resume(RESUME_AFTER_START_MS); }
    }

    /// One resume pass over the entries that are due. Single-flight.
    pub(crate) async fn resume_owed_now(&self) {
        let lock = { let mut locks = self.media_locks.lock().unwrap(); locks.entry("owed-resume".to_owned()).or_default().clone() };
        let Ok(_one) = lock.try_lock() else { return };
        if !self.is_signed_in() { return; } // a signed-out engine keeps the records for its next start
        let Some(account) = self.user_id() else { return };
        let now = now_ms();
        let due = self.owed_update(|l| { prune(l, &account, now); lease_due(l, now, RESUME_PASS_CAP) });
        if std::env::var_os("CL_OWED_DEBUG").is_some() { eprintln!("[owed] resume pass: {} due", due.len()); }
        let (_, alive) = self.timer_generation("owed_pass");
        let mut cache = PassCache::default();
        for o in due {
            // stop() / a sign-out while the pass runs ends it; what was leased stays stored for the next start.
            if !alive() || !self.is_signed_in() || self.user_id().as_deref() != Some(account.as_str()) { break; }
            let still_owed = self.owed_resume_one(&o, &mut cache).await;
            // Settled in ONE step: the handled epochs leave the stored entry and what the server still could not take
            // is recorded with the next attempt count (a kill before this point leaves the leased entry intact).
            self.owed_update(|l| { settle(l, &o); for e in still_owed { record(l, e); } });
        }
        let next = self.owed_update(|l| { prune(l, &account, now_ms()); earliest_due(l) });
        if let Some(at) = next { self.schedule_owed_resume((at - now_ms()).max(0)); }
    }

    /// Re-validate and re-deliver one owed entry. A failure records the remainder with the next attempt count.
    async fn owed_resume_one(&self, o: &OwedEntry, cache: &mut PassCache) -> Vec<OwedEntry> {
        // Another account's intent is never worked with this account's identity and token.
        if self.user_id().as_deref() != Some(o.account.as_str()) { return vec![]; }
        let retry = |epochs: Vec<u32>| resume_delay_ms(o.attempt + 1).map(|d| vec![OwedEntry { attempt: o.attempt + 1, next_at: now_ms() + d as i64, epochs, ..o.clone() }]).unwrap_or_default();
        let held = self.held_epochs(&o.channel_id);
        let epochs: Vec<u32> = o.epochs.iter().copied().filter(|e| held.contains(e)).collect();
        if epochs.is_empty() { return vec![]; }
        // The recipient is re-validated like a serve pass does, but ALWAYS against the server: the cached layout this
        // process starts with can be older than the app's last run (a channel restricted while it was closed). "Denied"
        // drops the entry; "could not ask" (a 5xx, a 429, no network yet) keeps it for the next resume.
        let viewers = match cache.viewers(self, &o.server_id, &o.channel_id).await { Some(v) => v, None => return retry(epochs) };
        let visible = viewers.get("all").and_then(Value::as_bool) == Some(true)
            || viewers.get("user_ids").and_then(Value::as_array).is_some_and(|a| a.iter().any(|x| x.as_str() == Some(o.user_id.as_str())));
        if !visible { return vec![]; }
        let devices = match cache.devices(self, &o.server_id, &o.user_id).await { Some(d) => d, None => return retry(epochs) };
        let target: Vec<Value> = devices.as_array().into_iter().flatten()
            .filter(|d| d.get("device_id").and_then(Value::as_str) == Some(o.device_id.as_str()))
            .map(|d| { let mut d = d.clone(); d["user_id"] = o.user_id.clone().into(); d })
            .collect();
        if target.is_empty() { return vec![]; }
        match self.distribute_channel_keys_inner(&o.server_id, &o.channel_id, &epochs, &target, &o.reason).await {
            Ok((_, owed)) => entries_from(&o.account, &o.server_id, &o.channel_id, &owed, &o.reason, o.attempt + 1, now_ms(), o.until),
            Err(_) => retry(epochs),
        }
    }
}

/// What one resume pass already asked the server: `/viewers` once per channel, `/devices` once per user (a rotation can
/// owe hundreds of entries on one channel; `/viewers` is on a 20-per-10-seconds bucket). `None` = the call failed.
#[derive(Default)]
struct PassCache { viewers: HashMap<(String, String), Option<Value>>, devices: HashMap<(String, String), Option<Value>> }
impl PassCache {
    async fn viewers(&mut self, e: &Engine, server: &str, channel: &str) -> Option<Value> {
        let k = (server.to_owned(), channel.to_owned());
        if let Some(v) = self.viewers.get(&k) { return v.clone(); }
        let v = e.api.request::<Value>(Method::GET, &format!("/servers/{server}/channels/{channel}/viewers"), None::<&()>, true).await.ok();
        self.viewers.insert(k, v.clone());
        v
    }
    async fn devices(&mut self, e: &Engine, server: &str, user: &str) -> Option<Value> {
        let k = (server.to_owned(), user.to_owned());
        if let Some(v) = self.devices.get(&k) { return v.clone(); }
        let v = e.api.request::<Value>(Method::GET, &format!("/servers/{server}/members/{user}/devices"), None::<&()>, true).await.ok();
        self.devices.insert(k, v.clone());
        v
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn entry(channel: &str, user: &str, dev: &str, epochs: &[u32], now: i64) -> OwedEntry {
        OwedEntry { account: "me".into(), server_id: "s".into(), channel_id: channel.into(), user_id: user.into(), device_id: dev.into(), epochs: epochs.to_vec(), reason: "request".into(), attempt: 0, next_at: now + 2_000, until: now + OWED_TTL_MS }
    }

    #[test]
    fn recording_merges_epochs_newest_first_and_keeps_the_later_expiry() {
        let mut l = vec![];
        record(&mut l, entry("c", "u", "d", &[2, 1], 1_000));
        record(&mut l, entry("c", "u", "d", &[3, 2], 5_000));
        record(&mut l, entry("c", "u", "other", &[1], 5_000));
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].epochs, vec![3, 2, 1]);
        assert_eq!(l[0].until, 1_000 + OWED_TTL_MS, "a merge never extends the life of what was owed before");
        assert_eq!(l[0].next_at, 3_000, "the earlier due time");
        record(&mut l, entry("c", "u", "x", &[], 0));
        assert_eq!(l.len(), 2, "nothing owed, nothing recorded");
    }

    #[test]
    fn the_list_is_bounded_and_keeps_what_expires_last() {
        let mut l = vec![];
        for i in 0..(OWED_MAX_ENTRIES + 50) { record(&mut l, entry("c", &format!("u{i}"), "d", &[1], i as i64 * 10)); }
        assert_eq!(l.len(), OWED_MAX_ENTRIES);
        assert!(l.iter().all(|o| o.until >= 50 * 10 + OWED_TTL_MS), "the oldest 50 were dropped");
    }

    #[test]
    fn expired_exhausted_and_foreign_entries_are_pruned() {
        let now = 10_000_000;
        let mut l = vec![entry("c1", "u", "d", &[1], now), entry("c2", "u", "d", &[1], now - OWED_TTL_MS - 1), entry("c3", "u", "d", &[1], now)];
        l[2].attempt = MAX_DISTRIBUTION_RESUMES;
        let mut other = entry("c4", "u", "d", &[1], now); other.account = "someone-else".into();
        l.push(other);
        assert_eq!(prune(&mut l, "me", now), 3, "expired, out of resumes, another account's");
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].channel_id, "c1");
    }

    #[test]
    fn due_entries_are_leased_not_removed_so_a_kill_mid_pass_loses_nothing() {
        let now = 100_000;
        let mut a = entry("a", "u", "d", &[1, 2], now); a.next_at = now - 1;
        let mut b = entry("b", "u", "d", &[1], now); b.next_at = now + 5_000;
        let mut l = vec![a, b];
        let due = lease_due(&mut l, now, 10);
        assert_eq!((due.len(), l.len()), (1, 2), "leased, still stored");
        assert_eq!(due[0].channel_id, "a");
        assert_eq!(l[0].next_at, now + RESUME_LEASE_MS, "another pass (or the next launch) may take it after the lease");
        assert!(lease_due(&mut l, now + 1, 10).is_empty(), "nobody takes a leased entry while its pass runs");
        assert_eq!(earliest_due(&l), Some(now + 5_000));
        assert_eq!(earliest_due(&[]), None);
        // Settled: only the handled epochs leave; one recorded meanwhile stays.
        l[0].epochs = vec![3, 2, 1];
        settle(&mut l, &due[0]);
        assert_eq!(l[0].epochs, vec![3]);
        settle(&mut l, &OwedEntry { epochs: vec![3], ..due[0].clone() });
        assert_eq!(l.len(), 1);
    }

    #[test]
    fn a_failed_delivery_becomes_one_entry_per_device_and_stops_after_the_last_resume() {
        let item = |u: &str, epoch: u32, devs: &[&str]| HandshakeItem { user_id: u.into(), epoch, envelopes: devs.iter().map(|d| serde_json::json!({ "device_id": d, "ciphertext_b64": "x" })).collect() };
        let owed = vec![item("u1", 3, &["d1", "d2"]), item("u1", 2, &["d1"]), item("u2", 3, &["d9"])];
        let e = entries_from("me", "s", "c", &owed, "request", 0, 1_000, 9_999_999);
        assert_eq!(e.len(), 3);
        let d1 = e.iter().find(|o| o.device_id == "d1").unwrap();
        assert_eq!(d1.epochs, vec![3, 2]);
        assert_eq!(d1.next_at, 1_000 + 2_000, "first resume after 2 s");
        assert!(entries_from("me", "s", "c", &owed, "request", MAX_DISTRIBUTION_RESUMES, 1_000, 9).is_empty(), "no resumes left: nothing is kept");
    }

    #[test]
    fn what_is_persisted_holds_no_key_material_or_envelope() {
        let item = HandshakeItem { user_id: "u".into(), epoch: 3, envelopes: vec![serde_json::json!({ "device_id": "d", "ciphertext_b64": "SECRET-ENVELOPE-BYTES" })] };
        let e = entries_from("me", "s", "c", &[item], "request", 0, 1, 2);
        let json = serde_json::to_string(&e).unwrap();
        assert!(!json.contains("SECRET-ENVELOPE-BYTES") && !json.contains("ciphertext"), "{json}");
    }

    // ── against a faked API, with a real recipient bundle and a restart ──────────────────

    use crate::key_pacing::tests::serve;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    pub(crate) fn bundle(dev: &str) -> Value {
        use cl_crypto::{encoding::b64, keys};
        let identity = keys::generate_ed25519();
        let (_spk, spk_pub) = keys::generate_x25519();
        let sig = keys::sign(&identity, &cl_crypto::encoding::from_b64(&spk_pub).unwrap());
        serde_json::json!({ "device_id": dev, "identity_pub_b64": b64(identity.verifying_key().as_bytes()), "spk_pub_b64": spk_pub, "sig_b64": b64(&sig) })
    }

    pub(crate) fn open_at(port: u16, path: &std::path::Path) -> Arc<Engine> {
        let e = Engine::open(crate::engine::EngineConfig {
            db_path: Some(path.to_path_buf()), db_key: [4; 32],
            api: cl_net::ApiConfig { base_url: format!("http://127.0.0.1:{port}/v1"), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(), platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
            device_name: "t".into(), media_dir: None,
        }).unwrap();
        e.ensure_identity().unwrap();
        e.persist_session("user-a", cl_net::TokenPair { access: "a".into(), refresh: "r".into() }).unwrap();
        e.with_store(|s| cl_store::repo::meta_set(s.conn(), crate::engine::keys::DEVICE_ID, "dev-1").unwrap());
        e.api.set_device_id(Some("dev-1".into()));
        e
    }

    pub(crate) fn hold(e: &Engine, channel: &str, epochs: &[i64]) {
        for ep in epochs { e.update_keyring(channel, |kr| kr.set(channel, *ep, &cl_crypto::encoding::b64(&[*ep as u8; 32]), &cl_crypto::time::to_iso(now_ms() + 86_400_000), None).unwrap()).unwrap(); }
    }

    pub(crate) fn count(log: &Arc<Mutex<Vec<String>>>, needle: &str) -> usize { log.lock().unwrap().iter().filter(|l| l.contains(needle)).count() }

    fn api(fail: Arc<AtomicBool>, devices: Value) -> impl Fn(&str, &str, usize) -> (u16, String) + Send + Sync + 'static {
        move |m, p, _| match (m, p) {
            ("POST", p) if p.contains("key-handshake") => if fail.load(Ordering::SeqCst) { (500, "{}".into()) } else { (200, "{}".into()) },
            ("GET", p) if p.ends_with("/viewers") => (200, r#"{"all":true,"user_ids":[]}"#.into()),
            ("GET", p) if p.contains("/members/u2/devices") => (200, devices.to_string()),
            _ => (200, "{}".into()),
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_delivery_the_server_could_not_take_survives_a_restart_and_is_finished_after_start() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.db");
        let fail = Arc::new(AtomicBool::new(true));
        let log = Arc::new(Mutex::new(vec![]));
        let target = bundle("dev-2");
        let port = serve(log.clone(), api(fail.clone(), serde_json::json!([target.clone()]))).await;
        // First run: the server is struggling; the delivery ends owed.
        {
            let e = open_at(port, &path);
            hold(&e, "c", &[1, 2, 3]);
            let mut t = target.clone(); t["user_id"] = "u2".into();
            let sent = e.distribute_channel_keys("s", "c", &[3, 2, 1], &[t], "request").await.unwrap();
            assert_eq!(sent, 0);
            let owed = e.owed_load();
            assert_eq!(owed.len(), 1, "{owed:?}");
            assert_eq!((owed[0].user_id.as_str(), owed[0].device_id.as_str(), owed[0].epochs.clone(), owed[0].attempt), ("u2", "dev-2", vec![3, 2, 1], 0));
            // Nothing readable lands on disk: the main file AND the write-ahead log / shared memory are all scanned.
            drop(e);
        }
        for f in std::fs::read_dir(dir.path()).unwrap() {
            let bytes = std::fs::read(f.unwrap().path()).unwrap();
            assert!(bytes.windows(5).all(|w| w != b"dev-2"), "the owed row is encrypted at rest (db, wal and shm)");
        }
        // Second run, the server recovered. Not due yet (the first resume waits 2 s): a pass sends nothing early.
        fail.store(false, Ordering::SeqCst);
        let e2 = open_at(port, &path);
        assert_eq!(e2.owed_load().len(), 1, "the owed record came back from the encrypted store");
        let before = count(&log, "key-handshake");
        // Due now. The APP's relaunch path is `start()`: it must finish the delivery on its own (4 s after start).
        e2.owed_update(|l| for o in l.iter_mut() { o.next_at = 0; });
        e2.start();
        for _ in 0..200 {
            if e2.owed_load().is_empty() { break; }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        assert!(e2.owed_load().is_empty(), "start() resumed the owed delivery");
        assert!(count(&log, "POST /v1/servers/s/key-handshake") > before, "and it posted the keys");
        assert!(count(&log, "/viewers") >= 1 && count(&log, "/members/u2/devices") >= 1, "the recipient was re-validated against the server first");
        e2.stop();
    }

    fn resume_api(viewers: (u16, &'static str), devices: Value, hs: Arc<AtomicBool>) -> impl Fn(&str, &str, usize) -> (u16, String) + Send + Sync + 'static {
        move |m, p, _| match (m, p) {
            ("POST", p) if p.contains("key-handshake") => if hs.load(Ordering::SeqCst) { (500, "{}".into()) } else { (200, "{}".into()) },
            ("GET", p) if p.ends_with("/viewers") => (viewers.0, viewers.1.into()),
            ("GET", p) if p.contains("/devices") => (200, devices.to_string()),
            _ => (200, "{}".into()),
        }
    }

    fn owe(e: &Engine, channel: &str, user: &str, dev: &str) {
        let mut o = entry(channel, user, dev, &[1], now_ms());
        o.account = "user-a".into(); o.next_at = 0;
        e.owed_update(|l| record(l, o));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_viewers_error_or_throttle_keeps_the_owed_delivery_but_a_denial_drops_it() {
        for status in [500u16, 429] {
            let log = Arc::new(Mutex::new(vec![]));
            let port = serve(log.clone(), resume_api((status, "{}"), serde_json::json!([bundle("dev-2")]), Arc::new(AtomicBool::new(false)))).await;
            let dir = tempfile::tempdir().unwrap();
            let e = open_at(port, &dir.path().join("c.db"));
            hold(&e, "c", &[1]);
            owe(&e, "c", "u2", "dev-2");
            e.resume_owed_now().await;
            let l = e.owed_load();
            assert_eq!(l.len(), 1, "could not ask ({status}): the entry stays for the next resume");
            assert_eq!(l[0].attempt, 1);
            assert_eq!(count(&log, "key-handshake"), 0);
        }
        // A real answer that excludes the member: dropped, nothing sent.
        let log = Arc::new(Mutex::new(vec![]));
        let port = serve(log.clone(), resume_api((200, r#"{"all":false,"user_ids":["someone-else"]}"#), serde_json::json!([bundle("dev-2")]), Arc::new(AtomicBool::new(false)))).await;
        let dir = tempfile::tempdir().unwrap();
        let e = open_at(port, &dir.path().join("c.db"));
        hold(&e, "c", &[1]);
        owe(&e, "c", "u2", "dev-2");
        e.resume_owed_now().await;
        assert!(e.owed_load().is_empty() && count(&log, "key-handshake") == 0);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_resume_trusts_the_server_not_a_stale_cached_view_scope() {
        // The cached layout says "visible to all" (as it was when the app last ran); the server now says restricted.
        let log = Arc::new(Mutex::new(vec![]));
        let port = serve(log.clone(), resume_api((200, r#"{"all":false,"user_ids":["someone-else"]}"#), serde_json::json!([bundle("dev-2")]), Arc::new(AtomicBool::new(false)))).await;
        let dir = tempfile::tempdir().unwrap();
        let e = open_at(port, &dir.path().join("c.db"));
        hold(&e, "c", &[1]);
        let layout = crate::servers::ServerLayout { channels: vec![crate::servers::Channel { channel_id: "c".into(), server_id: "s".into(), kind: "text".into(), name: "x".into(), view_scope: "all".into(), ..Default::default() }], ..Default::default() };
        e.cache_put_pub("server_layout_v1:s", &layout).unwrap();
        owe(&e, "c", "u2", "dev-2");
        e.resume_owed_now().await;
        assert_eq!(count(&log, "key-handshake"), 0, "nothing is wrapped for a member the server says cannot see the channel");
        assert!(count(&log, "/viewers") >= 1, "the shortcut for a cached `all` is not taken on resume");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn one_pass_asks_viewers_once_per_channel_devices_once_per_user_and_is_capped() {
        let log = Arc::new(Mutex::new(vec![]));
        let port = serve(log.clone(), resume_api((200, r#"{"all":true,"user_ids":[]}"#), serde_json::json!([bundle("dev-2"), bundle("dev-3"), bundle("dev-4")]), Arc::new(AtomicBool::new(true)))).await;
        let dir = tempfile::tempdir().unwrap();
        let e = open_at(port, &dir.path().join("c.db"));
        hold(&e, "c", &[1]);
        for d in ["dev-2", "dev-3", "dev-4"] { owe(&e, "c", "u2", d); }
        e.resume_owed_now().await;
        assert_eq!(count(&log, "/viewers"), 1, "one /viewers GET for the channel, however many devices are owed");
        assert_eq!(count(&log, "/members/u2/devices"), 1, "one device list for the user");
        // The cap: more due entries than a pass takes leaves the rest due.
        let mut l: Vec<OwedEntry> = (0..RESUME_PASS_CAP + 10).map(|i| { let mut o = entry("c", &format!("u{i}"), "d", &[1], 0); o.next_at = 0; o }).collect();
        assert_eq!(lease_due(&mut l, 1, RESUME_PASS_CAP).len(), RESUME_PASS_CAP);
        assert_eq!(l.iter().filter(|o| o.next_at <= 1).count(), 10, "the rest stay due for the next pass");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn another_accounts_intent_is_dropped_never_served() {
        let log = Arc::new(Mutex::new(vec![]));
        let port = serve(log.clone(), resume_api((200, r#"{"all":true,"user_ids":[]}"#), serde_json::json!([bundle("dev-2")]), Arc::new(AtomicBool::new(false)))).await;
        let dir = tempfile::tempdir().unwrap();
        let e = open_at(port, &dir.path().join("c.db"));
        hold(&e, "c", &[1]);
        let mut foreign = entry("c", "u2", "dev-2", &[1], now_ms());
        foreign.account = "someone-else".into(); foreign.next_at = 0;
        e.owed_update(|l| record(l, foreign.clone()));
        e.resume_owed_now().await;
        assert_eq!(count(&log, "key-handshake"), 0, "another account's intent is dropped, not served");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_member_who_left_or_a_device_that_was_revoked_gets_nothing_on_resume() {
        let log = Arc::new(Mutex::new(vec![]));
        let fail = Arc::new(AtomicBool::new(false));
        let port = serve(log.clone(), api(fail, serde_json::json!([bundle("someone-elses-device")]))).await;
        let dir = tempfile::tempdir().unwrap();
        let e = open_at(port, &dir.path().join("c.db"));
        hold(&e, "c", &[1, 2]);
        let mut o = entry("c", "u2", "dev-2", &[2, 1], now_ms());
        o.account = "user-a".into(); o.next_at = 0;
        e.owed_update(|l| record(l, o));
        e.resume_owed_now().await;
        assert_eq!(count(&log, "key-handshake"), 0, "the device is no longer in the member's device list");
        assert!(e.owed_load().is_empty(), "and the record is dropped, not kept");
        // A channel the member can no longer see.
        let log2 = Arc::new(Mutex::new(vec![]));
        let port2 = serve(log2.clone(), |m, p, _| if m == "GET" && p.ends_with("/viewers") { (200, r#"{"all":false,"user_ids":["someone-else"]}"#.into()) } else { (200, "[]".into()) }).await;
        let e2 = open_at(port2, &dir.path().join("c2.db"));
        hold(&e2, "c", &[1]);
        let mut o = entry("c", "u2", "dev-2", &[1], now_ms());
        o.account = "user-a".into(); o.next_at = 0;
        e2.owed_update(|l| record(l, o));
        e2.resume_owed_now().await;
        assert_eq!(count(&log2, "key-handshake") + count(&log2, "/devices"), 0, "a member who lost access to the channel is not even asked about");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_resume_that_fails_again_counts_and_keeps_the_original_expiry_and_a_foreign_account_is_ignored() {
        let log = Arc::new(Mutex::new(vec![]));
        let fail = Arc::new(AtomicBool::new(true));
        let target = bundle("dev-2");
        let port = serve(log.clone(), api(fail, serde_json::json!([target]))).await;
        let dir = tempfile::tempdir().unwrap();
        let e = open_at(port, &dir.path().join("c.db"));
        hold(&e, "c", &[1]);
        let until = now_ms() + 60_000;
        let mut o = entry("c", "u2", "dev-2", &[1], now_ms());
        o.account = "user-a".into(); o.next_at = 0; o.until = until;
        let mut foreign = entry("c", "u3", "dev-3", &[1], now_ms());
        foreign.account = "another-account".into(); foreign.next_at = 0;
        e.owed_update(|l| { record(l, o); record(l, foreign); });
        e.resume_owed_now().await;
        let l = e.owed_load();
        assert_eq!(l.len(), 1, "the other account's record is dropped, never served");
        assert_eq!((l[0].attempt, l[0].until), (1, until), "one resume used; the expiry is the first failure's, not extended");
        assert!(l[0].next_at > now_ms() + 3_000, "the next resume waits longer (4 s)");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_rotation_whose_handshakes_fail_ends_with_a_persisted_owed_record() {
        let log = Arc::new(Mutex::new(vec![]));
        let mut t = bundle("dev-2"); t["user_id"] = "u2".into();
        let port = serve(log.clone(), move |m, p, _| match (m, p) {
            ("GET", p) if p.ends_with("/epoch") => (200, r#"{"epoch":1}"#.into()),
            ("POST", p) if p.ends_with("/epoch") => (200, r#"{"created":true}"#.into()),
            ("GET", p) if p.ends_with("/recipient-devices") => (200, serde_json::json!([t.clone()]).to_string()),
            ("POST", p) if p.contains("key-handshake") => (500, "{}".into()),
            _ => (200, "{}".into()),
        }).await;
        let dir = tempfile::tempdir().unwrap();
        let e = open_at(port, &dir.path().join("c.db"));
        hold(&e, "rc", &[1]);
        let layout = crate::servers::ServerLayout { channels: vec![crate::servers::Channel { channel_id: "rc".into(), server_id: "s".into(), kind: "text".into(), name: "x".into(), my_permissions: ((1u64 << 16) | (1 << 17)).to_string(), latest_epoch: 1, ..Default::default() }], ..Default::default() };
        e.cache_put_pub("server_layout_v1:s", &layout).unwrap();
        e.rotate_after_access_loss("s", "rc", "member_removed", None).await;
        let owed = e.owed_load();
        assert_eq!(owed.len(), 1, "{owed:?} (log: {:?})", log.lock().unwrap());
        assert_eq!((owed[0].device_id.as_str(), owed[0].epochs.clone()), ("dev-2", vec![2]));
    }
}
