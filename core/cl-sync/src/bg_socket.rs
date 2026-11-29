//! battery-3: a backgrounded app does not hold a live socket.
//!
//! In the background delivery is by PUSH, not by the WebSocket: the server pushes a content-free wake to any device without a foreground
//! socket (an `active:false` socket does not count, `push.service.ts`), and `Engine::on_wake` then pulls, decrypts and notifies over HTTP.
//! The socket therefore adds nothing in the background except cost: a heartbeat every 15 s (radio + CPU wake-up), the OS freezing / cutting it
//! every few minutes and the ~64-request reconnect pass that follows each cut (battery-2 measured both on the emulator, and the owner's phone
//! reset its socket every 1-5 minutes).
//!
//! The rule: [`BG_GRACE_MS`] after the app reports itself backgrounded (`set_attention(false)`), the gateway is paused (socket closed, no
//! heartbeat, no redial) unless something needs it — an active or ringing call. Coming back (`set_attention(true)` / `nudge`) resumes it at
//! once; a call that starts while paused resumes it and re-arms the grace. A push wake never touches the gateway. The grace keeps a short
//! trip out of the app (a share sheet, the app switcher, a permission prompt) from closing and re-opening the socket.
//!
//! This file also keeps the content-free background-activity counters (`bg_activity.rs`) that Settings > Advanced shows.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cl_net::gateway::ConnState;
use cl_store::repo;

use crate::bg_activity::{BgActivity, BgSummary, META_KEY};
use crate::engine::{Engine, EngineEvent};

/// How long a backgrounded app keeps its socket before the gateway is paused.
pub const BG_GRACE_MS: u64 = 60_000;

pub(crate) struct BgSocket {
    /// Bumped on every arm / cancel: a grace timer that finds a different value is stale and does nothing.
    gen: AtomicU64,
    /// The gateway was paused by the grace (and not resumed since).
    paused: AtomicBool,
    /// The grace; lowered only by tests.
    grace_ms: AtomicU64,
    /// The last gateway state said `Open`.
    sock_open: AtomicBool,
    loaded: AtomicBool,
    activity: Mutex<BgActivity>,
}

impl Default for BgSocket {
    fn default() -> Self {
        Self { gen: AtomicU64::new(0), paused: AtomicBool::new(false), grace_ms: AtomicU64::new(BG_GRACE_MS), sock_open: AtomicBool::new(false), loaded: AtomicBool::new(false), activity: Mutex::new(BgActivity::default()) }
    }
}

/// What the grace timer does when it fires. Pure, for the tests.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum GraceVerdict {
    /// Not backgrounded any more (or a newer arm replaced this timer): stop.
    Stale,
    /// A call is ringing or running: keep the socket, look again after another grace.
    Keep,
    /// Close it.
    Pause,
}

pub(crate) fn grace_verdict(still_armed: bool, in_background: bool, call_busy: bool) -> GraceVerdict {
    if !still_armed || !in_background { GraceVerdict::Stale } else if call_busy { GraceVerdict::Keep } else { GraceVerdict::Pause }
}

impl Engine {
    fn bg_now() -> i64 { cl_net::api::now_ms() }

    /// Something needs the live socket while the app is backgrounded: a call that rings or runs (call events ride the socket), or an
    /// own-device history transfer that is being set up or running (its control messages ride the socket; xfer-bg, `near_wants_socket`).
    fn socket_wanted_in_background(&self) -> bool {
        self.active_call().is_some() || !self.incoming_calls().is_empty() || self.near_wants_socket()
    }

