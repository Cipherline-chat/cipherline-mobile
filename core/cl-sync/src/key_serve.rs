//! Holder-side key serving that keeps a running app answering key requests PROMPTLY and EXACTLY ONCE
//! (desktop `keyServePass`: jittered answer to `server:key_requested`, single-flight pass, never
//! re-sending what was just delivered). Pure helpers here are unit-tested; the engine glue is
//! `Engine::on_key_requested` / `spawn_key_serve_timer` and the guarded `serve_key_requests`
//! (channels.rs).
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use crate::engine::Engine;

/// Desktop `pickServeJitterMs`: 150..1200 ms before answering a push, so N holders spread out and
/// the first one to list-and-POST usually wins (the others then find the request closed).
pub fn serve_jitter_ms(seed: u64) -> u64 { 150 + seed % 1050 }

// ── member_join hand-off (desktop `runMemberJoinDistribution`, keyServePass.ts) ─────────────────────────

/// `server:member_joined` -> wait this long (plus up to `JOIN_HANDOFF_SPREAD_MS`) before deciding between handing off to the joiner's
/// own key requests and distributing on our own. A joiner files its first request ~0.3-1 s after the join.
pub const JOIN_HANDOFF_MIN_MS: u64 = 1_000;
pub const JOIN_HANDOFF_SPREAD_MS: u64 = 1_000;
/// ...and if it had filed nothing yet, look again after each of these (desktop RECHECK / LAST_CHECK / FINAL_CHECK). Only a joiner that has
/// filed nothing ~35 s after joining gets the one-shot distribution: firing it from every holder at a joiner that is merely slow is the herd.
pub const JOIN_HANDOFF_RECHECKS_MS: [u64; 3] = [3_000, 10_000, 20_000];

/// Desktop `pickJoinHandoffDelayMs`.
pub fn join_handoff_delay_ms(seed: u64) -> u64 { JOIN_HANDOFF_MIN_MS + seed % JOIN_HANDOFF_SPREAD_MS }

/// What one hand-off listing (`GET …/key-requests/pending?epochs=1&all=1&requester=<joiner>&summary=1`) says about the joiner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JoinerAsked {
    /// No request of the joiner's (open or just answered) is listed.
    Nothing,
    /// The joiner asked; `serve_now` = some of it is this member's to answer now (routed here or escalated). `None` = the API did not say.
    Asked { serve_now: Option<bool> },
}

/// Desktop `joinCheckRows` + the "theirs" filter: the API answers `{ asked, serve_now }` (summary) or, an API without `summary`, a row
/// list (only the joiner's rows count; a row without `serve_now` says nothing about it).
pub fn joiner_asked(data: &serde_json::Value, joiner: &str) -> JoinerAsked {
    if let Some(rows) = data.as_array() {
        let theirs: Vec<&serde_json::Value> = rows.iter().filter(|r| r.get("requester_user_id").and_then(serde_json::Value::as_str) == Some(joiner)).collect();
        if theirs.is_empty() { return JoinerAsked::Nothing; }
        let all_say_no = theirs.iter().all(|r| r.get("serve_now").and_then(serde_json::Value::as_bool) == Some(false));
        let any_says = theirs.iter().any(|r| r.get("serve_now").and_then(serde_json::Value::as_bool).is_some());
        return JoinerAsked::Asked { serve_now: if all_say_no { Some(false) } else if any_says { Some(true) } else { None } };
    }
    if data.get("asked").and_then(serde_json::Value::as_bool) != Some(true) { return JoinerAsked::Nothing; }
    JoinerAsked::Asked { serve_now: Some(data.get("serve_now").and_then(serde_json::Value::as_bool) == Some(true)) }
}

/// What `server:member_joined` did on this device (desktop `MemberJoinOutcome`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemberJoinOutcome {
    /// The joiner asked: answered through the serve pass (or nothing was ours to answer now).
    Handoff,
    /// The joiner asked for nothing: every held epoch was pushed to its devices.
    Distributed,
    /// The joiner has no device with a published bundle: nothing to wrap to.
    NoBundle,
    /// No listing was ever answered: nothing pushed blind at a failing API.
    Unknown,
    /// This device holds no key of the server's keyed channels: nothing to give.
    NothingHeld,
}

