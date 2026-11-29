//! The whole-pane "Getting this channel's keys" state of a server channel (desktop
//! `utils/channelKeyWait.ts` + `hooks/useChannelKeyWait.ts` + `components/ChannelKeyWait.tsx` copy).
//!
//! A channel whose on-screen rows need a key this device does not hold yet shows a staged
//! key-loading view INSTEAD of a feed of "Couldn't decrypt" pills, on every open; a wait nobody
//! answers hands over to the feed with ONE banner and the placeholders collapsed (`placeholders::
//! key_runs`), remembered per channel until a key arrives. Stages come from REAL signals only
//! (request acknowledged, key installed, page decrypt running) — no timer pretends to be progress.
//!
//! The decision logic is pure (`needs_key_wait_state`, `derive_stage`, `next_banner`, ...) and the
//! per-open lifecycle (`PaneState::step`) is a deterministic function of `(rows, signals, now)`, so
//! it is unit-tested without a UI. The UI opens a pane on mount (`pane_open`) and polls `pane_view`.
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use cl_net::api::now_ms;

use crate::engine::Engine;

/// Desktop `HISTORY_PAGE_SIZE`: the newest page the decision looks at.
pub const PAGE_SIZE: usize = 100;
pub const VISIBLE_ROWS: usize = 25;
pub const STALL_MS: i64 = 18_000;
pub const MIN_BEFORE_STALL_MS: i64 = 6_000;
pub const STALLED_DWELL_MS: i64 = 4_000;
pub const GIVE_UP_MEMORY_MS: i64 = 10 * 60_000;
pub const KEY_RECEIVED_GRACE_MS: i64 = 10_000;
pub const EXIT_MS: i64 = 480;
pub const REDUCED_EXIT_MS: i64 = 160;
pub const DECRYPT_HOLD_MS: i64 = 4_000;
pub const REGRESSION_HOLD_MS: i64 = 800;
pub const PENDING_MAX_MS: i64 = 1_200;

// ── rows ────────────────────────────────────────────────────────────────────────────────

/// What one row says about the keys this device holds (desktop `placeholderReason`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    /// Decrypted (or this device's own send).
    Readable,
    /// A local, never-encrypted row ("X joined the server."): says nothing about keys.
    Neutral,
    /// `waiting_key` — the one failure a key request can fix.
    KeyMissing,
    /// A key for the epoch is held, but not the one used.
    KeyMismatch,
    /// Withheld by permission / unverifiable sender: no key will fix it.
    Other,
}