    /// `set_attention(Some(false))`: start the grace.
    pub(crate) fn bg_socket_arm(&self) {
        if !self.bg_gate.load(Ordering::Relaxed) { return }
        let gen = self.bgs.gen.fetch_add(1, Ordering::SeqCst) + 1;
        // `set_attention` is called from the platform's UI thread, which is not inside the runtime.
        let Some(handle) = self.own_rt() else { return };
        let _in_runtime = handle.enter();
        let me = self.me.clone();
        tokio::spawn(async move {
            loop {
                let grace = match me.upgrade() { Some(e) => e.bgs.grace_ms.load(Ordering::Relaxed), None => return };
                tokio::time::sleep(Duration::from_millis(grace)).await;
                let Some(e) = me.upgrade() else { return };
                let verdict = grace_verdict(e.bgs.gen.load(Ordering::SeqCst) == gen, e.in_background.load(Ordering::Relaxed), e.socket_wanted_in_background());
                match verdict {
                    GraceVerdict::Stale => return,
                    GraceVerdict::Keep => continue,
                    GraceVerdict::Pause => {
                        let paused = {
                            let slot = e.gateway.lock().unwrap();
                            match slot.as_ref() { Some(g) => { g.pause(); true } None => false }
                        };
                        if paused {
                            e.bgs.paused.store(true, Ordering::SeqCst);
                            // offline-banner: the app may have come back between the verdict above and the pause just sent (its
                            // `bg_socket_foreground` then saw nothing paused and resumed nothing): resume now, or the socket stays closed
                            // under a foreground app and the headers read "Offline" for good.
                            if !e.in_background.load(Ordering::SeqCst) { e.bg_socket_foreground(); return; }
                            e.emit(EngineEvent::Diagnostic(format!("Background: socket closed after {} s; pushes deliver from here", grace / 1000)));
                            e.bg_with(|a, now| { a.note_grace_close(now); true });
                        }
                        return;
                    }
                }
            }
        });
    }

    /// `set_attention(Some(true))`: the app is back; any grace in flight is void and a paused gateway resumes.
    pub(crate) fn bg_socket_foreground(&self) {
        self.bgs.gen.fetch_add(1, Ordering::SeqCst);
        if self.bgs.paused.swap(false, Ordering::SeqCst) {
            if let Some(g) = self.gateway.lock().unwrap().as_ref() { g.resume(); }
        }
    }

    /// The gateway left `Paused` by itself (`nudge`) or for a call: if the app is still backgrounded, the grace starts over so the socket
    /// does not stay up for ever.
    pub(crate) fn bg_socket_unpaused(&self) {
        if self.bgs.paused.swap(false, Ordering::SeqCst) && self.in_background.load(Ordering::Relaxed) { self.bg_socket_arm(); }
    }

    /// An own-device transfer session started: like a call, it needs the socket whatever the app's lifecycle says (xfer-bg).
    pub(crate) fn bg_socket_for_near(&self) { self.bg_socket_for_call() }

    /// A call began or is ringing: it needs the socket whatever the app's lifecycle says.
    pub(crate) fn bg_socket_for_call(&self) {
        if self.bgs.paused.swap(false, Ordering::SeqCst) {
            if let Some(g) = self.gateway.lock().unwrap().as_ref() { g.resume(); }
            if self.in_background.load(Ordering::Relaxed) { self.bg_socket_arm(); }
        }
    }

    // ── counters ───────────────────────────────────────────────────────────────────────────────

    /// Run `f` on the counters (loaded from the store on first use); `true` from `f` = persist.
    fn bg_with<R>(&self, f: impl FnOnce(&mut BgActivity, i64) -> R) -> R where R: BgPersist {
        self.bg_load_once();
        let (r, json) = {
            let mut a = self.bgs.activity.lock().unwrap();
            let r = f(&mut a, Self::bg_now());
            let json = if r.persist() { Some(a.to_json()) } else { None };
            (r, json)
        };
        if let Some(j) = json { let _ = self.with_store(|s| repo::meta_set(s.conn(), META_KEY, &j)); }
        r
    }

    /// Count the API requests made while the app is not on screen (a cold push wake included: it never reports a foreground).
    pub(crate) fn bg_install_tap(self: &Arc<Self>) {
        let me = Arc::downgrade(self);
        let _ = cl_net::api::set_request_tap(Box::new(move |m, p| { if let Some(e) = me.upgrade() { e.bg_note_request(m, p); } }));
    }