/// How long a delivered `(request, epoch)` is not re-sent while the request is still open (the
/// requester ACKs the newest epoch within seconds; a re-ask is a NEW request id and is served at once).
pub const SERVED_TTL_MS: i64 = 120_000;
/// Periodic sweep while the app runs (desktop: on open + hourly + on every reconnect).
pub const SWEEP_INTERVAL_SECS: u64 = 300;

fn ledger() -> &'static Mutex<HashMap<String, i64>> {
    static L: OnceLock<Mutex<HashMap<String, i64>>> = OnceLock::new();
    L.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Claim `(request_id, epoch)`: true the first time inside the window, false when it was already
/// delivered (so a second pass — push + reconnect + timer racing — sends nothing twice).
/// Forget every in-memory delivery record (account switch / sign-out: they name channel and device ids of the previous account).
pub fn reset_ledgers() {
    ledger().lock().unwrap_or_else(|e| e.into_inner()).clear();
    delivered().lock().unwrap_or_else(|e| e.into_inner()).clear();
    refused().lock().unwrap_or_else(|e| e.into_inner()).clear();
}

pub fn claim_delivery(request_id: &str, epoch: u32, now_ms: i64) -> bool {
    let mut l = ledger().lock().unwrap();
    if l.len() > 1024 { l.retain(|_, t| now_ms - *t < SERVED_TTL_MS); }
    let key = format!("{request_id}:{epoch}");
    match l.get(&key) {
        Some(t) if now_ms - *t < SERVED_TTL_MS => false,
        _ => { l.insert(key, now_ms); true }
    }
}

/// Give a claim back (the POST failed: the next pass must retry it).
pub fn release_delivery(request_id: &str, epoch: u32) { ledger().lock().unwrap().remove(&format!("{request_id}:{epoch}")); }

/// During a pass, re-list the open requests at most this often (desktop `SERVE_RELIST_INTERVAL_MS`).
pub const RELIST_INTERVAL_MS: i64 = 1_000;

/// Where in the (channel-sorted) list of open requests this device starts its walk (desktop
/// `walkOffsetFor`: FNV-1a of the device id). Holders answering the same joiner at the same moment would
/// otherwise all walk channel 1, 2, 3... in lock-step and each deliver every channel's newest epoch before
/// any re-list could show it the others' work; starting at a per-device point of the ring they cover
/// different channels first. Stable per device, so it needs no coordination.
pub fn walk_offset_for(device_id: &str) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    for u in device_id.encode_utf16() { h ^= u as u32; h = h.wrapping_mul(0x0100_0193); }
    h
}

/// `items` sorted by (channel, device) and rotated to start at `offset` (desktop `rotateWalk`).
pub fn rotate_walk<T>(mut items: Vec<T>, key: impl Fn(&T) -> String, offset: u32) -> Vec<T> {
    items.sort_by_key(|i| key(i));
    if items.is_empty() { return items; }
    let k = offset as usize % items.len();
    items.rotate_left(k);
    items
}

/// Should a pass drop this request because someone else answered it (desktop `answeredElsewhere`)? True
/// only when the request is no longer open AND this device neither owes it (a stopped pass of ours started
/// it) nor delivered its newest epoch (then the request closed on OUR envelope and its history is ours).
pub fn answered_elsewhere(open_now: bool, owed: bool, delivered_newest: bool) -> bool { !open_now && !owed && !delivered_newest }

