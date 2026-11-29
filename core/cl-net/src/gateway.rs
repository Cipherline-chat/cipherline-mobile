//! The WebSocket gateway client — the mobile app's `core/ws/socket.ts` state machine:
//!
//! - dial `ws_url?version=…&platform=…` with the token and attestation in `Sec-WebSocket-Protocol` (see `ws_auth`; one query-form
//!   probe for an API that predates header auth), giving up after 12 s (a dial that never
//!   resolves otherwise holds the state machine forever);
//! - `presence:heartbeat` every 15 s; no `presence:ack` for two intervals on a socket that
//!   says it is open = presumed dead, reconnect;
//! - exponential backoff 1 s → 30 s, ±20 % jitter;
//! - close 1008 = token refresh, then an immediate reconnect; 4403 session revoked, 4426
//!   upgrade required and 4401 attestation required stop the gateway for good;
//! - [`Gateway::nudge`] (app came to the foreground, network came back) reconnects NOW when
//!   the socket is down, replaces a dial older than 5 s, and replaces an open socket that has
//!   missed its acks — the rules of today's "stuck on Reconnecting" fix.
//!
//! Background policy (defer reconnects while backgrounded without a call) belongs to the
//! platform: it calls [`Gateway::pause`] / [`Gateway::resume`].
use std::sync::atomic::{AtomicI8, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::Connector;

use crate::api::Api;
use crate::ws_auth::{build_request, selected_protocol_ok, Dial, WsAuthMode, WsAuthState, WsRequest};

pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(12);
pub const STALE_DIAL: Duration = Duration::from_secs(5);
pub const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(15);
pub const MISSED_HEARTBEATS_BEFORE_DEAD: u32 = 2;
pub const BACKOFF_BASE_MS: u64 = 1_000;
pub const BACKOFF_MAX_MS: u64 = 30_000;
/// First retry after a dial that failed to RESOLVE or ROUTE (DNS, network unreachable): the network is usually back within a
/// second (a wifi <-> mobile handover, a resolver restart), so 0.5-1 s, then the normal back-off.
pub const QUICK_RETRY_MIN_MS: u64 = 500;
/// Back-off ceiling while the app reports itself BACKGROUNDED and no call needs the socket. A backgrounded phone is woken by push, not by
/// this socket, and the OS routinely cuts a backgrounded app's network (Doze / "background network blocked": every dial then hangs for
/// the full 12 s and the old 30 s cap meant one every ~42 s for hours). The first failures still back off exactly as before, so a
/// wifi/mobile handover right after the app is left is picked up as fast as ever; only a LONG outage stretches. A foreground nudge
/// (`Cmd::Nudge`, sent when the app is opened) resets the counter, so opening the app redials at once.
pub const BG_BACKOFF_MAX_MS: u64 = 60_000;
/// Failures that back off on the normal schedule before the background ceiling applies (1 s, 2 s, 4 s, 8 s).
pub const BG_NORMAL_ATTEMPTS: u32 = 4;
pub const QUICK_RETRY_SPAN_MS: u64 = 500;
/// A socket that dies before it has proven one round trip (no `presence:ack`) is a failed dial, not a drop: no instant redial.
/// A scheduling stall this long on the sentinel tick is reported (runtime starved or the process frozen).
pub const STALL_REPORT: Duration = Duration::from_secs(2);
/// A dial never starts less than this after the previous one began: a network that flaps (a callback per second) would otherwise
/// nudge the gateway into a redial storm, each nudge resetting the back-off.
pub const MIN_DIAL_SPACING: Duration = Duration::from_millis(700);
const SENTINEL: Duration = Duration::from_secs(1);

/// Whether the 1 s stall sentinel runs. It exists only to put "the process or runtime stalled" into the connection history, which is
/// a foreground diagnostic: while the app is reported as backgrounded (`active:false`) the OS is EXPECTED to pause the process, so the
/// tick would be a once-a-second wake-up (radio-quiet but CPU-awake) whose only output is noise. Unknown attention (-1, no app
/// reported yet: the CLI, tests) keeps it on, as before.
pub fn stall_watch_wanted(attention: i8) -> bool {
    attention != 0
}

pub const CLOSE_POLICY_VIOLATION: u16 = 1008;
pub const CLOSE_ATTESTATION_REQUIRED: u16 = 4401;
pub const CLOSE_SESSION_REVOKED: u16 = 4403;
pub const CLOSE_UPGRADE_REQUIRED: u16 = 4426;
/// Admin kill switch: the server sent `app:suspended` and closed. NOT a sign-out and NOT "offline".
pub const CLOSE_APP_SUSPENDED: u16 = 4503;
/// While suspended each dial is refused before any auth work, so the long retry costs the server nothing
/// (desktop `retryDelay = 120_000`); a foreground nudge or the client gate lifting redials at once.
pub const SUSPENDED_RETRY_MS: u64 = 120_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnState {
    Connecting,
    Open,
    /// Waiting `in_ms` before the next dial.
    Reconnecting { in_ms: u64, attempt: u32 },
    Paused,
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GatewayStop {
    SessionRevoked,
    UpgradeRequired,
    AttestationRequired,
    SignedOut,
    Shutdown,
}

#[derive(Debug, Clone)]
pub enum GatewayEvent {
    State(ConnState),
    /// A server event, `{ event, data }`.
    Event { name: String, data: Value },
    /// A line for Settings → Advanced → connection history.
    Diagnostic(String),
    /// An OPEN socket ended (the cause, in words: a close code, an io error, "no ack"). Sent just before the state change.
    Lost { cause: String },
    /// A dial failed (`dns` = could not resolve / route: retried quickly).
    DialFailed { cause: String, dns: bool },
    /// The task that drives the socket was not scheduled for this long (ms): the process or the runtime stalled.
    Stalled { ms: u64 },
    Stopped(GatewayStop),
}

enum Cmd {
    Nudge,
    Pause,
    Resume,
    Send(String, Value),
    Shutdown,
}

/// "Can this app use the network right now?" (`None` = the platform cannot say). See [`Gateway::spawn_probed`].
pub type NetProbe = Arc<dyn Fn() -> Option<bool> + Send + Sync>;

/// Whether a dial about to be made should be skipped because the OS says the network is unusable: only on the relaxed path, only on an
/// explicit "no", and never for a dial a nudge / resume asked for (`forced`).
pub fn skip_dial_for_blocked_network(relaxed: bool, forced: bool, net_usable: &dyn Fn() -> Option<bool>) -> bool {
    relaxed && !forced && net_usable() == Some(false)
}

/// Handle to the gateway task. Dropping it shuts the gateway down.
pub struct Gateway {
    cmds: mpsc::UnboundedSender<Cmd>,
    attention: Arc<AtomicI8>,
    /// What "unknown" means for this platform: [`unknown_attention`].
    unknown: i8,
}

/// Is `platform` a phone (the value the app puts in `?platform=` and `X-Cipherline-Platform`)?
pub fn is_phone_platform(platform: &str) -> bool {
    let p = platform.trim();
    p.eq_ignore_ascii_case("android") || p.eq_ignore_ascii_case("ios")
}

/// presence-wake: what a heartbeat says when the app has NOT told the gateway whether it is on screen.
///
/// The server counts a phone as present from the first heartbeat that is `active:true` OR has no body at all (the "no body" form exists
/// for builds that predate the flag). So "unknown" must never be sent as a bodiless beat from a phone: a socket that comes up without the
/// platform having said "foreground" (a push / VoIP wake that starts the engine, a scene created in the background, a start that races the
/// activity) would announce its owner as online on mobile to every friend. On a phone unknown therefore means NOT on screen (`0`, the
/// beat says `active:false`, the server keeps the connection pending); the platform's explicit `set_attention(Some(true))` is what makes
/// the phone visible. Anything that is not a phone (cl-cli, tests, desktop-class callers) keeps the bodiless beat (`-1`).
pub fn unknown_attention(platform: &str) -> i8 {
    if is_phone_platform(platform) { 0 } else { -1 }
}

impl Gateway {
    /// Start the gateway on the current Tokio runtime; events arrive on `events`.
    pub fn spawn(api: Arc<Api>, events: mpsc::UnboundedSender<GatewayEvent>) -> Self {
        Self::spawn_with(api, events, Arc::new(|| true))
    }

    /// `needs_socket()` says whether something (an active call) needs the socket kept as fresh as in the foreground even though the app
    /// reports itself backgrounded; it is asked each time a back-off is chosen. `spawn` answers "yes" always (no background relaxation).
    pub fn spawn_with(api: Arc<Api>, events: mpsc::UnboundedSender<GatewayEvent>, needs_socket: Arc<dyn Fn() -> bool + Send + Sync>) -> Self {
        Self::spawn_probed(api, events, needs_socket, Arc::new(|| None))
    }

    /// As [`Gateway::spawn_with`], plus `net_usable()`: "does the OS let this app use the network right now?" (`Some(false)` = no, `None` =
    /// unknown). It is asked right before a dial made on the RELAXED (backgrounded, no call) path only; a `Some(false)` skips that dial (no
    /// socket, no lookup, no 12 s hang on a blocked network) and waits the next back-off interval. Foreground / in-call dials and a dial
    /// that follows a nudge or a resume never ask it. It must be cheap and non-blocking.
    pub fn spawn_probed(api: Arc<Api>, events: mpsc::UnboundedSender<GatewayEvent>, needs_socket: Arc<dyn Fn() -> bool + Send + Sync>, net_usable: NetProbe) -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        let unknown = unknown_attention(&api.cfg.platform);
        let attention = Arc::new(AtomicI8::new(unknown));
        tokio::spawn(run(api, events, rx, attention.clone(), needs_socket, net_usable));
        Self { cmds: tx, attention, unknown }
    }

    pub fn nudge(&self) {
        let _ = self.cmds.send(Cmd::Nudge);
    }
    pub fn pause(&self) {
        let _ = self.cmds.send(Cmd::Pause);
    }
    pub fn resume(&self) {
        let _ = self.cmds.send(Cmd::Resume);
    }
    /// Send a client event (dropped when not connected — every client event is best-effort).
    pub fn send(&self, event: &str, data: Value) {
        let _ = self.cmds.send(Cmd::Send(event.to_owned(), data));
    }
    /// Whether the user is looking at the app, carried on every heartbeat (`None` = unknown: see [`unknown_attention`]).
    pub fn set_attention(&self, active: Option<bool>) {
        self.attention.store(active.map_or(self.unknown, i8::from), Ordering::Relaxed);
        self.send("__heartbeat_now", Value::Null);
    }
    /// Send a heartbeat now (the answer is a round-trip proof for the connection judge).
    pub fn probe(&self) {
        self.send("__heartbeat_now", Value::Null);
    }
    pub fn shutdown(&self) {
        let _ = self.cmds.send(Cmd::Shutdown);
    }
}

impl Drop for Gateway {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// The wait after a failed dial. `quick` (DNS / no route) on the first failure = 0.5-1 s; otherwise the normal back-off.
pub fn retry_ms(attempt: u32, quick: bool, random_unit: f64) -> u64 {
    if quick && attempt == 0 {
        QUICK_RETRY_MIN_MS + (QUICK_RETRY_SPAN_MS as f64 * random_unit.clamp(0.0, 1.0)) as u64
    } else {
        backoff_ms(attempt, random_unit)
    }
}

/// Could not resolve the host or reach any network at all (as opposed to a refused / reset / TLS / HTTP failure).
pub fn is_resolution_failure(text: &str) -> bool {
    let t = text.to_ascii_lowercase();
    t.contains("failed to lookup address") || t.contains("no address associated") || t.contains("name or service not known")
        || t.contains("temporary failure in name resolution") || t.contains("network is unreachable") || t.contains("no route to host")
        || t.contains("nodename nor servname")
}

/// Short, stable words for a socket error (the diagnostics keep the cause; the raw text stays in the diagnostic line).
pub fn describe_io(text: &str) -> String {
    let t = text.to_ascii_lowercase();
    let word = if t.contains("without closing handshake") { "reset without a close frame" }
        else if t.contains("os error 104") || t.contains("reset by peer") { "reset by peer (104)" }
        else if t.contains("os error 111") || t.contains("connection refused") { "connection refused (111)" }
        else if t.contains("os error 103") || t.contains("connection abort") { "connection aborted by the OS (103)" }
        else if t.contains("os error 110") || t.contains("timed out") { "timed out (110)" }
        else if t.contains("os error 32") || t.contains("broken pipe") { "broken pipe (32)" }
        else if t.contains("os error 101") || t.contains("network is unreachable") { "network unreachable (101)" }
        else if t.contains("os error 113") || t.contains("no route") { "no route (113)" }
        else if is_resolution_failure(&t) { "name lookup failed" }
        else if t.contains("tls") || t.contains("certificate") || t.contains("handshake") { "tls" }
        else { return text.chars().take(80).collect() };
    word.to_owned()
}

/// The relaxed (background) back-off applies only when the app has EXPLICITLY said it is backgrounded (0) and nothing needs the socket. Unknown
/// (-1: the CLI, tests, a not-yet-reporting app) and foreground (1) keep the normal schedule; the callback is not even asked unless backgrounded.
pub fn backoff_relaxed(attention: i8, needs_socket: &dyn Fn() -> bool) -> bool {
    attention == 0 && !needs_socket()
}

/// `retry_ms` for a backgrounded app that no call is holding: the same doubling, ceiling [`BG_BACKOFF_MAX_MS`] instead of 30 s.
pub fn retry_ms_background(attempt: u32, quick: bool, random_unit: f64) -> u64 {
    if attempt < BG_NORMAL_ATTEMPTS || (quick && attempt == 0) {
        return retry_ms(attempt, quick, random_unit);
    }
    let exp = (BACKOFF_BASE_MS.saturating_mul(1u64 << attempt.min(16))).min(BG_BACKOFF_MAX_MS) as f64;
    let jitter = exp * 0.2 * (random_unit * 2.0 - 1.0);
    ((exp + jitter).round().max(0.0) as u64).min(BG_BACKOFF_MAX_MS)
}

pub fn backoff_ms(attempt: u32, random_unit: f64) -> u64 {
    let exp = (BACKOFF_BASE_MS.saturating_mul(1u64 << attempt.min(16))).min(BACKOFF_MAX_MS) as f64;
    let jitter = exp * 0.2 * (random_unit * 2.0 - 1.0);
    ((exp + jitter).round().max(0.0) as u64).min(BACKOFF_MAX_MS)
}

/// The upgrade request for this dial (N-02: credentials in `Sec-WebSocket-Protocol`, see `ws_auth`). `platform` (android | ios) tells the
/// gateway this is a phone: the mobile version floor (as on HTTP), the "pending until a foreground heartbeat" presence rule (a push-woken
/// background reconnect does not announce the owner online) and the "on mobile" indicator. The server ignores any other value (treated as
/// desktop-class), never rejects it. NO `device_id`: see docs/handoff/conn-stability.md. Never log the result: it carries the credentials.
fn ws_request(api: &Api, mode: WsAuthMode) -> Option<WsRequest> {
    let token = api.tokens()?.access;
    build_request(&api.cfg.ws_url, &token, &api.cfg.app_version, &api.cfg.platform, api.attest_token().as_deref(), mode)
}

fn heartbeat_frame(attention: &AtomicI8) -> String {
    match attention.load(Ordering::Relaxed) {
        -1 => json!({ "event": "presence:heartbeat" }),
        a => json!({ "event": "presence:heartbeat", "data": { "active": a == 1 } }),
    }
    .to_string()
}

enum After {
    Reconnect { immediately: bool },
    /// Close 4503: tell the app (`app:suspended`), then retry slowly.
    Suspended,
    Pause,
    Stop(GatewayStop),
}

async fn run(api: Arc<Api>, events: mpsc::UnboundedSender<GatewayEvent>, mut cmds: mpsc::UnboundedReceiver<Cmd>, attention: Arc<AtomicI8>, needs_socket: Arc<dyn Fn() -> bool + Send + Sync>, net_usable: NetProbe) {
    let emit = |e: GatewayEvent| {
        let _ = events.send(e);
    };
    // Explicitly backgrounded (`active:false`) and nothing needs the socket: the relaxed back-off applies.
    let relaxed = || backoff_relaxed(attention.load(Ordering::Relaxed), &*needs_socket);
    let tls = match crate::tls::client_config(api.cfg.extra_roots_pem.as_deref(), &["http/1.1"]) {
        Ok(t) => t,
        Err(e) => {
            emit(GatewayEvent::Diagnostic(format!("TLS setup failed: {e}")));
            emit(GatewayEvent::Stopped(GatewayStop::Shutdown));
            return;
        }
    };
    let mut attempt: u32 = 0;
    let mut auth = WsAuthState::default();
    let mut paused = false;
    let mut last_dial: Option<Instant> = None;
    // Set when a nudge / resume ended the wait: that dial is made whatever the network probe says (a wake or foreground proves better than it).
    let mut forced = false;
    'outer: loop {
        if paused {
            emit(GatewayEvent::State(ConnState::Paused));
            loop {
                match cmds.recv().await {
                    None | Some(Cmd::Shutdown) => break 'outer,
                    Some(Cmd::Resume) | Some(Cmd::Nudge) => {
                        paused = false;
                        attempt = 0;
                        forced = true;
                        continue 'outer;
                    }
                    _ => {}
                }
            }
        }

        // ── dial ──
        let dial_kind: Dial = auth.next_dial();
        let Some(req) = ws_request(&api, dial_kind.mode) else {
            // No token yet (sign-in still in flight): retry on the normal schedule.
            match wait_backoff(&mut cmds, &emit, &mut attempt, false, relaxed()).await {
                Wait::Elapsed => continue,
                Wait::Nudged => { forced = true; continue }
                Wait::Pause => {
                    paused = true;
                    continue;
                }
                Wait::Shutdown => break,
            }
        };
        if let Some(prev) = last_dial {
            let wait = MIN_DIAL_SPACING.saturating_sub(prev.elapsed());
            if !wait.is_zero() {
                let nap = tokio::time::sleep(wait);
                tokio::pin!(nap);
                loop {
                    tokio::select! {
                        _ = &mut nap => break,
                        cmd = cmds.recv() => match cmd {
                            None | Some(Cmd::Shutdown) => break 'outer,
                            Some(Cmd::Pause) => { paused = true; continue 'outer; }
                            _ => {}
                        }
                    }
                }
            }
        }
        if skip_dial_for_blocked_network(relaxed(), forced, &*net_usable) {
            emit(GatewayEvent::Diagnostic("Dial skipped: the OS reports no usable network for this app".into()));
            match wait_backoff(&mut cmds, &emit, &mut attempt, false, true).await {
                Wait::Elapsed => continue,
                Wait::Nudged => { forced = true; continue }
                Wait::Pause => {
                    paused = true;
                    continue;
                }
                Wait::Shutdown => break,
            }
        }
        forced = false;
        emit(GatewayEvent::State(ConnState::Connecting));
        let dialed_at = Instant::now();
        last_dial = Some(dialed_at);
        let dial = tokio::time::timeout(
            CONNECT_TIMEOUT,
            tokio_tungstenite::connect_async_tls_with_config(req.0, None, false, Some(Connector::Rustls(tls.clone()))),
        );
        tokio::pin!(dial);
        let ws = loop {
            tokio::select! {
                r = &mut dial => break r,
                cmd = cmds.recv() => match cmd {
                    None | Some(Cmd::Shutdown) => break 'outer,
                    Some(Cmd::Pause) => { paused = true; continue 'outer; }
                    Some(Cmd::Nudge) if dialed_at.elapsed() > STALE_DIAL => {
                        emit(GatewayEvent::Diagnostic("Replaced a dial from before the app was frozen".into()));
                        continue 'outer;
                    }
                    _ => {}
                }
            }
        };
        let ws = match ws {
            Ok(Ok((mut ws, resp))) if dial_kind.mode == WsAuthMode::Header && !selected_protocol_ok(&resp) => {
                // The server did not select exactly `cipherline.v1`: not a header-auth endpoint we can trust. A failed handshake.
                let _ = ws.close(None).await;
                emit(GatewayEvent::Diagnostic("Handshake refused: subprotocol not selected".into()));
                emit(GatewayEvent::DialFailed { cause: "subprotocol not selected".into(), dns: false });
                match wait_backoff(&mut cmds, &emit, &mut attempt, false, relaxed()).await {
                    Wait::Elapsed => continue,
                    Wait::Nudged => { forced = true; continue }
                    Wait::Pause => {
                        paused = true;
                        continue;
                    }
                    Wait::Shutdown => break,
                }
            }
            Ok(Ok((ws, _))) => ws,
            Ok(Err(e)) => {
                let mut quick = false;
                if let tokio_tungstenite::tungstenite::Error::Http(resp) = &e {
                    emit(GatewayEvent::Diagnostic(format!("Handshake refused: HTTP {}", resp.status())));
                    emit(GatewayEvent::DialFailed { cause: format!("HTTP {}", resp.status().as_u16()), dns: false });
                    if resp.status().as_u16() == 401 && !api.refresh_for_socket().await && api.tokens().is_none() {
                        emit(GatewayEvent::Stopped(GatewayStop::SignedOut));
                        break;
                    }
                } else {
                    let text = e.to_string();
                    quick = is_resolution_failure(&text);
                    emit(GatewayEvent::Diagnostic(format!("Dial failed: {e}")));
                    emit(GatewayEvent::DialFailed { cause: describe_io(&text), dns: quick });
                }
                match wait_backoff(&mut cmds, &emit, &mut attempt, quick, relaxed()).await {
                    Wait::Elapsed => continue,
                Wait::Nudged => { forced = true; continue }
                    Wait::Pause => {
                        paused = true;
                        continue;
                    }
                    Wait::Shutdown => break,
                }
            }
            Err(_) => {
                emit(GatewayEvent::Diagnostic("Dial timed out after 12 s".into()));
                emit(GatewayEvent::DialFailed { cause: "dial timed out after 12 s".into(), dns: false });
                match wait_backoff(&mut cmds, &emit, &mut attempt, false, relaxed()).await {
                    Wait::Elapsed => continue,
                Wait::Nudged => { forced = true; continue }
                    Wait::Pause => {
                        paused = true;
                        continue;
                    }
                    Wait::Shutdown => break,
                }
            }
        };

        // ── open ──
        // `attempt` is NOT reset by an open handshake: a socket that dies before one round trip is still a failed dial (a server that
        // accepts and closes at once must not be redialled in a tight loop). The first `presence:ack` proves the link and resets it.
        let mut proved = false;
        // First inbound frame = the credentials were accepted (an API without header auth accepts the upgrade, then closes 1008).
        let mut confirmed = false;
        emit(GatewayEvent::State(ConnState::Open));
        let (mut write, mut read) = ws.split();
        let _ = write.send(Message::text(heartbeat_frame(&attention))).await;
        let mut last_ack = Instant::now();
        let mut beat = tokio::time::interval_at(tokio::time::Instant::now() + HEARTBEAT_INTERVAL, HEARTBEAT_INTERVAL);
        let dead_after = HEARTBEAT_INTERVAL * MISSED_HEARTBEATS_BEFORE_DEAD + Duration::from_secs(5);
        let mut sentinel = tokio::time::interval_at(tokio::time::Instant::now() + SENTINEL, SENTINEL);
        sentinel.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut last_sentinel = Instant::now();
        let mut watching = stall_watch_wanted(attention.load(Ordering::Relaxed));
        let after = loop {
            // A foreground <-> background flip always arrives as a `__heartbeat_now` command (`set_attention`), i.e. wakes this loop.
            let want = stall_watch_wanted(attention.load(Ordering::Relaxed));
            if want != watching {
                watching = want;
                if want { sentinel.reset(); last_sentinel = Instant::now(); }
            }
            tokio::select! {
                msg = read.next() => match msg {
                    Some(Ok(Message::Text(t))) => {
                        if !confirmed { confirmed = true; auth.on_confirmed(dial_kind); }
                        let Ok(v) = serde_json::from_str::<Value>(t.as_str()) else { continue };
                        let Some(name) = v["event"].as_str() else { continue };
                        if name == "presence:ack" {
                            last_ack = Instant::now();
                            if !proved { proved = true; attempt = 0; }
                        }
                        emit(GatewayEvent::Event { name: name.to_owned(), data: v["data"].clone() });
                    }
                    Some(Ok(Message::Ping(p))) => { let _ = write.send(Message::Pong(p)).await; }
                    Some(Ok(Message::Close(frame))) => {
                        let code = frame.as_ref().map(|f| u16::from(f.code)).unwrap_or(1005);
                        let reason = frame.as_ref().map(|f| f.reason.to_string()).unwrap_or_default();
                        emit(GatewayEvent::Diagnostic(format!("Closed by server: {code} {reason}")));
                        emit(GatewayEvent::Lost { cause: format!("closed by server {code}{}", if reason.is_empty() { String::new() } else { format!(" {}", reason.chars().take(40).collect::<String>()) }) });
                        auth.on_closed(dial_kind, confirmed, code);
                        break on_close(&api, code, proved, auth.probe_pending()).await;
                    }
                    Some(Ok(_)) => {}
                    Some(Err(e)) => {
                        emit(GatewayEvent::Diagnostic(format!("Socket error: {e}")));
                        emit(GatewayEvent::Lost { cause: format!("socket error: {}", describe_io(&e.to_string())) });
                        break After::Reconnect { immediately: proved };
                    }
                    None => {
                        emit(GatewayEvent::Diagnostic("Socket ended without a close frame".into()));
                        emit(GatewayEvent::Lost { cause: "socket ended without a close frame".into() });
                        break After::Reconnect { immediately: proved };
                    }
                },
                _ = sentinel.tick(), if watching => {
                    let gap = last_sentinel.elapsed();
                    last_sentinel = Instant::now();
                    if gap > SENTINEL + STALL_REPORT {
                        emit(GatewayEvent::Stalled { ms: gap.as_millis() as u64 });
                    }
                }
                _ = beat.tick() => {
                    if last_ack.elapsed() > dead_after {
                        emit(GatewayEvent::Diagnostic("No presence:ack for two heartbeats — presumed dead".into()));
                        emit(GatewayEvent::Lost { cause: "no presence:ack for two heartbeats (half-open)".into() });
                        break After::Reconnect { immediately: true };
                    }
                    let _ = write.send(Message::text(heartbeat_frame(&attention))).await;
                }
                cmd = cmds.recv() => match cmd {
                    None | Some(Cmd::Shutdown) => {
                        let _ = write.send(Message::Close(None)).await;
                        break After::Stop(GatewayStop::Shutdown);
                    }
                    Some(Cmd::Pause) => {
                        let _ = write.send(Message::Close(None)).await;
                        break After::Pause;
                    }
                    Some(Cmd::Nudge) => {
                        if last_ack.elapsed() > dead_after {
                            emit(GatewayEvent::Diagnostic("Foreground: socket missed its acks — replacing it".into()));
                            emit(GatewayEvent::Lost { cause: "no presence:ack by the time the app came back (half-open)".into() });
                            break After::Reconnect { immediately: true };
                        }
                    }
                    Some(Cmd::Send(name, data)) => {
                        let frame = if name == "__heartbeat_now" { heartbeat_frame(&attention) } else { json!({ "event": name, "data": data }).to_string() };
                        let _ = write.send(Message::text(frame)).await;
                    }
                    Some(Cmd::Resume) => {}
                },
            }
        };
        match after {
            After::Stop(why) => {
                emit(GatewayEvent::State(ConnState::Stopped));
                emit(GatewayEvent::Stopped(why));
                return;
            }
            After::Pause => paused = true,
            After::Suspended => {
                // The notice itself normally arrives as an `app:suspended` frame just before the close;
                // a close without it still has to reach the gate (which re-checks on this event).
                emit(GatewayEvent::Event { name: "app:suspended".into(), data: json!({}) });
                match wait_for(&mut cmds, &emit, &mut attempt, SUSPENDED_RETRY_MS, false).await {
                    Wait::Elapsed => {}
                Wait::Nudged => forced = true,
                    Wait::Pause => paused = true,
                    Wait::Shutdown => break,
                }
            }
            After::Reconnect { immediately: true } => {}
            After::Reconnect { immediately: false } => match wait_backoff(&mut cmds, &emit, &mut attempt, false, relaxed()).await {
                Wait::Elapsed => {}
                Wait::Nudged => forced = true,
                Wait::Pause => paused = true,
                Wait::Shutdown => break,
            },
        }
    }
    emit(GatewayEvent::State(ConnState::Stopped));
    emit(GatewayEvent::Stopped(GatewayStop::Shutdown));
}

async fn on_close(api: &Api, code: u16, proved: bool, probe_next: bool) -> After {
    match code {
        CLOSE_SESSION_REVOKED => After::Stop(GatewayStop::SessionRevoked),
        CLOSE_UPGRADE_REQUIRED => After::Stop(GatewayStop::UpgradeRequired),
        CLOSE_ATTESTATION_REQUIRED => After::Stop(GatewayStop::AttestationRequired),
        CLOSE_APP_SUSPENDED => After::Suspended,
        CLOSE_POLICY_VIOLATION => {
            // 1008 is both "token expired" and "flooding". A refresh fixes the first; for the
            // second the backoff below applies.
            if api.refresh_for_socket().await {
                // A queued query-form probe goes out at once (one-off), not after a back-off.
                After::Reconnect { immediately: proved || probe_next }
            } else if api.tokens().is_none() {
                After::Stop(GatewayStop::SignedOut)
            } else {
                After::Reconnect { immediately: probe_next }
            }
        }
        // 1000 / 1001 (a pod rolling, an edge restarting) and anything else: the link was good, so redial NOW; one that never
        // proved itself backs off.
        _ => After::Reconnect { immediately: proved },
    }
}

enum Wait {
    Elapsed,
    Nudged,
    Pause,
    Shutdown,
}

async fn wait_backoff(cmds: &mut mpsc::UnboundedReceiver<Cmd>, emit: &impl Fn(GatewayEvent), attempt: &mut u32, quick: bool, relaxed: bool) -> Wait {
    let r = rand::random::<f64>();
    let ms = if relaxed { retry_ms_background(*attempt, quick, r) } else { retry_ms(*attempt, quick, r) };
    wait_for(cmds, emit, attempt, ms, true).await
}

/// Wait `ms` for the next dial. `announce` = tell the app it is `Reconnecting` (a suspended server is NOT "offline": the gate owns that screen).
async fn wait_for(cmds: &mut mpsc::UnboundedReceiver<Cmd>, emit: &impl Fn(GatewayEvent), attempt: &mut u32, ms: u64, announce: bool) -> Wait {
    *attempt = attempt.saturating_add(1);
    if announce { emit(GatewayEvent::State(ConnState::Reconnecting { in_ms: ms, attempt: *attempt })); }
    let sleep = tokio::time::sleep(Duration::from_millis(ms));
    tokio::pin!(sleep);
    loop {
        tokio::select! {
            _ = &mut sleep => return Wait::Elapsed,
            cmd = cmds.recv() => match cmd {
                None | Some(Cmd::Shutdown) => return Wait::Shutdown,
                Some(Cmd::Pause) => return Wait::Pause,
                Some(Cmd::Nudge) => { *attempt = 0; return Wait::Nudged; }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_suspended_wait_ends_on_a_nudge_and_resets_the_counter() {
        assert_eq!(SUSPENDED_RETRY_MS, 120_000, "desktop retryDelay while suspended");
        let (tx, mut rx) = mpsc::unbounded_channel::<Cmd>();
        let seen = std::sync::Mutex::new(Vec::new());
        let emit = |e: GatewayEvent| seen.lock().unwrap().push(format!("{e:?}"));
        let mut attempt = 3;
        tx.send(Cmd::Nudge).unwrap();
        assert!(matches!(wait_for(&mut rx, &emit, &mut attempt, SUSPENDED_RETRY_MS, false).await, Wait::Nudged));
        assert_eq!(attempt, 0, "a nudge resets the backoff counter");
        assert!(seen.lock().unwrap().is_empty(), "a suspended wait is not announced as Reconnecting (not offline)");
        let mut attempt = 0;
        assert!(matches!(wait_for(&mut rx, &emit, &mut attempt, 20, true).await, Wait::Elapsed));
        assert!(seen.lock().unwrap()[0].contains("in_ms: 20"));
    }

    #[test]
    fn a_backgrounded_app_with_no_call_backs_off_up_to_five_minutes_but_starts_as_before() {
        for a in 0..BG_NORMAL_ATTEMPTS {
            assert_eq!(retry_ms_background(a, false, 0.5), retry_ms(a, false, 0.5), "attempt {a} keeps the normal schedule (a handover right after backgrounding)");
        }
        assert_eq!(retry_ms_background(0, true, 0.0), retry_ms(0, true, 0.0), "the quick DNS retry is kept");
        let seq: Vec<u64> = (4..12).map(|a| retry_ms_background(a, false, 0.5)).collect();
        assert_eq!(seq, vec![16_000, 32_000, 60_000, 60_000, 60_000, 60_000, 60_000, 60_000]);
        assert_eq!(retry_ms_background(30, false, 1.0), BG_BACKOFF_MAX_MS, "jitter never exceeds the ceiling");
        assert_eq!(retry_ms_background(u32::MAX, false, 1.0), BG_BACKOFF_MAX_MS, "no overflow");
        // The foreground schedule is untouched.
        assert_eq!(retry_ms(9, false, 0.5), 30_000);
    }

    #[test]
    fn the_relaxed_back_off_needs_an_explicit_background_report_and_no_call() {
        assert!(backoff_relaxed(0, &|| false), "backgrounded, no call");
        assert!(!backoff_relaxed(0, &|| true), "an active call keeps the normal schedule even in the background");
        assert!(!backoff_relaxed(1, &|| false), "foreground");
        assert!(!backoff_relaxed(-1, &|| false), "unknown attention (cli, tests) is never relaxed");
    }

    #[test]
    fn the_stall_sentinel_runs_unless_the_app_says_it_is_in_the_background() {
        assert!(stall_watch_wanted(1), "foreground");
        assert!(stall_watch_wanted(-1), "unknown (cli / tests) keeps the old behaviour");
        assert!(!stall_watch_wanted(0), "backgrounded: no 1 Hz tick");
    }

    #[test]
    fn a_failed_resolution_retries_in_half_to_one_second_then_backs_off() {
        for r in [0.0, 0.5, 1.0] {
            let ms = retry_ms(0, true, r);
            assert!((500..=1000).contains(&ms), "first quick retry {ms}");
        }
        assert_eq!(retry_ms(0, false, 0.5), 1000, "an ordinary failure keeps the normal back-off");
        assert_eq!(retry_ms(1, true, 0.5), 2000, "after the first quick retry the normal back-off applies");
        assert_eq!(retry_ms(5, true, 0.5), 30000);
    }

    #[test]
    fn resolution_failures_are_recognised_and_other_errors_are_not() {
        assert!(is_resolution_failure("IO error: failed to lookup address information: No address associated with hostname"));
        assert!(is_resolution_failure("Network is unreachable (os error 101)"));
        assert!(is_resolution_failure("Temporary failure in name resolution"));
        assert!(!is_resolution_failure("Connection reset by peer (os error 104)"));
        assert!(!is_resolution_failure("Connection refused (os error 111)"));
        assert_eq!(describe_io("IO error: Connection reset by peer (os error 104)"), "reset by peer (104)");
        assert_eq!(describe_io("Software caused connection abort (os error 103)"), "connection aborted by the OS (103)");
        assert_eq!(describe_io("WebSocket protocol error: Connection reset without closing handshake"), "reset without a close frame");
        assert_eq!(describe_io("IO error: Connection refused (os error 111)"), "connection refused (111)");
        assert_eq!(describe_io("TLS handshake eof"), "tls");
    }

    // ── a local WebSocket server standing in for the API ──
    use std::sync::atomic::AtomicU32;
    use tokio::net::TcpListener;

    struct Fake {
        url: String,
        dials: Arc<std::sync::Mutex<Vec<Instant>>>,
        /// Per connection: (request URI, `Sec-WebSocket-Protocol` request header).
        reqs: Arc<std::sync::Mutex<Vec<(String, Option<String>)>>>,
    }

    /// How the fake API answers the upgrade.
    #[derive(Clone, Copy, PartialEq)]
    enum Srv {
        /// The new API (sec-server): selects `cipherline.v1`, authenticates from the header or the query.
        Modern,
        /// An API that predates header auth: the `ws` default picks the first offered protocol (`cipherline.v1`), then it closes 1008
        /// "no token" unless `?token=` is in the URL.
        Old,
        /// Accepts the upgrade but selects no protocol.
        NoSelect,
    }

    /// `script(n, ws)` runs for the n-th (0-based) connection; the default reply to a heartbeat is an ack.
    async fn fake_server<F, Fut>(script: F) -> Fake
    where
        F: Fn(u32, tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = ()> + Send + 'static,
    {
        fake_server_as(Srv::Modern, script).await
    }

    async fn fake_server_as<F, Fut>(srv: Srv, script: F) -> Fake
    where
        F: Fn(u32, tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = ()> + Send + 'static,
    {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}/v1/ws", l.local_addr().unwrap());
        let dials = Arc::new(std::sync::Mutex::new(Vec::new()));
        let d2 = dials.clone();
        let reqs: Arc<std::sync::Mutex<Vec<(String, Option<String>)>>> = Arc::new(std::sync::Mutex::new(Vec::new()));
        let r2 = reqs.clone();
        let n = Arc::new(AtomicU32::new(0));
        let script = Arc::new(script);
        tokio::spawn(async move {
            loop {
                let Ok((tcp, _)) = l.accept().await else { return };
                d2.lock().unwrap().push(Instant::now());
                let i = n.fetch_add(1, Ordering::SeqCst) as u32;
                let script = script.clone();
                let r2 = r2.clone();
                tokio::spawn(async move {
                    use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};
                    let uri = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
                    let u2 = uri.clone();
                    let cb = move |req: &Request, mut resp: Response| {
                        let proto = req.headers().get("sec-websocket-protocol").map(|v| v.to_str().unwrap().to_owned());
                        *u2.lock().unwrap() = req.uri().to_string();
                        r2.lock().unwrap().push((req.uri().to_string(), proto.clone()));
                        if srv != Srv::NoSelect && proto.as_deref().is_some_and(|p| p.split(',').any(|x| x.trim() == "cipherline.v1")) {
                            resp.headers_mut().insert("Sec-WebSocket-Protocol", "cipherline.v1".parse().unwrap());
                        }
                        Ok(resp)
                    };
                    if let Ok(mut ws) = tokio_tungstenite::accept_hdr_async(tcp, cb).await {
                        if srv == Srv::Old && !uri.lock().unwrap().contains("token=") {
                            let _ = ws.close(Some(tokio_tungstenite::tungstenite::protocol::CloseFrame {
                                code: 1008u16.into(),
                                reason: "No token provided".into(),
                            })).await;
                            return;
                        }
                        script(i, ws).await;
                    }
                });
            }
        });
        Fake { url, dials, reqs }
    }

    fn test_api(ws_url: &str) -> Arc<Api> {
        let api = Api::new(crate::api::ApiConfig {
            base_url: "http://127.0.0.1:1/v1".into(),
            ws_url: ws_url.into(),
            app_version: "0.0.0-test".into(),
            platform: "test".into(),
            attest_secret: None,
            extra_roots_pem: None,
            resolve_overrides: vec![],
        })
        .unwrap();
        api.set_tokens(Some(crate::api::TokenPair { access: "a".into(), refresh: "r".into() }));
        api
    }

    async fn ack_one(ws: &mut tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>) {
        while let Some(Ok(m)) = ws.next().await {
            if let Message::Text(t) = m {
                if t.contains("presence:heartbeat") {
                    let _ = ws.send(Message::text(json!({ "event": "presence:ack" }).to_string())).await;
                    return;
                }
            }
        }
    }

    async fn collect_until(rx: &mut mpsc::UnboundedReceiver<GatewayEvent>, ms: u64, mut done: impl FnMut(&GatewayEvent) -> bool) -> Vec<GatewayEvent> {
        let mut out = Vec::new();
        let _ = tokio::time::timeout(Duration::from_millis(ms), async {
            while let Some(e) = rx.recv().await {
                let stop = done(&e);
                out.push(e);
                if stop { break; }
            }
        })
        .await;
        out
    }

    // ── the network probe (battery-3): no dial while the OS says this app has no network ──
    use std::sync::atomic::AtomicBool;

    /// A gateway against `fake` whose probe answers from `answer` (0 = unknown, 1 = usable, 2 = blocked) and counts its questions.
    fn probed_gateway(fake: &Fake, attention: Option<bool>, call: bool, answer: Arc<std::sync::atomic::AtomicU8>) -> (Gateway, Arc<AtomicU32>, mpsc::UnboundedReceiver<GatewayEvent>) {
        let asked = Arc::new(AtomicU32::new(0));
        let a2 = asked.clone();
        let probe: NetProbe = Arc::new(move || {
            a2.fetch_add(1, Ordering::SeqCst);
            match answer.load(Ordering::SeqCst) { 1 => Some(true), 2 => Some(false), _ => None }
        });
        let (tx, rx) = mpsc::unbounded_channel();
        let g = Gateway::spawn_probed(test_api(&fake.url), tx, Arc::new(move || call), probe);
        g.set_attention(attention);
        (g, asked, rx)
    }

    async fn up_fake() -> Fake {
        fake_server(|_, mut ws| async move {
            ack_one(&mut ws).await;
            while ws.next().await.is_some() {}
        })
        .await
    }

    #[test]
    fn only_a_relaxed_unforced_dial_listens_to_a_no() {
        assert!(skip_dial_for_blocked_network(true, false, &|| Some(false)));
        assert!(!skip_dial_for_blocked_network(true, false, &|| Some(true)));
        assert!(!skip_dial_for_blocked_network(true, false, &|| None), "unknown dials as before");
        assert!(!skip_dial_for_blocked_network(false, false, &|| Some(false)), "foreground / call / unknown attention always dials");
        assert!(!skip_dial_for_blocked_network(true, true, &|| Some(false)), "a nudge or resume always dials");
        // The probe is not even asked on the unrelaxed path.
        let asked = AtomicBool::new(false);
        assert!(!skip_dial_for_blocked_network(false, false, &|| { asked.store(true, Ordering::SeqCst); Some(false) }));
        assert!(!asked.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn a_backgrounded_gateway_makes_no_dial_while_the_os_blocks_the_network_and_dials_on_the_next_interval_once_it_does_not() {
        let fake = up_fake().await;
        let answer = Arc::new(std::sync::atomic::AtomicU8::new(2));
        let (g, asked, mut rx) = probed_gateway(&fake, Some(false), false, answer.clone());
        // 4 s = several intervals of the 1 / 2 / 4 s schedule: it asks, it does not dial.
        let ev = collect_until(&mut rx, 4_000, |_| false).await;
        assert_eq!(fake.dials.lock().unwrap().len(), 0, "blocked: no socket at all");
        assert!(asked.load(Ordering::SeqCst) >= 2, "it keeps asking on the back-off schedule, asked {}", asked.load(Ordering::SeqCst));
        assert!(!ev.iter().any(|e| matches!(e, GatewayEvent::State(ConnState::Connecting) | GatewayEvent::DialFailed { .. })), "no dial was started: {ev:?}");
        assert!(ev.iter().any(|e| matches!(e, GatewayEvent::State(ConnState::Reconnecting { .. }))), "still reported as reconnecting");
        // The OS lets the app back on: the next interval dials (waits so far were ~1 s then ~2 s, the next is <= 4.8 s).
        answer.store(1, Ordering::SeqCst);
        let ev = collect_until(&mut rx, 7_000, |e| matches!(e, GatewayEvent::State(ConnState::Open))).await;
        assert!(ev.iter().any(|e| matches!(e, GatewayEvent::State(ConnState::Open))), "dialled and opened after the unblock: {ev:?}");
        assert_eq!(fake.dials.lock().unwrap().len(), 1);
        drop(g);
    }

    #[tokio::test]
    async fn an_unknown_answer_dials_as_before() {
        let fake = up_fake().await;
        let (g, _asked, mut rx) = probed_gateway(&fake, Some(false), false, Arc::new(std::sync::atomic::AtomicU8::new(0)));
        let ev = collect_until(&mut rx, 3_000, |e| matches!(e, GatewayEvent::State(ConnState::Open))).await;
        assert!(ev.iter().any(|e| matches!(e, GatewayEvent::State(ConnState::Open))), "{ev:?}");
        drop(g);
        // `spawn_with` (no probe provided at all) is the same.
        let (tx, mut rx) = mpsc::unbounded_channel();
        let g = Gateway::spawn_with(test_api(&fake.url), tx, Arc::new(|| false));
        g.set_attention(Some(false));
        let ev = collect_until(&mut rx, 3_000, |e| matches!(e, GatewayEvent::State(ConnState::Open))).await;
        assert!(ev.iter().any(|e| matches!(e, GatewayEvent::State(ConnState::Open))), "{ev:?}");
        drop(g);
    }

    #[tokio::test]
    async fn foreground_and_in_call_dials_ignore_a_no() {
        for (attention, call) in [(Some(true), false), (Some(false), true), (None, false)] {
            let fake = up_fake().await;
            let (g, asked, mut rx) = probed_gateway(&fake, attention, call, Arc::new(std::sync::atomic::AtomicU8::new(2)));
            let ev = collect_until(&mut rx, 3_000, |e| matches!(e, GatewayEvent::State(ConnState::Open))).await;
            assert!(ev.iter().any(|e| matches!(e, GatewayEvent::State(ConnState::Open))), "attention {attention:?} call {call}: {ev:?}");
            assert_eq!(asked.load(Ordering::SeqCst), 0, "attention {attention:?} call {call}: the probe is not consulted");
            drop(g);
        }
    }

    #[tokio::test]
    async fn a_nudge_dials_at_once_even_while_the_probe_says_no() {
        let fake = up_fake().await;
        let (g, _asked, mut rx) = probed_gateway(&fake, Some(false), false, Arc::new(std::sync::atomic::AtomicU8::new(2)));
        let _ = collect_until(&mut rx, 500, |_| false).await;
        assert_eq!(fake.dials.lock().unwrap().len(), 0);
        g.nudge(); // a push wake / foreground proves the network better than the probe
        let ev = collect_until(&mut rx, 2_000, |e| matches!(e, GatewayEvent::State(ConnState::Open))).await;
        assert!(ev.iter().any(|e| matches!(e, GatewayEvent::State(ConnState::Open))), "{ev:?}");
        drop(g);
    }

    #[test]
    fn the_socket_url_names_the_platform_and_never_a_device_id_or_a_secret() {
        for platform in ["android", "ios"] {
            let mut cfg = test_api("ws://127.0.0.1:1/v1/ws").cfg.clone();
            cfg.platform = platform.into();
            cfg.app_version = "0.2.0".into();
            cfg.attest_secret = Some("s3cret".into());
            let api = Api::new(cfg).unwrap();
            api.set_tokens(Some(crate::api::TokenPair { access: "a.b-c".into(), refresh: "r".into() }));
            api.set_device_id(Some("11111111-2222-3333-4444-555555555555".into()));
            let r = ws_request(&api, WsAuthMode::Header).unwrap().0;
            let u = r.uri().to_string();
            assert_eq!(u, format!("ws://127.0.0.1:1/v1/ws?version=0.2.0&platform={platform}"));
            assert!(!u.contains("device_id") && !u.contains("11111111") && !u.contains("token") && !u.contains("attest") && !u.contains("a.b-c"), "{u}");
            let h = r.headers().get("sec-websocket-protocol").unwrap().to_str().unwrap();
            assert!(h.starts_with("cipherline.v1, cl-token.a.b-c, cl-attest."), "{h}");
            assert!(!h.contains('=') && !h.contains('+') && !h.contains('/'), "{h}");
        }
    }

    #[tokio::test]
    async fn a_socket_that_was_working_is_redialled_at_once_and_without_announcing_a_wait() {
        // Connection 0: acked, then the TCP stream is dropped (the server side of a reset); connection 1 stays up.
        let fake = fake_server(|i, mut ws| async move {
            ack_one(&mut ws).await;
            if i == 0 {
                tokio::time::sleep(Duration::from_millis(800)).await;
                drop(ws);
            } else {
                while ws.next().await.is_some() {}
            }
        })
        .await;
        let (tx, mut rx) = mpsc::unbounded_channel();
        let gw = Gateway::spawn(test_api(&fake.url), tx);
        let mut opens = 0;
        let evs = collect_until(&mut rx, 4000, |e| {
            if matches!(e, GatewayEvent::State(ConnState::Open)) { opens += 1; }
            opens == 2
        })
        .await;
        drop(gw);
        assert_eq!(opens, 2, "reopened: {evs:?}");
        let d = fake.dials.lock().unwrap().clone();
        assert!(d.len() >= 2);
        // the acked socket lived ~0.8 s; the redial must follow at once, well inside the old 1 s (+/-20 %) back-off (0.8 + 0.8..1.2 s)
        assert!(d[1].duration_since(d[0]) < Duration::from_millis(1_300), "second dial after {:?}", d[1].duration_since(d[0]));
        assert!(evs.iter().any(|e| matches!(e, GatewayEvent::Lost { .. })), "the drop's cause is reported: {evs:?}");
        assert!(!evs.iter().any(|e| matches!(e, GatewayEvent::State(ConnState::Reconnecting { .. }))), "no wait was announced: {evs:?}");
    }

    #[tokio::test]
    async fn a_socket_that_dies_before_one_round_trip_is_backed_off_not_redialled_in_a_loop() {
        let fake = fake_server(|_i, ws| async move { drop(ws) }).await;
        let (tx, mut rx) = mpsc::unbounded_channel();
        let gw = Gateway::spawn(test_api(&fake.url), tx);
        let _ = collect_until(&mut rx, 2500, |_| false).await;
        drop(gw);
        let d = fake.dials.lock().unwrap().clone();
        assert!(d.len() >= 2, "it does retry");
        assert!(d.len() <= 3, "but not in a tight loop: {} dials in 2.5 s", d.len());
        assert!(d[1].duration_since(d[0]) >= Duration::from_millis(750), "second dial after {:?}", d[1].duration_since(d[0]));
    }

    #[tokio::test]
    async fn a_burst_of_nudges_does_not_become_a_burst_of_dials() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let gw = Gateway::spawn(test_api("ws://nonexistent.invalid:3005/v1/ws"), tx);
        // a flapping network: ten "network is back" callbacks in a row, 100 ms apart
        for _ in 0..10 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            gw.nudge();
        }
        let evs = collect_until(&mut rx, 600, |_| false).await;
        drop(gw);
        let failed = evs.iter().filter(|e| matches!(e, GatewayEvent::DialFailed { .. })).count();
        assert!(failed <= 3, "{failed} failed dials in ~1.6 s of nudging (without the spacing: up to 10)");
    }

    #[tokio::test]
    async fn a_dial_that_cannot_resolve_is_reported_as_such_and_retried_within_a_second() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        // `.invalid` never resolves (RFC 6761)
        let gw = Gateway::spawn(test_api("ws://nonexistent.invalid:3005/v1/ws"), tx);
        let evs = collect_until(&mut rx, 6000, |e| matches!(e, GatewayEvent::State(ConnState::Reconnecting { .. }))).await;
        drop(gw);
        let failed = evs.iter().find_map(|e| match e { GatewayEvent::DialFailed { dns, cause } => Some((*dns, cause.clone())), _ => None });
        assert_eq!(failed.as_ref().map(|f| f.0), Some(true), "{evs:?}");
        let wait = evs.iter().find_map(|e| match e { GatewayEvent::State(ConnState::Reconnecting { in_ms, .. }) => Some(*in_ms), _ => None });
        assert!(wait.is_some_and(|w| (500..=1000).contains(&w)), "wait {wait:?}");
    }

    #[test]
    fn backoff_matches_mobile() {
        // Mobile computeBackoffDelayMs with random() = 0.5 (no jitter).
        let no_jitter: Vec<u64> = (0..7).map(|a| backoff_ms(a, 0.5)).collect();
        assert_eq!(no_jitter, [1000, 2000, 4000, 8000, 16000, 30000, 30000]);
        assert_eq!(backoff_ms(0, 0.0), 800);
        assert_eq!(backoff_ms(0, 1.0), 1200);
        assert_eq!(backoff_ms(10, 1.0), 30000, "jitter never exceeds the cap");
    }

    // ── presence-wake: a phone never announces itself as on screen unless the platform said so ──

    fn api_for(ws_url: &str, platform: &str) -> Arc<Api> {
        let mut cfg = test_api(ws_url).cfg.clone();
        cfg.platform = platform.into();
        let api = Api::new(cfg).unwrap();
        api.set_tokens(Some(crate::api::TokenPair { access: "a".into(), refresh: "r".into() }));
        api
    }

    /// A server that records every `presence:heartbeat` frame of every connection (as the text the client sent) and acks it.
    async fn recording_fake() -> (Fake, Arc<std::sync::Mutex<Vec<String>>>) {
        let seen: Arc<std::sync::Mutex<Vec<String>>> = Arc::new(std::sync::Mutex::new(vec![]));
        let s2 = seen.clone();
        let fake = fake_server(move |_, mut ws| {
            let s2 = s2.clone();
            async move {
                while let Some(Ok(m)) = ws.next().await {
                    if let Message::Text(t) = m {
                        if t.contains("presence:heartbeat") {
                            s2.lock().unwrap().push(t.to_string());
                            let _ = ws.send(Message::text(json!({ "event": "presence:ack" }).to_string())).await;
                        }
                    }
                }
            }
        })
        .await;
        (fake, seen)
    }

    async fn first_beat(platform: &str, tell: Option<Option<bool>>) -> String {
        let (fake, seen) = recording_fake().await;
        let (tx, mut rx) = mpsc::unbounded_channel();
        let g = Gateway::spawn(api_for(&fake.url, platform), tx);
        if let Some(a) = tell { g.set_attention(a); }
        let _ = collect_until(&mut rx, 3_000, |e| matches!(e, GatewayEvent::State(ConnState::Open))).await;
        let _ = collect_until(&mut rx, 600, |_| false).await;
        drop(g);
        let beats = seen.lock().unwrap().clone();
        assert!(!beats.is_empty(), "{platform}: no heartbeat seen");
        beats[0].clone()
    }

    #[test]
    fn only_a_phone_is_unknown_means_background() {
        assert_eq!(unknown_attention("android"), 0);
        assert_eq!(unknown_attention("ios"), 0);
        assert_eq!(unknown_attention(" Android "), 0);
        for p in ["cli", "test", "desktop", "windows", "linux", "darwin", ""] { assert_eq!(unknown_attention(p), -1, "{p}"); }
    }

    #[tokio::test]
    async fn a_phone_socket_that_nobody_said_is_on_screen_beats_active_false_and_so_stays_pending_on_the_server() {
        // The bug: unknown attention was a BODILESS beat, which the server reads as "foreground" (it exists for builds that predate the flag).
        let f = first_beat("android", None).await;
        assert!(f.contains("\"active\":false"), "android, never told: {f}");
        let f = first_beat("ios", None).await;
        assert!(f.contains("\"active\":false"), "ios, never told: {f}");
        // an explicit None ("unknown") on a phone is the same, not a bodiless beat
        let f = first_beat("android", Some(None)).await;
        assert!(f.contains("\"active\":false"), "android, told unknown: {f}");
        // the platform saying "foreground" is what makes a phone visible
        let f = first_beat("android", Some(Some(true))).await;
        assert!(f.contains("\"active\":true"), "android, foreground: {f}");
        let f = first_beat("ios", Some(Some(false))).await;
        assert!(f.contains("\"active\":false"), "ios, background: {f}");
    }

    #[tokio::test]
    async fn a_non_phone_caller_keeps_the_bodiless_beat() {
        // control: cl-cli and desktop-class callers do not tell the gateway anything and are meant to count as present.
        for platform in ["test", "cli", "windows"] {
            let f = first_beat(platform, None).await;
            assert!(!f.contains("active") && !f.contains("data"), "{platform}: {f}");
        }
    }

    // ── N-02: header auth, the 1008 fallback against an old API ──

    async fn run_gateway(fake: &Fake, ms: u64) -> Vec<GatewayEvent> {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let g = Gateway::spawn(api_for(&fake.url, "android"), tx);
        let ev = collect_until(&mut rx, ms, |_| false).await;
        drop(g);
        ev
    }

    async fn ack_all(mut ws: tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>) {
        while let Some(Ok(m)) = ws.next().await {
            if let Message::Text(t) = m {
                if t.contains("presence:heartbeat") { let _ = ws.send(Message::text(json!({ "event": "presence:ack" }).to_string())).await; }
            }
        }
    }

    #[tokio::test]
    async fn a_modern_api_is_dialled_with_the_header_and_a_clean_url_exactly_once() {
        let fake = fake_server_as(Srv::Modern, |_, ws| ack_all(ws)).await;
        let ev = run_gateway(&fake, 1_500).await;
        assert!(ev.iter().any(|e| matches!(e, GatewayEvent::State(ConnState::Open))), "{ev:?}");
        let reqs = fake.reqs.lock().unwrap().clone();
        assert_eq!(reqs.len(), 1, "no probe against a server that speaks header auth: {reqs:?}");
        assert!(reqs[0].0.ends_with("/v1/ws?version=0.0.0-test&platform=android"), "{}", reqs[0].0);
        assert!(!reqs[0].0.contains("token") && !reqs[0].0.contains("attest"), "{}", reqs[0].0);
        assert_eq!(reqs[0].1.as_deref(), Some("cipherline.v1, cl-token.a"));
    }

    #[tokio::test]
    async fn an_old_api_closing_1008_gets_exactly_one_query_probe_then_the_session_stays_on_the_old_form() {
        let fake = fake_server_as(Srv::Old, |_, ws| ack_all(ws)).await;
        let (tx, mut rx) = mpsc::unbounded_channel();
        let api = api_for(&fake.url, "android");
        let g = Gateway::spawn(api, tx);
        let _ = collect_until(&mut rx, 2_500, |e| matches!(e, GatewayEvent::Event { name, .. } if name == "presence:ack")).await;
        drop(g);
        let reqs = fake.reqs.lock().unwrap().clone();
        assert_eq!(reqs.len(), 2, "header attempt then ONE query probe, no loop: {reqs:?}");
        assert_eq!(reqs[0].1.as_deref(), Some("cipherline.v1, cl-token.a"));
        assert!(!reqs[0].0.contains("token="));
        assert!(reqs[1].0.contains("token=a&version=0.0.0-test&platform=android"), "{}", reqs[1].0);
        assert!(reqs[1].1.is_none(), "the probe offers no protocol");
    }

    #[tokio::test]
    async fn after_a_confirmed_probe_a_later_redial_goes_straight_to_the_old_form() {
        // connection 0 (header) is closed 1008 by the Old server; connection 1 (probe) confirms, then drops; connection 2 must be query.
        let fake = fake_server_as(Srv::Old, |i, mut ws| async move {
            ack_one(&mut ws).await;
            if i == 1 { tokio::time::sleep(Duration::from_millis(300)).await; drop(ws); } else { while ws.next().await.is_some() {} }
        }).await;
        let _ = run_gateway(&fake, 3_500).await;
        let reqs = fake.reqs.lock().unwrap().clone();
        assert!(reqs.len() >= 3, "{reqs:?}");
        assert!(reqs[0].1.is_some() && !reqs[0].0.contains("token="));
        for r in &reqs[1..] { assert!(r.0.contains("token=") && r.1.is_none(), "{r:?}"); }
    }

    #[tokio::test]
    async fn a_server_that_selects_no_protocol_is_a_failed_handshake_and_is_not_used() {
        let fake = fake_server_as(Srv::NoSelect, |_, ws| ack_all(ws)).await;
        let ev = run_gateway(&fake, 1_200).await;
        assert!(!ev.iter().any(|e| matches!(e, GatewayEvent::State(ConnState::Open))), "{ev:?}");
        assert!(ev.iter().any(|e| matches!(e, GatewayEvent::DialFailed { cause, .. } if cause.contains("subprotocol"))), "{ev:?}");
    }

    #[tokio::test]
    async fn the_fatal_close_codes_are_unchanged_under_header_auth() {
        for (code, want) in [(4426u16, GatewayStop::UpgradeRequired), (4401, GatewayStop::AttestationRequired), (4403, GatewayStop::SessionRevoked)] {
            let fake = fake_server(move |_, mut ws| async move {
                let _ = ws.close(Some(tokio_tungstenite::tungstenite::protocol::CloseFrame { code: code.into(), reason: "x".into() })).await;
            }).await;
            let (tx, mut rx) = mpsc::unbounded_channel();
            let g = Gateway::spawn(api_for(&fake.url, "android"), tx);
            let ev = collect_until(&mut rx, 3_000, |e| matches!(e, GatewayEvent::Stopped(_))).await;
            drop(g);
            assert!(ev.iter().any(|e| matches!(e, GatewayEvent::Stopped(s) if *s == want)), "{code}: {ev:?}");
            assert_eq!(fake.reqs.lock().unwrap().len(), 1, "{code}: a fatal close never probes");
        }
    }

    /// DEV TOOL, not a test: opens the real gateway as a phone against a running dev stack and holds it for `CL_LIVE_SECS` (default 20), so a
    /// second client can watch what the server publishes. `CL_LIVE_WS` (ws://127.0.0.1:3005/v1/ws), `CL_LIVE_TOKEN` (an access token),
    /// `CL_LIVE_PLATFORM` (android | ios, default android), `CL_LIVE_TELL` = `none` (never told: the push-wake / VoIP / background-scene case),
    /// `bg`, `fg` or `fg_then_bg`. Run: `cargo test --release -p cl-net live_phone_probe -- --ignored --nocapture`.
    #[tokio::test]
    #[ignore]
    async fn live_phone_probe() {
        let (Ok(ws), Ok(token)) = (std::env::var("CL_LIVE_WS"), std::env::var("CL_LIVE_TOKEN")) else { return };
        let platform = std::env::var("CL_LIVE_PLATFORM").unwrap_or_else(|_| "android".into());
        let secs: u64 = std::env::var("CL_LIVE_SECS").ok().and_then(|v| v.parse().ok()).unwrap_or(20);
        let api = api_for(&ws, &platform);
        api.set_tokens(Some(crate::api::TokenPair { access: token, refresh: "r".into() }));
        let (tx, mut rx) = mpsc::unbounded_channel();
        let g = Gateway::spawn(api, tx);
        let tell = std::env::var("CL_LIVE_TELL").unwrap_or_else(|_| "none".into());
        match tell.as_str() { "bg" => g.set_attention(Some(false)), "fg" | "fg_then_bg" => g.set_attention(Some(true)), _ => {} }
        eprintln!("live_phone_probe: platform={platform} tell={tell}");
        let half = Duration::from_secs(secs / 2);
        let _ = collect_until(&mut rx, half.as_millis() as u64, |_| false).await;
        if tell == "fg_then_bg" { g.set_attention(Some(false)); eprintln!("live_phone_probe: now background"); }
        let _ = collect_until(&mut rx, half.as_millis() as u64, |_| false).await;
        drop(g);
    }

    /// DEV TOOL, not a test: dials a running dev API with the real gateway and prints every event (diagnostics carry no URL / token), so the
    /// header-auth attempt and the old-API fallback can be seen. `CL_LIVE_WS`, `CL_LIVE_TOKEN` (access JWT), `CL_LIVE_SECS` (default 12).
    /// Run: `cargo test -p cl-net live_header_auth_probe -- --ignored --nocapture`.
    #[tokio::test]
    #[ignore]
    async fn live_header_auth_probe() {
        let (Ok(ws), Ok(token)) = (std::env::var("CL_LIVE_WS"), std::env::var("CL_LIVE_TOKEN")) else { return };
        let secs: u64 = std::env::var("CL_LIVE_SECS").ok().and_then(|v| v.parse().ok()).unwrap_or(12);
        let api = api_for(&ws, "android");
        api.set_tokens(Some(crate::api::TokenPair { access: token, refresh: "r".into() }));
        let (tx, mut rx) = mpsc::unbounded_channel();
        let g = Gateway::spawn(api, tx);
        let ev = collect_until(&mut rx, secs * 1000, |_| false).await;
        drop(g);
        for e in &ev { if !matches!(e, GatewayEvent::Event { .. }) { eprintln!("live: {e:?}"); } }
        let acks = ev.iter().filter(|e| matches!(e, GatewayEvent::Event { name, .. } if name == "presence:ack")).count();
        eprintln!("live: presence:ack x{acks}");
        assert!(acks > 0, "never connected");
    }
}