    /// offline-banner: tell the connection judge whether a request reached the server (a socket that cannot open while REST works is not offline).
    pub(crate) fn conn_install_reach_tap(self: &Arc<Self>) {
        let me = Arc::downgrade(self);
        let _ = cl_net::api::set_reach_tap(Box::new(move |reached| { if let Some(e) = me.upgrade() { e.conn_note_reach(reached); } }));
    }

    fn bg_note_request(&self, method: &str, path: &str) {
        if !self.bg_gate.load(Ordering::Relaxed) || self.own_sync.foreground.load(Ordering::Relaxed) { return }
        self.bg_load_once();
        self.bgs.activity.lock().unwrap().note_request(Self::bg_now(), method, path);
    }

    fn bg_load_once(&self) {
        if !self.bgs.loaded.swap(true, Ordering::SeqCst) {
            let stored = self.meta(META_KEY).ok().flatten();
            if let Some(s) = stored { *self.bgs.activity.lock().unwrap() = BgActivity::from_json(&s); }
        }
    }

    /// Write the counters now (the requests are only counted in memory as they happen).
    pub(crate) fn bg_flush(&self) {
        self.bg_with(|_, _| true);
    }

    /// A push wake (data message) is being handled.
    pub(crate) fn bg_note_wake(&self) {
        self.bg_with(|a, now| { a.note_wake(now); true });
    }

    /// The gateway's state changed (every state event passes here).
    pub(crate) fn bg_note_state(&self, s: &ConnState) {
        let open = *s == ConnState::Open;
        self.bgs.sock_open.store(open, Ordering::Relaxed);
        if !self.in_background.load(Ordering::Relaxed) { return }
        self.bg_with(|a, now| {
            match s {
                ConnState::Open => { a.note_reconnect(now); a.set_bg_open(now, true); true }
                ConnState::Connecting => { a.note_dial(now); true }
                _ => a.set_bg_open(now, false),
            }
        });
    }

    /// The app moved between foreground and background: time with an open socket counts only while backgrounded.
    pub(crate) fn bg_note_attention(&self, foreground: bool) {
        let open = self.bgs.sock_open.load(Ordering::Relaxed);
        self.bg_with(|a, now| a.set_bg_open(now, open && !foreground));
    }

    /// The last 24 hours, for the diagnostics screen.
    pub fn bg_activity_summary(&self) -> BgSummary {
        self.bg_with(|a, now| NoPersist(a.summary(now))).0
    }
}