impl Row {
    /// From the placeholder reason stored on a row (`""` = not a placeholder).
    pub fn from_reason(reason: &str, neutral: bool) -> Row {
        match reason {
            "" if neutral => Row::Neutral,
            "" => Row::Readable,
            "waiting_key" => Row::KeyMissing,
            "key_mismatch" => Row::KeyMismatch,
            _ => Row::Other,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PageSummary { pub readable: u32, pub key_missing: u32, pub key_mismatch: u32, pub other: u32 }

fn newest_page(rows: &[Row]) -> &[Row] { &rows[rows.len().saturating_sub(PAGE_SIZE)..] }

pub fn summarize_newest_page(rows: &[Row]) -> PageSummary {
    let mut s = PageSummary::default();
    for r in newest_page(rows) {
        match r {
            Row::KeyMissing => s.key_missing += 1,
            Row::KeyMismatch => s.key_mismatch += 1,
            Row::Other => s.other += 1,
            Row::Readable => s.readable += 1,
            Row::Neutral => {}
        }
    }
    s
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WindowSummary { pub total: u32, pub key_missing: u32, pub newest_waiting: bool }

/// The newest `VISIBLE_ROWS` encrypted rows (what is on screen when a channel opens).
pub fn summarize_visible_window(rows: &[Row]) -> WindowSummary {
    let mut out = WindowSummary::default();
    for r in rows.iter().rev() {
        if out.total as usize >= VISIBLE_ROWS { break; }
        if *r == Row::Neutral { continue; }
        if out.total == 0 { out.newest_waiting = *r == Row::KeyMissing; }
        out.total += 1;
        if *r == Row::KeyMissing { out.key_missing += 1; }
    }
    out
}

/// True when the open channel should show the key-loading view instead of its feed
/// (desktop `needsKeyWaitState`): something waits on a key, waiting rows outnumber the rows no key
/// will fix, and the NEWEST message waits / the visible window is mostly waiting / a first key is
/// still pending and the page has more waiting than readable rows.
pub fn needs_key_wait_state(rows: &[Row], newest_key_pending: bool) -> bool {
    let page = newest_page(rows);
    let s = summarize_newest_page(page);
    if s.key_missing == 0 || s.key_missing <= s.key_mismatch + s.other { return false; }
    let v = summarize_visible_window(page);
    if v.newest_waiting || v.key_missing * 2 > v.total { return true; }
    newest_key_pending && s.key_missing > s.readable
}

/// Whether the feed warrants the ONE "waiting for someone with the keys" banner: the NEWEST
/// encrypted message is waiting (desktop `needsKeyWaitBanner`; stricter on purpose).
pub fn needs_key_wait_banner(rows: &[Row]) -> bool {
    let page = newest_page(rows);
    let s = summarize_newest_page(page);
    if s.key_missing == 0 || s.key_missing <= s.key_mismatch + s.other { return false; }
    summarize_visible_window(page).newest_waiting
}

/// Any row that says something about which keys are held (not only local system lines).
pub fn has_encrypted_rows(rows: &[Row]) -> bool { rows.iter().any(|r| *r != Row::Neutral) }

// ── stages ──────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage { Asking, Asked, Stalled, Received, Building }

impl Stage {
    pub fn rank(self) -> u8 { match self { Stage::Asking => 0, Stage::Asked | Stage::Stalled => 1, Stage::Received => 2, Stage::Building => 3 } }
    pub fn name(self) -> &'static str { match self { Stage::Asking => "asking", Stage::Asked => "asked", Stage::Stalled => "stalled", Stage::Received => "received", Stage::Building => "building" } }
    /// Desktop `KEY_WAIT_COPY` (title, detail).
    pub fn copy(self) -> (&'static str, &'static str) {
        match self {
            Stage::Asking => ("Asking online members for encryption keys…", "This channel is end-to-end encrypted. Its keys come from other members’ devices — never from the server."),
            Stage::Asked => ("Asking online members for encryption keys…", "Request sent. The first member’s device to see it will pass the keys along."),
            Stage::Stalled => ("No one who can share keys has answered yet", "They may all be offline right now. Your device keeps asking, and messages unlock on their own as soon as one of them answers."),
            Stage::Received => ("Keys received — decrypting messages…", "A member’s device sent this channel’s keys. Unlocking the history on this device."),
            Stage::Building => ("Building the chat…", "Decrypting the latest messages on this device."),
        }
    }
}

/// Desktop `KEY_WAIT_BANNER_COPY`.
pub const BANNER_TITLE: &str = "Waiting for someone with the keys to come online";
pub const BANNER_DETAIL: &str = "Locked messages here unlock on their own as soon as a member who has this channel’s keys is online.";
pub const BANNER_RETRY: &str = "Ask again";
pub const BANNER_RETRIED: &str = "Asked";

/// Per-channel signals. `*_seq` come from one monotonic counter so "did X happen after Y" never
/// depends on clock resolution.
#[derive(Clone, Debug, Default)]
pub struct Signals {
    pub first_request_ack_at: Option<i64>,
    pub request_ack_seq: u64,
    pub key_received_seq: u64,
    pub key_received_at: Option<i64>,
    pub active_decrypts: Vec<u64>,
    pub last_done_decrypt_seq: u64,
    pub newest_key_pending: bool,
    pub gave_up_at: Option<i64>,
    pub gave_up_key_seq: u64,
    /// signin-keys: a pull saw this channel's key envelopes waiting for this device and left them for its follow-up (a check it needs
    /// was throttled). A real signal — the keys were SENT — so the wait reads "received", not "no one has answered".
    pub keys_arriving_at: Option<i64>,
}

/// How long a "keys are waiting to be installed" signal holds the received copy without a follow-up pull confirming it.
pub const ARRIVING_FRESH_MS: i64 = 30_000;

fn keys_arriving(s: &Signals, now: i64) -> bool { s.keys_arriving_at.is_some_and(|at| now >= at && now - at < ARRIVING_FRESH_MS) }

pub fn is_decrypting(s: &Signals) -> bool { !s.active_decrypts.is_empty() }

/// When the waiting copy turns into "no one has answered".
pub fn stall_at(s: &Signals, shown_at: i64) -> i64 {
    let since = s.first_request_ack_at.map_or(shown_at, |a| a.min(shown_at));
    (shown_at + MIN_BEFORE_STALL_MS).max(since + STALL_MS)
}

pub fn derive_stage(s: &Signals, shown_at: i64, now: i64) -> Stage {
    let key = s.key_received_seq;
    if key > 0 {
        if s.active_decrypts.iter().any(|d| *d > key) { return Stage::Building; }
        if key > s.last_done_decrypt_seq && s.key_received_at.is_none_or(|at| now - at < KEY_RECEIVED_GRACE_MS) { return Stage::Received; }
        // Tried, and the page is still unreadable: that key was for another epoch. Fall through.
    }
    if keys_arriving(s, now) { return Stage::Received; }
    if now >= stall_at(s, shown_at) { return Stage::Stalled; }
    if s.request_ack_seq > 0 { Stage::Asked } else { Stage::Asking }
}

/// When a layer that is still waiting hands over to the feed + banner: the stalled copy has been
/// readable for `STALLED_DWELL_MS` and no key has arrived for `STALL_MS` (progress is not a reason
/// to give up).
pub fn give_up_at(s: &Signals, shown_at: i64) -> i64 {
    let base = stall_at(s, shown_at) + STALLED_DWELL_MS;
    let since_key = s.key_received_at.map_or(0, |at| at + STALL_MS);
    let since_arriving = s.keys_arriving_at.map_or(0, |at| at + STALL_MS);
    base.max(since_key).max(since_arriving)
}

/// This channel's last wait went unanswered recently and no key has arrived since.
pub fn is_give_up_remembered(s: &Signals, now: i64) -> bool {
    s.gave_up_at.is_some_and(|at| s.key_received_seq == s.gave_up_key_seq && now - at < GIVE_UP_MEMORY_MS)
}

pub struct BannerInput<'a> {
    pub wanted: bool,
    pub layer_up: bool,
    pub gave_up: bool,
    pub waiting_since: Option<i64>,
    pub now: i64,
    pub signals: &'a Signals,
    pub latched: bool,
}

/// The banner's next state — a LATCH so it cannot flap (desktop `nextKeyWaitBanner`).
pub fn next_banner(i: &BannerInput) -> bool {
    if !i.wanted || i.layer_up { return false; }
    if i.latched || i.gave_up { return true; }
    let Some(since) = i.waiting_since else { return false };
    if i.now < since + STALL_MS { return false; }
    if is_decrypting(i.signals) { return false; }
    if i.signals.key_received_at.is_some_and(|at| i.now - at < KEY_RECEIVED_GRACE_MS) { return false; }
    if keys_arriving(i.signals, i.now) { return false; }
    true
}

// ── the signal store ────────────────────────────────────────────────────────────────────

static SEQ: Mutex<u64> = Mutex::new(0);
fn next_seq() -> u64 { let mut g = SEQ.lock().unwrap_or_else(|e| e.into_inner()); *g += 1; *g }

fn signals() -> &'static Mutex<HashMap<String, Signals>> { static S: OnceLock<Mutex<HashMap<String, Signals>>> = OnceLock::new(); S.get_or_init(Default::default) }
fn panes() -> &'static Mutex<HashMap<String, PaneState>> { static P: OnceLock<Mutex<HashMap<String, PaneState>>> = OnceLock::new(); P.get_or_init(Default::default) }

fn with_signals<R>(channel_id: &str, f: impl FnOnce(&mut Signals) -> R) -> R {
    let mut g = signals().lock().unwrap_or_else(|e| e.into_inner());
    f(g.entry(channel_id.to_owned()).or_default())
}
pub fn signals_for(channel_id: &str) -> Signals { with_signals(channel_id, |s| s.clone()) }

/// The server accepted a key request for this channel.
pub fn note_key_request_acked(channel_id: &str, now: i64) {
    let seq = next_seq();
    with_signals(channel_id, |s| { s.request_ack_seq = seq; s.first_request_ack_at.get_or_insert(now); });
}
/// A key envelope for this channel was installed on this device.
pub fn note_channel_key_received(channel_id: &str, now: i64) {
    let seq = next_seq();
    with_signals(channel_id, |s| { s.key_received_seq = seq; s.key_received_at = Some(now); });
}
/// This device asked while holding no key (true), or the newest epoch has since arrived (false).
pub fn note_newest_key_pending(channel_id: &str, pending: bool) { with_signals(channel_id, |s| s.newest_key_pending = pending); }
/// Key envelopes for this channel are on the server for this device, left for the next pull (see [`Signals::keys_arriving_at`]).
pub fn note_keys_arriving(channel_id: &str, now: i64) { with_signals(channel_id, |s| s.keys_arriving_at = Some(now)); }
fn note_gave_up(channel_id: &str, now: i64) { with_signals(channel_id, |s| { s.gave_up_at = Some(now); s.gave_up_key_seq = s.key_received_seq; }); }

/// A history page for this channel is being decrypted; dropping the guard ends it (exactly once).
pub struct DecryptGuard { channel_id: String, seq: u64 }
pub fn begin_page_decrypt(channel_id: &str) -> DecryptGuard {
    let seq = next_seq();
    with_signals(channel_id, |s| s.active_decrypts.push(seq));
    DecryptGuard { channel_id: channel_id.to_owned(), seq }
}
impl Drop for DecryptGuard {
    fn drop(&mut self) {
        let (seq, done) = (self.seq, self.seq);
        with_signals(&self.channel_id, |s| { s.active_decrypts.retain(|v| *v != seq); s.last_done_decrypt_seq = s.last_done_decrypt_seq.max(done); });
    }
}

/// One channel's signals and pane (tests).
pub fn reset_channel(channel_id: &str) {
    signals().lock().unwrap_or_else(|e| e.into_inner()).remove(channel_id);
    panes().lock().unwrap_or_else(|e| e.into_inner()).remove(channel_id);
}

/// Sign-out.
pub fn reset_all() {
    signals().lock().unwrap_or_else(|e| e.into_inner()).clear();
    panes().lock().unwrap_or_else(|e| e.into_inner()).clear();
}

// ── the pane lifecycle (the hook) ───────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase { Hidden, Pending, Shown, Exiting }

impl Phase {
    pub fn name(self) -> &'static str { match self { Phase::Hidden => "hidden", Phase::Pending => "pending", Phase::Shown => "shown", Phase::Exiting => "exiting" } }
}

/// One mount of a channel's pane (desktop: ChatPane remounts per channel, so every OPEN starts
/// here). Created by [`pane_open`]; advanced by [`PaneState::step`].
#[derive(Clone, Debug)]
pub struct PaneState {
    mounted_at: i64,
    phase: Phase,
    done: bool,
    gave_up: bool,
    shown_at: Option<i64>,
    pending_since: Option<i64>,
    pending_expired: bool,
    holding_since: Option<i64>,
    hold_expired: bool,
    exiting_since: Option<i64>,
    waiting_since: Option<i64>,
    banner_on: bool,
    stage: Option<Stage>,
    regress: Option<(Stage, i64)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PaneView {
    pub phase: Phase,
    pub stage: Stage,
    /// The message list must not render (pending, or the layer is up).
    pub hold_list: bool,
    /// The exit: the list is fading in underneath.
    pub handoff: bool,
    pub banner: bool,
    /// Rows of the newest page still waiting on a key.
    pub waiting_count: u32,
    pub gave_up: bool,
    /// Ask the caller to look again this soon (None = nothing time-driven is pending).
    pub poll_ms: Option<u32>,
}

pub struct PaneInput<'a> {
    pub rows: &'a [Row],
    /// The first history fetch of this channel is still in flight.
    pub loading: bool,
    pub reduced_motion: bool,
    /// This device holds no key at all for the channel (a fresh sign-in / new install).
    pub keyless: bool,
}

/// channel-blank: a channel this device has never read (no rows stored yet), holds no key for, and is still fetching. Its first
/// page can only arrive as "waiting for key" rows, and the fetch itself waits behind the key pull, so the thread used to sit
/// BLANK (no rows, the empty-channel copy held back while loading, no layer) until both finished — "server channels are just
/// blank, they don't say waiting for channel keys". This puts the key-wait layer up for it instead.
pub fn empty_keyless_wait(input: &PaneInput) -> bool { input.loading && input.keyless && !has_encrypted_rows(input.rows) }

impl PaneState {
    pub fn new(now: i64) -> Self {
        PaneState { mounted_at: now, phase: Phase::Hidden, done: false, gave_up: false, shown_at: None, pending_since: None, pending_expired: false,
            holding_since: None, hold_expired: false, exiting_since: None, waiting_since: None, banner_on: false, stage: None, regress: None }
    }

    /// Advance the lifecycle to `now` given what is on screen and the channel's signals. Returns
    /// the view plus whether a wait was just given up (the caller records it via the store).
    pub fn step(&mut self, channel_id: &str, input: &PaneInput, sig: &Signals, now: i64) -> (PaneView, bool) {
        let mut timed_out = false;
        let empty_wait = empty_keyless_wait(input);
        let wants = needs_key_wait_state(input.rows, sig.newest_key_pending) || empty_wait;
        let waiting_count = summarize_newest_page(input.rows).key_missing;
        let decrypting = is_decrypting(sig);
        let refreshing = input.loading || decrypting;
        let blocked = is_give_up_remembered(sig, now);

        // Timers armed by the previous phase.
        if self.phase == Phase::Pending && self.pending_since.is_some_and(|t| now - t >= PENDING_MAX_MS) { self.pending_expired = true; }
        let holding = self.phase == Phase::Shown && !wants && decrypting;
        if holding { if self.holding_since.is_none() { self.holding_since = Some(now); } } else { self.holding_since = None; }
        if self.holding_since.is_some_and(|t| now - t >= DECRYPT_HOLD_MS) { self.hold_expired = true; }
        if self.phase == Phase::Exiting && self.exiting_since.is_some_and(|t| now - t >= if input.reduced_motion { REDUCED_EXIT_MS } else { EXIT_MS }) {
            self.phase = Phase::Hidden;
            self.done = true;
        }

        // Phase transitions (React re-renders until stable; a few passes settle it).
        for _ in 0..4 {
            let before = self.phase;
            // (Nothing to hand over to while the first page is still on its way: no give-up then.)
            let give_up_due = self.phase == Phase::Shown && !empty_wait && self.shown_at.is_some_and(|at| !decrypting && now >= give_up_at(sig, at));
            match self.phase {
                Phase::Hidden if !self.done => {
                    if wants {
                        if blocked { self.done = true; self.gave_up = true; }
                        else if refreshing && !self.pending_expired { self.phase = Phase::Pending; self.pending_since = Some(now); }
                        else { self.phase = Phase::Shown; self.shown_at = Some(now); }
                    } else if !refreshing && has_encrypted_rows(input.rows) {
                        self.done = true;
                    }
                }
                Phase::Pending => {
                    if !wants { self.phase = Phase::Hidden; }
                    else if blocked { self.phase = Phase::Hidden; self.done = true; self.gave_up = true; }
                    else if !refreshing || self.pending_expired { self.phase = Phase::Shown; self.shown_at = Some(now); }
                }
                Phase::Shown => {
                    if !wants && (!decrypting || self.hold_expired) { self.phase = Phase::Exiting; self.exiting_since = Some(now); }
                    else if wants && give_up_due { self.phase = Phase::Exiting; self.exiting_since = Some(now); self.gave_up = true; timed_out = true; }
                }
                _ => {}
            }
            if self.phase == before { break; }
        }
        if timed_out { note_gave_up(channel_id, now); }

        // The fallback banner (a latch).
        let banner_wanted = needs_key_wait_banner(input.rows);
        self.waiting_since = if banner_wanted { Some(self.waiting_since.unwrap_or(now)) } else { None };
        let banner_in = BannerInput { wanted: banner_wanted, layer_up: matches!(self.phase, Phase::Shown | Phase::Pending), gave_up: self.gave_up,
            waiting_since: self.waiting_since, now, signals: sig, latched: self.banner_on };
        self.banner_on = next_banner(&banner_in);

        // The stage: forward steps at once, a backward step only after a hold, frozen while leaving.
        let since = self.shown_at.unwrap_or(self.mounted_at.max(now));
        let computed = derive_stage(sig, since, now);
        let stage = self.stage.unwrap_or(computed);
        let stage = if self.phase == Phase::Exiting { stage }
            else if computed.rank() >= stage.rank() { self.regress = None; computed }
            else {
                match self.regress {
                    Some((c, at)) if c == computed => if now - at >= REGRESSION_HOLD_MS { self.regress = None; computed } else { stage },
                    _ => { self.regress = Some((computed, now)); stage }
                }
            };
        self.stage = Some(stage);

        // What to poll for: anything time-driven that can still change the view.
        let poll_ms = match self.phase {
            Phase::Hidden if self.done && !self.banner_on && self.waiting_since.is_none() => None,
            Phase::Hidden if !self.done && !wants && !refreshing && !has_encrypted_rows(input.rows) => Some(1000),
            _ => Some(400),
        };
        (PaneView {
            phase: self.phase, stage, hold_list: matches!(self.phase, Phase::Shown | Phase::Pending), handoff: self.phase == Phase::Exiting,
            banner: self.banner_on, waiting_count, gave_up: self.gave_up, poll_ms,
        }, timed_out)
    }
}

fn active() -> &'static Mutex<Option<String>> { static A: Mutex<Option<String>> = Mutex::new(None); &A }
/// The channel whose pane mounted last: the "open channel" the re-ask schedule serves first.
pub fn active_channel() -> Option<String> { active().lock().unwrap_or_else(|e| e.into_inner()).clone() }

/// A pane mounts: forget the previous mount's lifecycle for this channel (the signals stay).
pub fn pane_open(channel_id: &str, now: i64) {
    *active().lock().unwrap_or_else(|e| e.into_inner()) = Some(channel_id.to_owned());
    panes().lock().unwrap_or_else(|e| e.into_inner()).insert(channel_id.to_owned(), PaneState::new(now));
}

impl Engine {
    /// The rows' key-relevance for the newest page of a server channel, from this device's store.
    fn pane_rows(&self, channel_id: &str) -> Vec<Row> {
        let rows = self.with_read(|s| cl_store::repo::messages_before(s.conn(), channel_id, None, PAGE_SIZE as u32)).unwrap_or_default();
        rows.iter().map(|m| {
            let reason = if m.placeholder { serde_json::from_str::<serde_json::Value>(&m.content_json).ok().and_then(|v| v.get("reason").and_then(|r| r.as_str()).map(str::to_owned)).unwrap_or_else(|| "waiting_key".into()) } else { String::new() };
            Row::from_reason(&reason, !m.placeholder && m.kind == "system")
        }).collect()
    }

    /// A channel pane is mounting: start its key-wait lifecycle afresh (desktop: ChatPane remounts).
    pub fn key_wait_pane_open(&self, channel_id: &str) { pane_open(channel_id, now_ms()); }

    /// Where the channel's key-wait lifecycle stands now. `loading`: its first history fetch is
    /// still running.
    pub fn key_wait_pane_view(&self, channel_id: &str, loading: bool, reduced_motion: bool) -> PaneView {
        let rows = self.pane_rows(channel_id);
        let sig = signals_for(channel_id);
        let now = now_ms();
        let mut g = panes().lock().unwrap_or_else(|e| e.into_inner());
        let st = g.entry(channel_id.to_owned()).or_insert_with(|| PaneState::new(now));
        let keyless = self.keyring(channel_id).latest_epoch(channel_id).is_none();
        st.step(channel_id, &PaneInput { rows: &rows, loading, reduced_motion, keyless }, &sig, now).0
    }

    /// "Ask again" (desktop `onRetryChannelKeys`): file a fresh key request naming nothing (every
    /// epoch we lack) and pull what is already waiting.
    pub async fn retry_channel_keys(&self, server_id: &str, channel_id: &str) {
        if self.request_channel_keys_forced(server_id, channel_id, &[]).await.is_ok() { note_key_request_acked(channel_id, now_ms()); }
        let _ = self.pull_channel_keys(server_id).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Row::*;

    fn rows(r: &[Row]) -> Vec<Row> { r.to_vec() }

    #[test]
    fn decision_matches_the_desktop_rules() {
        assert!(!needs_key_wait_state(&[], false), "an empty channel is the composer's business");
        assert!(!needs_key_wait_state(&[Readable, Readable], false));
        assert!(needs_key_wait_state(&rows(&[Readable, KeyMissing]), false), "the newest row waits");
        assert!(!needs_key_wait_state(&rows(&[KeyMissing, Readable]), false), "a history-only gap keeps the feed");
        assert!(needs_key_wait_state(&rows(&[KeyMissing, KeyMissing, Readable]), false), "window mostly waiting");
        assert!(!needs_key_wait_state(&rows(&[Other, Other, KeyMissing]), false), "mostly withheld by permission keeps honest labels");
        assert!(!needs_key_wait_state(&rows(&[KeyMismatch, KeyMissing]), false));
        assert!(!needs_key_wait_state(&rows(&[Neutral]), false), "local system lines alone");
        assert!(needs_key_wait_state(&rows(&[KeyMissing, Readable, Readable, Readable, Readable, Readable, Readable, Readable, Readable, Readable, Readable, KeyMissing, KeyMissing, KeyMissing, KeyMissing, KeyMissing, KeyMissing, KeyMissing, KeyMissing, KeyMissing, KeyMissing, KeyMissing, KeyMissing, KeyMissing, KeyMissing, KeyMissing, KeyMissing, KeyMissing, KeyMissing, KeyMissing, KeyMissing, KeyMissing, KeyMissing, KeyMissing, KeyMissing]), false));
        // Rule c: asked while holding nothing, page has more waiting than readable rows.
        let mut page = vec![KeyMissing; 3]; page.extend([Readable; 30]); page.push(Readable);
        assert!(!needs_key_wait_state(&page, true), "enough readable rows on screen: not pending-driven");
    }

    #[test]
    fn banner_is_stricter_than_the_layer() {
        assert!(needs_key_wait_banner(&rows(&[Readable, KeyMissing])));
        assert!(!needs_key_wait_banner(&rows(&[KeyMissing, KeyMissing, Readable])), "newest reads fine: no banner");
        assert!(!needs_key_wait_banner(&rows(&[Other, Other, KeyMissing])));
    }

    #[test]
    fn stages_come_from_real_signals_only() {
        let t = 1_000_000;
        let mut s = Signals::default();
        assert_eq!(derive_stage(&s, t, t), Stage::Asking);
        note_ack(&mut s, t + 100);
        assert_eq!(derive_stage(&s, t, t + 200), Stage::Asked);
        assert_eq!(derive_stage(&s, t, t + MIN_BEFORE_STALL_MS - 1), Stage::Asked);
        assert_eq!(derive_stage(&s, t, t + STALL_MS + 1), Stage::Stalled, "nothing arrived for the stall budget");
        s.key_received_seq = 5; s.key_received_at = Some(t + 9_000);
        assert_eq!(derive_stage(&s, t, t + 9_500), Stage::Received);
        s.active_decrypts = vec![6];
        assert_eq!(derive_stage(&s, t, t + 9_600), Stage::Building);
        // The decrypt that started after the key finished and the page is still unreadable: that key
        // was for another epoch — never claim progress that did not happen.
        s.active_decrypts.clear(); s.last_done_decrypt_seq = 6;
        assert_ne!(derive_stage(&s, t, t + 9_700), Stage::Received);
        assert_ne!(derive_stage(&s, t, t + 9_700), Stage::Building);
        // A key nothing picked up for the grace window stops being presented as progress.
        let mut s2 = Signals::default(); s2.key_received_seq = 9; s2.key_received_at = Some(t);
        assert_ne!(derive_stage(&s2, t, t + KEY_RECEIVED_GRACE_MS + 1), Stage::Received);
    }

    fn note_ack(s: &mut Signals, at: i64) { s.request_ack_seq = 1; s.first_request_ack_at.get_or_insert(at); }

    #[test]
    fn give_up_waits_out_the_stall_and_dwell_and_is_remembered() {
        let t = 0;
        let s = Signals::default();
        assert_eq!(give_up_at(&s, t), MIN_BEFORE_STALL_MS.max(STALL_MS) + STALLED_DWELL_MS);
        let mut k = Signals::default(); k.key_received_at = Some(30_000);
        assert!(give_up_at(&k, t) >= 30_000 + STALL_MS, "a key that lands keeps the wait alive");
        let mut g = Signals::default(); g.gave_up_at = Some(100); g.gave_up_key_seq = 0;
        assert!(is_give_up_remembered(&g, 100 + GIVE_UP_MEMORY_MS - 1));
        assert!(!is_give_up_remembered(&g, 100 + GIVE_UP_MEMORY_MS), "memory expires");
        g.key_received_seq = 1;
        assert!(!is_give_up_remembered(&g, 200), "a key since then cancels it");
    }

    #[test]
    fn banner_latches_and_waits_for_the_stall_budget() {
        let s = Signals::default();
        let mut i = BannerInput { wanted: true, layer_up: false, gave_up: false, waiting_since: Some(0), now: STALL_MS - 1, signals: &s, latched: false };
        assert!(!next_banner(&i), "still inside the stall budget");
        i.now = STALL_MS;
        assert!(next_banner(&i));
        i.now = 0; i.latched = true;
        assert!(next_banner(&i), "once up it stays up");
        i.layer_up = true;
        assert!(!next_banner(&i), "the layer says it instead");
        i.layer_up = false; i.latched = false; i.gave_up = true;
        assert!(next_banner(&i), "after the layer gave up it is up at once");
        i.wanted = false;
        assert!(!next_banner(&i), "the newest message reads: gone");
        let mut dec = Signals::default(); dec.active_decrypts = vec![1];
        let j = BannerInput { wanted: true, layer_up: false, gave_up: false, waiting_since: Some(0), now: STALL_MS * 3, signals: &dec, latched: false };
        assert!(!next_banner(&j), "a decrypt running is progress");
    }

    #[test]
    fn a_joiner_sees_the_pane_then_hands_over_unanswered_with_one_banner() {
        let ch = "kw-pane-unanswered";
        reset_channel(ch);
        let rs = rows(&[Readable, KeyMissing, KeyMissing]);
        let t = 10_000_000;
        pane_open(ch, t);
        let mut p = PaneState::new(t);
        let inp = |loading| PaneInput { rows: &rs, loading, reduced_motion: false, keyless: false };
        let (v, _) = p.step(ch, &inp(false), &signals_for(ch), t);
        assert_eq!((v.phase, v.hold_list, v.stage), (Phase::Shown, true, Stage::Asking), "no frame of pills");
        note_key_request_acked(ch, t + 500);
        let (v, _) = p.step(ch, &inp(false), &signals_for(ch), t + 1_000);
        assert_eq!(v.stage, Stage::Asked);
        let (v, _) = p.step(ch, &inp(false), &signals_for(ch), t + STALL_MS + 1_000);
        assert_eq!(v.stage, Stage::Stalled);
        let (v, to) = p.step(ch, &inp(false), &signals_for(ch), t + STALL_MS + STALLED_DWELL_MS + 1_000);
        assert!(to && v.phase == Phase::Exiting && v.gave_up, "no one answered: hand over");
        let (v, _) = p.step(ch, &inp(false), &signals_for(ch), t + STALL_MS + STALLED_DWELL_MS + 1_000 + EXIT_MS + 1);
        assert_eq!((v.phase, v.hold_list, v.banner), (Phase::Hidden, false, true), "feed + ONE banner");
        assert_eq!(v.waiting_count, 2);
        assert!(is_give_up_remembered(&signals_for(ch), t + STALL_MS + STALLED_DWELL_MS + 2_000));
        // Re-opening goes straight to the feed + banner, no replay of the same unanswered wait.
        let t2 = t + STALL_MS + STALLED_DWELL_MS + 5_000;
        let mut p2 = PaneState::new(t2);
        let (v, _) = p2.step(ch, &inp(false), &signals_for(ch), t2);
        assert_eq!((v.phase, v.banner, v.gave_up), (Phase::Hidden, true, true));
        // A key arriving clears the memory.
        note_channel_key_received(ch, t2 + 1_000);
        assert!(!is_give_up_remembered(&signals_for(ch), t2 + 1_001));
        reset_channel(ch);
    }

    #[test]
    fn a_key_and_a_decrypt_resolve_the_pane() {
        let ch = "kw-pane-resolves";
        reset_channel(ch);
        let t = 20_000_000;
        let waiting = rows(&[Readable, KeyMissing]);
        let readable = rows(&[Readable, Readable]);
        let mut p = PaneState::new(t);
        let inp = |r: &'static [Row]| PaneInput { rows: r, loading: false, reduced_motion: false, keyless: false };
        static W: [Row; 2] = [Readable, KeyMissing];
        static R: [Row; 2] = [Readable, Readable];
        let _ = (&waiting, &readable);
        let (v, _) = p.step(ch, &inp(&W), &signals_for(ch), t);
        assert_eq!(v.phase, Phase::Shown);
        note_channel_key_received(ch, t + 2_000);
        let g = begin_page_decrypt(ch);
        let (v, _) = p.step(ch, &inp(&W), &signals_for(ch), t + 2_100);
        assert_eq!(v.stage, Stage::Building);
        drop(g);
        let (v, _) = p.step(ch, &inp(&R), &signals_for(ch), t + 2_200);
        assert_eq!(v.phase, Phase::Exiting, "the page is readable");
        let (v, _) = p.step(ch, &inp(&R), &signals_for(ch), t + 2_200 + EXIT_MS);
        assert_eq!((v.phase, v.hold_list, v.banner), (Phase::Hidden, false, false));
        // Reduced motion leaves faster.
        let mut q = PaneState::new(t);
        q.step(ch, &PaneInput { rows: &W, loading: false, reduced_motion: true, keyless: false }, &signals_for(ch), t);
        q.step(ch, &PaneInput { rows: &R, loading: false, reduced_motion: true, keyless: false }, &signals_for(ch), t + 100);
        let (v, _) = q.step(ch, &PaneInput { rows: &R, loading: false, reduced_motion: true, keyless: false }, &signals_for(ch), t + 100 + REDUCED_EXIT_MS);
        assert_eq!(v.phase, Phase::Hidden);
        reset_channel(ch);
    }

    #[test]
    fn keys_already_installed_heal_during_the_open_without_painting_the_layer() {
        let ch = "kw-pane-pending";
        reset_channel(ch);
        let t = 30_000_000;
        static W: [Row; 2] = [Readable, KeyMissing];
        static R: [Row; 2] = [Readable, Readable];
        let mut p = PaneState::new(t);
        let (v, _) = p.step(ch, &PaneInput { rows: &W, loading: true, reduced_motion: false, keyless: false }, &signals_for(ch), t);
        assert_eq!((v.phase, v.hold_list), (Phase::Pending, true), "list held back, layer not painted");
        let (v, _) = p.step(ch, &PaneInput { rows: &R, loading: false, reduced_motion: false, keyless: false }, &signals_for(ch), t + 300);
        assert_eq!((v.phase, v.hold_list), (Phase::Hidden, false));
        // Pending is short by construction.
        let mut q = PaneState::new(t);
        q.step(ch, &PaneInput { rows: &W, loading: true, reduced_motion: false, keyless: false }, &signals_for(ch), t);
        let (v, _) = q.step(ch, &PaneInput { rows: &W, loading: true, reduced_motion: false, keyless: false }, &signals_for(ch), t + PENDING_MAX_MS + 1);
        assert_eq!(v.phase, Phase::Shown);
        reset_channel(ch);
    }

    #[test]
    fn the_layer_never_comes_back_after_a_readable_page() {
        let ch = "kw-pane-done";
        reset_channel(ch);
        let t = 40_000_000;
        static R: [Row; 2] = [Readable, Readable];
        static W: [Row; 3] = [Readable, Readable, KeyMissing];
        let mut p = PaneState::new(t);
        p.step(ch, &PaneInput { rows: &R, loading: false, reduced_motion: false, keyless: false }, &signals_for(ch), t);
        // A later undecryptable live message must not make it flicker.
        let (v, _) = p.step(ch, &PaneInput { rows: &W, loading: false, reduced_motion: false, keyless: false }, &signals_for(ch), t + 1_000);
        assert_eq!(v.phase, Phase::Hidden);
        // A joiner's own "joined" line (neutral) must not latch it off before the history lands.
        let mut j = PaneState::new(t);
        static N: [Row; 1] = [Neutral];
        j.step(ch, &PaneInput { rows: &N, loading: false, reduced_motion: false, keyless: false }, &signals_for(ch), t);
        let (v, _) = j.step(ch, &PaneInput { rows: &W, loading: false, reduced_motion: false, keyless: false }, &signals_for(ch), t + 500);
        assert_eq!(v.phase, Phase::Shown);
        reset_channel(ch);
    }

    #[test]
    fn a_fresh_device_opening_a_channel_it_has_never_read_sees_the_key_wait_not_a_blank_thread() {
        // channel-blank (owner 2026-11-25): fresh sign-in, no rows stored yet, no key held, the first fetch still running (it waits
        // behind the key pull). It used to be Hidden with nothing held: no rows, no empty copy (held while loading), no layer = blank.
        let ch = "kw-pane-fresh";
        reset_channel(ch);
        let t = 50_000_000;
        static E: [Row; 0] = [];
        static N: [Row; 1] = [Neutral];
        static W: [Row; 3] = [KeyMissing, KeyMissing, KeyMissing];
        let fresh = |rows: &'static [Row], loading: bool| PaneInput { rows, loading, reduced_motion: false, keyless: true };
        let mut p = PaneState::new(t);
        let (v, _) = p.step(ch, &fresh(&E, true), &signals_for(ch), t);
        assert_eq!((v.phase, v.hold_list), (Phase::Pending, true), "a fast fetch does not flash the layer");
        let (v, _) = p.step(ch, &fresh(&E, true), &signals_for(ch), t + PENDING_MAX_MS + 1);
        assert_eq!((v.phase, v.stage), (Phase::Shown, Stage::Asking), "then the key-wait layer, not a blank thread");
        // A local "X joined" line says nothing about keys: still waiting.
        let (v, _) = p.step(ch, &fresh(&N, true), &signals_for(ch), t + PENDING_MAX_MS + 500);
        assert_eq!(v.phase, Phase::Shown);
        // A slow fetch is not a reason to give up: nothing could be handed over yet.
        let (v, to) = p.step(ch, &fresh(&E, true), &signals_for(ch), t + STALL_MS + STALLED_DWELL_MS + 60_000);
        assert!(!to && v.phase == Phase::Shown && v.stage == Stage::Stalled, "{v:?}");
        // The page lands as waiting rows after that long unanswered wait: the ordinary hand-over to the feed (placeholders) + banner.
        let (v, _) = p.step(ch, &fresh(&W, false), &signals_for(ch), t + STALL_MS + STALLED_DWELL_MS + 60_100);
        assert_eq!((v.phase, v.gave_up), (Phase::Exiting, true));
        let (v, _) = p.step(ch, &fresh(&W, false), &signals_for(ch), t + STALL_MS + STALLED_DWELL_MS + 60_100 + EXIT_MS);
        assert_eq!((v.phase, v.hold_list, v.banner), (Phase::Hidden, false, true));
        reset_channel(ch);
        // A page that lands quickly as waiting rows: the same layer carries on (no flicker through hidden).
        let mut f = PaneState::new(t);
        f.step(ch, &fresh(&E, true), &signals_for(ch), t);
        f.step(ch, &fresh(&E, true), &signals_for(ch), t + PENDING_MAX_MS + 1);
        let (v, _) = f.step(ch, &fresh(&W, false), &signals_for(ch), t + PENDING_MAX_MS + 2_000);
        assert_eq!(v.phase, Phase::Shown);
        reset_channel(ch);
        // The channel really is empty: the layer leaves and the empty-channel copy shows.
        let mut q = PaneState::new(t);
        q.step(ch, &fresh(&E, true), &signals_for(ch), t);
        q.step(ch, &fresh(&E, true), &signals_for(ch), t + PENDING_MAX_MS + 1);
        let (v, _) = q.step(ch, &fresh(&E, false), &signals_for(ch), t + PENDING_MAX_MS + 300);
        assert_eq!(v.phase, Phase::Exiting);
        // A device that already holds a key for it and is merely refreshing: no layer (the feed shows a spinner instead).
        let mut r = PaneState::new(t);
        let (v, _) = r.step(ch, &PaneInput { rows: &E, loading: true, reduced_motion: false, keyless: false }, &signals_for(ch), t + PENDING_MAX_MS + 1);
        assert_eq!((v.phase, v.hold_list), (Phase::Hidden, false));
        reset_channel(ch);
    }

    #[test]
    fn row_classification() {
        assert_eq!(Row::from_reason("", false), Readable);
        assert_eq!(Row::from_reason("", true), Neutral);
        assert_eq!(Row::from_reason("waiting_key", false), KeyMissing);
        assert_eq!(Row::from_reason("history_restricted", false), Other);
        assert_eq!(Row::from_reason("unverified", false), Other);
    }
}