fn delivered() -> &'static Mutex<HashMap<String, i64>> {
    static L: OnceLock<Mutex<HashMap<String, i64>>> = OnceLock::new();
    L.get_or_init(|| Mutex::new(HashMap::new()))
}
/// This holder handed `epoch` of `channel` to `device` (a request closes on the requester's ACK of the newest
/// epoch, so "we delivered the newest" is how a vanished request is recognised as ours).
pub fn note_delivered(channel_id: &str, device_id: &str, epoch: u32, now_ms: i64) {
    let mut l = delivered().lock().unwrap_or_else(|e| e.into_inner());
    if l.len() > 2048 { l.retain(|_, t| now_ms - *t < crate::key_owed::OWED_TTL_MS); }
    l.insert(format!("{channel_id}:{device_id}:{epoch}"), now_ms);
}
pub fn has_delivered(channel_id: &str, device_id: &str, epoch: u32, now_ms: i64) -> bool {
    delivered().lock().unwrap_or_else(|e| e.into_inner()).get(&format!("{channel_id}:{device_id}:{epoch}")).is_some_and(|t| now_ms - *t < crate::key_owed::OWED_TTL_MS)
}

/// How long a refusal (requester cannot view the channel / pinned-key mismatch) is remembered. The request stays OPEN on the
/// server (a holder never answers a refusal), so without this every pass - push, reconnect, timer, continuation - re-listed it,
/// re-asked `/viewers` and `/members/:u/devices`, and refused it again, several times a second on a busy server. Permissions can
/// change, so it is re-checked after this long; a refusal only ever withholds a key, so remembering one cannot widen who gets keys.
pub const REFUSAL_TTL_MS: i64 = 30_000;

fn refused() -> &'static Mutex<HashMap<String, i64>> {
    static L: OnceLock<Mutex<HashMap<String, i64>>> = OnceLock::new();
    L.get_or_init(|| Mutex::new(HashMap::new()))
}
/// Remember a refusal. Returns true the FIRST time inside the window (the caller counts / notes only then).
pub fn note_refused(channel_id: &str, user_id: &str, device_id: &str, now_ms: i64) -> bool {
    let mut l = refused().lock().unwrap_or_else(|e| e.into_inner());
    if l.len() > 1024 { l.retain(|_, t| now_ms - *t < REFUSAL_TTL_MS); }
    let key = format!("{channel_id}:{user_id}:{device_id}");
    let first = !l.get(&key).is_some_and(|t| now_ms - *t < REFUSAL_TTL_MS);
    if first { l.insert(key, now_ms); }
    first
}
pub fn refused_recently(channel_id: &str, user_id: &str, device_id: &str, now_ms: i64) -> bool {
    refused().lock().unwrap_or_else(|e| e.into_inner()).get(&format!("{channel_id}:{user_id}:{device_id}")).is_some_and(|t| now_ms - *t < REFUSAL_TTL_MS)
}
/// Desktop `carriesSenderKeys`: text AND Calls (huddle / legacy voice) channels hold a Sender Key.
pub fn carries_sender_keys(kind: &str) -> bool { matches!(kind, "text" | "huddle" | "voice") }

/// A Calls channel's room key derives from its CURRENT Sender Key; a call is live media, so there
/// is no history an older epoch could unlock (desktop `isCallsChannelKind`).
pub fn is_calls_kind(kind: &str) -> bool { matches!(kind, "huddle" | "voice") }

/// The epochs worth sending for a channel kind: everything held for text, only the newest for Calls.
pub fn epochs_for_kind(kind: &str, mut epochs: Vec<u32>) -> Vec<u32> {
    if is_calls_kind(kind) { epochs.sort_unstable(); epochs.into_iter().last().into_iter().collect() } else { epochs }
}

/// What a serve pass does with one request, from the channel's viewer list (channel-blank).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewVerdict { Serve, Refuse, Unanswered }

/// `viewers`: `None` = the server could not answer (offline / 5xx / 429); `Some(None)` = everyone can view; `Some(Some(ids))` =
/// only these members. Only a real answer can refuse: a 429 used to be read as "nobody can view", so a busy pass refused every
/// member asking (and remembered the refusal for [`REFUSAL_TTL_MS`]).
pub fn serve_view_verdict(viewers: Option<Option<&[String]>>, user_id: &str) -> ViewVerdict {
    match viewers {
        None => ViewVerdict::Unanswered,
        Some(None) => ViewVerdict::Serve,
        Some(Some(ids)) if ids.iter().any(|x| x == user_id) => ViewVerdict::Serve,
        Some(Some(_)) => ViewVerdict::Refuse,
    }
}