/// `bg_with`'s closure result: whether to write the counters back.
pub(crate) trait BgPersist { fn persist(&self) -> bool; }
impl BgPersist for bool { fn persist(&self) -> bool { *self } }
pub(crate) struct NoPersist<T>(pub T);
impl<T> BgPersist for NoPersist<T> { fn persist(&self) -> bool { false } }

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering::Relaxed;
    use std::sync::Arc;
    use cl_net::api::ApiConfig;
    use crate::engine::EngineConfig;

    #[test]
    fn the_grace_verdict() {
        assert_eq!(grace_verdict(true, true, false), GraceVerdict::Pause);
        assert_eq!(grace_verdict(true, true, true), GraceVerdict::Keep, "a call keeps the socket");
        assert_eq!(grace_verdict(false, true, false), GraceVerdict::Stale, "a newer arm / a foreground return voids it");
        assert_eq!(grace_verdict(true, false, false), GraceVerdict::Stale, "back on screen");
        assert_eq!(grace_verdict(false, false, true), GraceVerdict::Stale);
    }

    fn eng() -> Arc<Engine> {
        Engine::open(EngineConfig {
            db_path: None, db_key: [3; 32],
            api: ApiConfig { base_url: "http://127.0.0.1:1/v1".into(), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(), platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
            device_name: "t".into(), media_dir: None,
        }).unwrap()
    }

    /// A started engine whose gateway keeps failing to dial (nothing listens): its raw state is what the gateway is doing.
    async fn started(grace_ms: u64) -> Arc<Engine> {
        let e = eng();
        e.set_runtime_handle(tokio::runtime::Handle::current());
        e.bg_gate.store(true, Relaxed);
        e.bgs.grace_ms.store(grace_ms, Relaxed);
        e.start();
        e
    }

    async fn paused_within(e: &Arc<Engine>, ms: u64) -> bool {
        let end = std::time::Instant::now() + Duration::from_millis(ms);
        while std::time::Instant::now() < end {
            if e.connection_raw().starts_with("Paused") { return true }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        false
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_backgrounded_app_closes_the_socket_after_the_grace_and_the_foreground_reopens_it() {
        let e = started(300).await;
        e.set_attention(Some(false));
        assert!(!e.connection_raw().starts_with("Paused"), "not before the grace");
        assert!(paused_within(&e, 3_000).await, "paused after the grace: {}", e.connection_raw());
        assert!(e.bgs.paused.load(Relaxed));
        e.set_attention(Some(true));
        assert!(!e.bgs.paused.load(Relaxed));
        let end = std::time::Instant::now() + Duration::from_secs(3);
        while e.connection_raw().starts_with("Paused") && std::time::Instant::now() < end { tokio::time::sleep(Duration::from_millis(25)).await; }
        assert!(!e.connection_raw().starts_with("Paused"), "the foreground resumes at once: {}", e.connection_raw());
        let s = e.bg_activity_summary();
        assert_eq!(s.grace_closes, 1, "{s:?}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_short_trip_out_of_the_app_never_closes_the_socket() {
        let e = started(600).await;
        e.set_attention(Some(false));
        tokio::time::sleep(Duration::from_millis(200)).await;
        e.set_attention(Some(true));
        assert!(!paused_within(&e, 1_500).await, "the timer was voided: {}", e.connection_raw());
        assert_eq!(e.bg_activity_summary().grace_closes, 0);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_foreground_or_never_told_engine_is_never_paused_and_a_call_keeps_the_socket() {
        // control: attention never reported
        let e = started(200).await;
        assert!(!paused_within(&e, 1_000).await, "never reported: {}", e.connection_raw());
        // control: on screen
        e.set_attention(Some(true));
        assert!(!paused_within(&e, 800).await);
        // a call running keeps it
        e.begin_active_call("c", "call", true);
        e.set_attention(Some(false));
        assert!(!paused_within(&e, 1_200).await, "a running call needs the socket: {}", e.connection_raw());
    }

    /// xfer-bg: an own-device transfer being set up keeps the socket in the background (its answer and proof ride it); once it ends the grace closes it.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_own_device_transfer_keeps_the_socket_in_the_background_until_it_ends() {
        use crate::near::{tests::{Radio, TPlatform}, BleAdapter, Phase, Role};
        let e = started(300).await;
        let p = TPlatform::new(1, Arc::new(Radio::default()), BleAdapter::Off);
        let _ = e.near_begin(p, Role::OwnReceiver);
        e.near_test_set_phase(Phase::AwaitingApproval);
        e.set_attention(Some(false));
        assert!(!paused_within(&e, 1_500).await, "waiting for the answer needs the socket: {}", e.connection_raw());
        e.near_cancel();
        assert!(paused_within(&e, 3_000).await, "ended: the grace closes it again: {}", e.connection_raw());
    }

    /// xfer-bg: a request started while the grace had already closed the socket brings it back.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_transfer_started_while_paused_resumes_the_socket() {
        let e = started(300).await;
        e.set_attention(Some(false));
        assert!(paused_within(&e, 3_000).await);
        e.bg_socket_for_near();
        assert!(!e.bgs.paused.load(Relaxed), "resumed for the transfer");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_call_that_starts_while_paused_resumes_the_socket_and_the_grace_starts_over() {
        let e = started(300).await;
        e.set_attention(Some(false));
        assert!(paused_within(&e, 3_000).await);
        e.begin_active_call("c", "call", false);
        assert!(!e.bgs.paused.load(Relaxed), "resumed for the call");
        let end = std::time::Instant::now() + Duration::from_secs(3);
        while e.connection_raw().starts_with("Paused") && std::time::Instant::now() < end { tokio::time::sleep(Duration::from_millis(25)).await; }
        assert!(!e.connection_raw().starts_with("Paused"));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_nudge_in_the_background_resumes_and_the_grace_closes_it_again() {
        let e = started(300).await;
        e.set_attention(Some(false));
        assert!(paused_within(&e, 3_000).await);
        e.nudge();
        assert!(!e.bgs.paused.load(Relaxed));
        // it really left Paused ...
        let end = std::time::Instant::now() + Duration::from_secs(3);
        while e.connection_raw().starts_with("Paused") && std::time::Instant::now() < end { tokio::time::sleep(Duration::from_millis(10)).await; }
        assert!(!e.connection_raw().starts_with("Paused"), "the nudge resumed the gateway");
        // ... and the re-armed grace closes it again (not left open for ever)
        assert!(paused_within(&e, 3_000).await, "re-closed: {}", e.connection_raw());
    }

    /// bg-battery: a push wake is handled over HTTP and must NOT re-open the paused socket or re-arm the 60 s linger, however many pushes arrive.
    #[tokio::test(flavor = "multi_thread")]
    async fn push_wakes_never_resume_a_paused_socket_or_rearm_the_grace() {
        let e = started(300).await;
        e.set_attention(Some(false));
        assert!(paused_within(&e, 3_000).await);
        let gen = e.bgs.gen.load(Relaxed);
        for _ in 0..5 { let _ = tokio::time::timeout(Duration::from_secs(10), e.on_wake()).await; }
        assert!(e.bgs.paused.load(Relaxed), "still paused after 5 wakes");
        assert!(e.connection_raw().starts_with("Paused"), "gateway stayed closed: {}", e.connection_raw());
        assert_eq!(e.bgs.gen.load(Relaxed), gen, "no grace timer was re-armed by a wake");
        assert_eq!(e.bg_activity_summary().wakes, 5);
    }

    /// offline-banner: the socket can never connect (nothing listens) but a request got through: the judge must not say "offline".
    #[tokio::test(flavor = "multi_thread")]
    async fn a_reply_over_http_clears_the_offline_notice_while_the_socket_stays_down() {
        use crate::conn_judge::Shown;
        let e = started(60_000).await;
        let end = std::time::Instant::now() + Duration::from_secs(40);
        while !matches!(e.conn.lock().unwrap().shown(), Shown::Reconnecting | Shown::Connecting) && std::time::Instant::now() < end { tokio::time::sleep(Duration::from_millis(100)).await; }
        let before = e.conn.lock().unwrap().shown().clone();
        assert!(matches!(before, Shown::Reconnecting | Shown::Connecting), "control: with no proof the notice goes up: {before:?}");
        e.conn_note_reach(true);
        let end = std::time::Instant::now() + Duration::from_secs(10);
        while *e.conn.lock().unwrap().shown() != Shown::Quiet && std::time::Instant::now() < end { tokio::time::sleep(Duration::from_millis(50)).await; }
        assert_eq!(*e.conn.lock().unwrap().shown(), Shown::Quiet, "REST works: no notice (raw socket state: {})", e.connection_raw());
        e.conn_note_reach(false);
        let end = std::time::Instant::now() + Duration::from_secs(10);
        while *e.conn.lock().unwrap().shown() == Shown::Quiet && std::time::Instant::now() < end { tokio::time::sleep(Duration::from_millis(50)).await; }
        assert_ne!(*e.conn.lock().unwrap().shown(), Shown::Quiet, "a failed request withdraws the proof; the socket is still down");
    }
}