/// After a pass stopped on an unanswered check: past the server's 10 s limiter window, plus the usual jitter.
pub const SERVE_RETRY_MS: u64 = 11_000;

fn serve_retries() -> &'static Mutex<std::collections::HashSet<String>> {
    static S: OnceLock<Mutex<std::collections::HashSet<String>>> = OnceLock::new();
    S.get_or_init(Default::default)
}

impl Engine {
    /// A serve pass stopped because the server did not answer: run ONE more pass for this server later (never stacked).
    pub(crate) fn schedule_key_serve_retry(&self, server_id: &str) {
        if !serve_retries().lock().unwrap_or_else(|e| e.into_inner()).insert(server_id.to_owned()) { return; }
        let e = self.arc();
        let sid = server_id.to_owned();
        let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos() as u64).unwrap_or(0);
        tokio::spawn(async move {
            // Never sooner than the block the key / count passes share (`key_cooldown.rs`) still has to run.
            let wait = e.follow_up_wait_ms(if cfg!(test) { 50 * 100 } else { SERVE_RETRY_MS + serve_jitter_ms(seed) }).max(if cfg!(test) { 50 } else { 0 });
            tokio::time::sleep(std::time::Duration::from_millis(wait)).await;
            serve_retries().lock().unwrap_or_else(|e| e.into_inner()).remove(&sid);
            if e.is_signed_in() && !e.db_refused() { let _ = e.serve_key_requests(&sid).await; }
        });
    }

    /// `server:key_requested`: answer after a short jitter, one pass at a time.
    pub(crate) fn on_key_requested(&self, server_id: &str) {
        // phone-battery-keys (bg-wake-4's rule, which this one path missed): a backgrounded phone does not serve keys. The socket stays
        // open for a grace period after the app is put away, and every `server:key_requested` in that window started a serve pass
        // (a pending list + a viewers list per channel). Remembered, so the next foreground serves what it skipped (`catch_up_skipped_sweeps`).
        if self.backgrounded() && !crate::key_cooldown::disabled_for_tests() { self.bg_sweeps_skipped.store(true, std::sync::atomic::Ordering::Relaxed); return; }
        let e = self.arc();
        let sid = server_id.to_owned();
        let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos() as u64).unwrap_or(0);
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(serve_jitter_ms(seed))).await;
            if e.backgrounded() && !crate::key_cooldown::disabled_for_tests() { e.bg_sweeps_skipped.store(true, std::sync::atomic::Ordering::Relaxed); return; }
            let _ = e.serve_key_requests(&sid).await;
        });
    }

    /// While the app is running, sweep every server's open requests every few minutes (self-heals a
    /// missed push; the pass is single-flight and the ledger makes it idempotent, so it cannot storm).
    pub(crate) fn spawn_key_serve_timer(&self) {
        let me = self.me.clone();
        let (_, alive) = self.timer_generation("key_serve");
        let addr = self as *const Engine as usize;
        tokio::spawn(async move {
            let _loop = crate::key_rotation::LoopGuard::new(addr);
            while alive() {
                tokio::time::sleep(crate::key_rotation::timer_period(addr, SWEEP_INTERVAL_SECS)).await;
                if !alive() { break; } // retired while asleep (a newer start(), or stop())
                let Some(e) = me.upgrade() else { break };
                if !e.is_signed_in() { continue; }
                if !e.sweep_allowed() { continue; } // background: made up by `nudge` (battery)
                for sv in e.servers().unwrap_or_default() {
                    let _ = e.serve_key_requests(&sv.server_id).await;
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jitter_is_in_the_desktop_range() {
        for s in [0u64, 1, 1049, 1050, u64::MAX] { let j = serve_jitter_ms(s); assert!((150..1200).contains(&j), "{j}"); }
    }

    #[test]
    fn a_request_epoch_is_delivered_once_inside_the_window() {
        let t = 1_000_000;
        assert!(claim_delivery("req-a", 3, t));
        assert!(!claim_delivery("req-a", 3, t + 5_000), "a racing second pass sends nothing");
        assert!(claim_delivery("req-a", 4, t + 5_000), "another epoch of the same request is separate");
        assert!(claim_delivery("req-b", 3, t + 5_000), "a re-ask (new request id) is served at once");
        assert!(claim_delivery("req-a", 3, t + SERVED_TTL_MS + 1), "still open after the window: serve again");
        release_delivery("req-b", 3);
        assert!(claim_delivery("req-b", 3, t + 6_000), "a failed POST is retried");
    }

    #[test]
    fn the_walk_starts_at_a_per_device_point_of_the_ring_and_is_stable() {
        // FNV-1a 32 vectors (utf-16 code units == bytes for ascii).
        assert_eq!(walk_offset_for(""), 0x811c_9dc5);
        assert_eq!(walk_offset_for("a"), 0xe40c_292c);
        assert_eq!(walk_offset_for("foobar"), 0xbf9c_f968);
        let items = vec!["c3", "c1", "c2", "c0"];
        assert_eq!(rotate_walk(items.clone(), |s| s.to_string(), 0), vec!["c0", "c1", "c2", "c3"]);
        assert_eq!(rotate_walk(items.clone(), |s| s.to_string(), 1), vec!["c1", "c2", "c3", "c0"]);
        assert_eq!(rotate_walk(items.clone(), |s| s.to_string(), 6), vec!["c2", "c3", "c0", "c1"], "wraps");
        assert!(rotate_walk(Vec::<String>::new(), |s| s.clone(), 7).is_empty());
        // Two holders with different ids start at different channels (the point of it).
        let a = rotate_walk(vec!["c0", "c1", "c2", "c3", "c4", "c5"], |s| s.to_string(), walk_offset_for("holder-device-a"));
        let b = rotate_walk(vec!["c0", "c1", "c2", "c3", "c4", "c5"], |s| s.to_string(), walk_offset_for("holder-device-b"));
        assert_ne!(a[0], b[0]);
    }

    #[test]
    fn a_request_someone_else_closed_is_dropped_unless_it_is_ours() {
        assert!(answered_elsewhere(false, false, false), "closed, not ours: another holder answered it");
        assert!(!answered_elsewhere(true, false, false), "still open: serve it");
        assert!(!answered_elsewhere(false, true, false), "we owe it (a stopped pass of ours): the history is ours to finish");
        assert!(!answered_elsewhere(false, false, true), "it closed on OUR envelope: the history is ours to finish");
        note_delivered("ch-x", "dev-x", 5, 1_000);
        assert!(has_delivered("ch-x", "dev-x", 5, 2_000) && !has_delivered("ch-x", "dev-x", 6, 2_000));
        assert!(!has_delivered("ch-x", "dev-x", 5, 1_000 + crate::key_owed::OWED_TTL_MS + 1));
    }

    #[test]
    fn calls_channels_carry_keys_but_only_the_newest_epoch() {
        assert!(carries_sender_keys("text") && carries_sender_keys("huddle") && carries_sender_keys("voice"));
        assert!(!carries_sender_keys("dm"));
        assert_eq!(epochs_for_kind("text", vec![1, 2, 3]), vec![1, 2, 3]);
        assert_eq!(epochs_for_kind("huddle", vec![2, 5, 3]), vec![5]);
        assert!(epochs_for_kind("voice", vec![]).is_empty());
    }

    // ── a serve pass with several open requests, against a faked API ─────────────────────

    use crate::key_owed::tests::{bundle, count, hold, open_at};
    use std::sync::Arc;

    /// Three open requests of one requesting device (channels `<p>1..3`). `later` is what every listing after the
    /// first one returns (the requests other holders closed in the meantime).
    fn pass_route(p: &'static str, later_all_open: bool, log: Arc<Mutex<Vec<String>>>) -> impl Fn(&str, &str, usize) -> (u16, String) + Send + Sync + 'static {
        let dev = bundle("dev-9");
        move |m, path, _| {
            let all = format!(r#"[{}]"#, (1..=3).map(|i| format!(r#"{{"request_id":"{p}r{i}","channel_id":"{p}{i}","requester_user_id":"u2","requester_device_id":"dev-9","created_at":"t","epochs":[2,1]}}"#)).collect::<Vec<_>>().join(","));
            match (m, path) {
                ("GET", x) if x.contains("key-requests/pending") => {
                    let n = log.lock().unwrap().iter().filter(|l| l.contains("key-requests/pending")).count();
                    (200, if n <= 1 || later_all_open { all } else { "[]".into() })
                }
                ("GET", x) if x.ends_with("/viewers") => (200, r#"{"all":true,"user_ids":[]}"#.into()),
                ("GET", x) if x.contains("/members/u2/devices") => (200, serde_json::json!([dev.clone()]).to_string()),
                ("POST", x) if x.contains("key-handshake") => { std::thread::sleep(std::time::Duration::from_millis(1_150)); (200, "{}".into()) }
                _ => (200, "{}".into()),
            }
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_pass_drops_the_requests_another_holder_closed_while_it_was_busy() {
        let log = Arc::new(Mutex::new(vec![]));
        let port = crate::key_pacing::tests::serve(log.clone(), pass_route("fa", false, log.clone())).await;
        let dir = tempfile::tempdir().unwrap();
        let e = open_at(port, &dir.path().join("c.db"));
        for i in 1..=3 { hold(&e, &format!("fa{i}"), &[1, 2]); }
        e.serve_key_requests("s").await.unwrap();
        assert_eq!(count(&log, "POST /v1/servers/s/key-handshake"), 1, "the first request took over a second; the re-list then showed the others closed (answered elsewhere)");
        assert!(count(&log, "key-requests/pending") >= 2, "the pass re-listed mid-way");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn control_requests_that_stay_open_are_all_served() {
        let log = Arc::new(Mutex::new(vec![]));
        let port = crate::key_pacing::tests::serve(log.clone(), pass_route("fb", true, log.clone())).await;
        let dir = tempfile::tempdir().unwrap();
        let e = open_at(port, &dir.path().join("c.db"));
        for i in 1..=3 { hold(&e, &format!("fb{i}"), &[1, 2]); }
        e.serve_key_requests("s").await.unwrap();
        assert_eq!(count(&log, "POST /v1/servers/s/key-handshake"), 3, "still open after the re-list: this holder answers each");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_closed_request_whose_newest_epoch_this_holder_delivered_keeps_its_history() {
        let log = Arc::new(Mutex::new(vec![]));
        let port = crate::key_pacing::tests::serve(log.clone(), pass_route("fc", false, log.clone())).await;
        let dir = tempfile::tempdir().unwrap();
        let e = open_at(port, &dir.path().join("c.db"));
        for i in 1..=3 { hold(&e, &format!("fc{i}"), &[1, 2]); }
        // We already sent the newest epoch of two of them (the request closed on OUR envelope): their history is ours.
        for i in 2..=3 { note_delivered(&format!("fc{i}"), "dev-9", 2, cl_net::api::now_ms()); }
        e.serve_key_requests("s").await.unwrap();
        // The first request of this holder's walk is always served; the others only if they are ours.
        let first = rotate_walk(vec!["fc1".to_string(), "fc2".into(), "fc3".into()], |s| format!("{s}:dev-9"), walk_offset_for("dev-1")).remove(0);
        assert_eq!(count(&log, "POST /v1/servers/s/key-handshake"), if first == "fc1" { 3 } else { 2 }, "two are ours to finish; fc1 (not ours) only when it leads the walk ({first})");
    }

    // ── sec-fix-core H2 ──────────────────────────────────────────────────────────────────

    fn one_request(p: &'static str, dev: serde_json::Value, viewers: &'static str, log: Arc<Mutex<Vec<String>>>) -> impl Fn(&str, &str, usize) -> (u16, String) + Send + Sync + 'static {
        let n = std::sync::atomic::AtomicUsize::new(0);
        move |m, path, _| match (m, path) {
            // A fresh request id per listing (the delivery ledger is process-wide, and a second pass must not be deduped).
            ("GET", x) if x.contains("key-requests/pending") => (200, format!(r#"[{{"request_id":"{p}r{}","channel_id":"{p}1","requester_user_id":"u2","requester_device_id":"dev-9","created_at":"t","epochs":[2,1]}}]"#, n.fetch_add(1, std::sync::atomic::Ordering::Relaxed))),
            ("GET", x) if x.ends_with("/viewers") => (200, viewers.into()),
            ("GET", x) if x.contains("/members/u2/devices") => (200, serde_json::json!([dev.clone()]).to_string()),
            _ => { let _ = &log; (200, "{}".into()) }
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_requester_device_whose_listed_key_differs_from_its_pin_is_never_served() {
        let log = Arc::new(Mutex::new(vec![]));
        let dev = bundle("dev-9");
        let port = crate::key_pacing::tests::serve(log.clone(), one_request("ha", dev.clone(), r#"{"all":true,"user_ids":[]}"#, log.clone())).await;
        let dir = tempfile::tempdir().unwrap();
        let e = open_at(port, &dir.path().join("c.db"));
        hold(&e, "ha1", &[1, 2]);
        // Control: unpinned -> first sight of a member's device is served (a new member reading history).
        e.serve_key_requests("s").await.unwrap();
        assert_eq!(count(&log, "POST /v1/servers/s/key-handshake"), 1);
        // The phone has PINNED a different key for that very device: the server's bundle is not who it was.
        e.with_store(|s| cl_store::repo::set_pin(s.conn(), "u2", "dev-9", "some-other-key", 1)).unwrap();
        e.serve_key_requests("s").await.unwrap();
        assert_eq!(count(&log, "POST /v1/servers/s/key-handshake"), 1, "no second key handshake: nothing was wrapped to the swapped bundle");
        assert!(e.key_diagnostics_lines().iter().any(|l| l.contains("channel keys served to others: 1 requests") && l.contains("refused: 1")), "{:?}", e.key_diagnostics_lines());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_viewers_list_is_asked_even_when_the_cached_layout_says_everyone_may_view() {
        let log = Arc::new(Mutex::new(vec![]));
        let port = crate::key_pacing::tests::serve(log.clone(), one_request("hb", bundle("dev-9"), r#"{"all":false,"user_ids":["someone-else"]}"#, log.clone())).await;
        let dir = tempfile::tempdir().unwrap();
        let e = open_at(port, &dir.path().join("c.db"));
        hold(&e, "hb1", &[1, 2]);
        e.serve_key_requests("s").await.unwrap();
        assert!(count(&log, "/viewers") >= 1, "the server is asked every pass");
        assert_eq!(count(&log, "POST /v1/servers/s/key-handshake"), 0, "a requester the server does not list as a viewer gets nothing");
    }

    #[test]
    fn only_a_real_viewer_answer_refuses() {
        let ids = vec!["u1".to_string()];
        assert_eq!(serve_view_verdict(Some(None), "u2"), ViewVerdict::Serve);
        assert_eq!(serve_view_verdict(Some(Some(&ids)), "u1"), ViewVerdict::Serve);
        assert_eq!(serve_view_verdict(Some(Some(&ids)), "u2"), ViewVerdict::Refuse);
        assert_eq!(serve_view_verdict(None, "u1"), ViewVerdict::Unanswered, "a 429 / 5xx / offline is no answer, not 'nobody may view'");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_rate_limited_viewers_list_is_not_a_refusal_and_the_requests_are_served_on_the_retry() {
        // channel-blank: the owner's phone noted "refused: requester cannot view the channel" 97 times in one pass (refused: 368):
        // `/viewers` is limited to 20 per 10 s and every 429 was read as an empty viewer list, so members' fresh devices were refused.
        let log = Arc::new(Mutex::new(vec![]));
        let dev = bundle("dev-9");
        let limited = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let l2 = limited.clone();
        let n = std::sync::atomic::AtomicUsize::new(0);
        let port = crate::key_pacing::tests::serve(log.clone(), move |m, path, _| match (m, path) {
            ("GET", x) if x.contains("key-requests/pending") => (200, format!(r#"[{{"request_id":"rl{}","channel_id":"rl1","requester_user_id":"u2","requester_device_id":"dev-9","created_at":"t","epochs":[2,1]}}]"#, n.fetch_add(1, std::sync::atomic::Ordering::Relaxed))),
            ("GET", x) if x.ends_with("/viewers") && l2.load(std::sync::atomic::Ordering::Relaxed) => (503, "{}".into()),
            ("GET", x) if x.ends_with("/viewers") => (200, r#"{"all":true,"user_ids":[]}"#.into()),
            ("GET", x) if x.contains("/members/u2/devices") => (200, serde_json::json!([dev.clone()]).to_string()),
            _ => (200, "{}".into()),
        }).await;
        let dir = tempfile::tempdir().unwrap();
        let e = open_at(port, &dir.path().join("c.db"));
        hold(&e, "rl1", &[1, 2]);
        e.serve_key_requests("s").await.unwrap();
        assert_eq!(count(&log, "POST /v1/servers/s/key-handshake"), 0, "nothing served while the server cannot say who may view");
        assert!(!refused_recently("rl1", "u2", "dev-9", cl_net::api::now_ms()), "and nothing refused (a refusal is remembered for 30 s)");
        assert!(e.key_diagnostics_lines().iter().all(|l| !l.contains("refused: 1")), "{:?}", e.key_diagnostics_lines());
        // The limiter lifts: the retry pass this one scheduled (50 ms in tests) serves it.
        limited.store(false, std::sync::atomic::Ordering::Relaxed);
        for _ in 0..100 { if count(&log, "POST /v1/servers/s/key-handshake") > 0 { break; } tokio::time::sleep(std::time::Duration::from_millis(50)).await; }
        assert_eq!(count(&log, "POST /v1/servers/s/key-handshake"), 1, "served on the scheduled retry");
    }

    #[test]
    fn one_request_is_bounded_to_the_newest_hundred_epochs() {
        let mut wanted: Vec<u32> = (1..=250).collect();
        wanted.sort_unstable_by(|a, b| b.cmp(a));
        wanted.truncate(crate::channels::MAX_EPOCHS_PER_REQUEST);
        assert_eq!((wanted.len(), wanted[0], *wanted.last().unwrap()), (100, 250, 151));
    }

    #[test]
    fn a_refusal_is_remembered_for_the_window_then_rechecked() {
        assert!(!refused_recently("rt-c1", "rt-u1", "rt-d1", 1_000));
        assert!(note_refused("rt-c1", "rt-u1", "rt-d1", 1_000), "first refusal is the one that is counted and noted");
        assert!(!note_refused("rt-c1", "rt-u1", "rt-d1", 1_000 + REFUSAL_TTL_MS - 1), "inside the window: silent");
        assert!(refused_recently("rt-c1", "rt-u1", "rt-d1", 1_000 + REFUSAL_TTL_MS - 1));
        assert!(!refused_recently("rt-c1", "rt-u1", "rt-d2", 1_500), "another device is its own question");
        assert!(!refused_recently("rt-c2", "rt-u1", "rt-d1", 1_500), "another channel too");
        assert!(!refused_recently("rt-c1", "rt-u1", "rt-d1", 1_000 + REFUSAL_TTL_MS), "after the window the permission is asked again");
        assert!(note_refused("rt-c1", "rt-u1", "rt-d1", 1_000 + REFUSAL_TTL_MS), "and a new refusal is counted again");
    }
}
