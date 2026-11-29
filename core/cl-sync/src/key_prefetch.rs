//! Proactive channel-key acquisition: the REQUESTER side for every channel the member can see, opened or not
//! (desktop `utils/channelKeyPrefetch.ts` + `Dashboard.requestMissingChannelKeys` / `fileKeyRequests` /
//! the repair sweep; `utils/channelKeyDistribution.ts` `computeMissingEpochsForChannel` / `decideGapReask`).
//!
//! Before this module the phone asked for a channel's key only when a channel was OPENED (or sent into), so a fresh device
//! stayed keyless for every channel it had not opened ("I have to go into each channel individually to get the keys").
//! Desktop files the asks for the whole server at connect / server open / join / permission and channel-list change and on
//! a 5-minute tick, and repairs history gaps (older epochs a held key set lacks) by exact epoch. This is that, with all of
//! desktop's bounds kept so it cannot become a request storm (2026-10-07 / 10-09 / 10-14 incidents):
//!
//!  * `plan_key_prefetch` decides WHICH channels need an ask NOW: an ask is only planned for a channel the device does not
//!    hold the newest epoch of; a channel it cannot view / connect to, one never minted (`latest_epoch` 0) and one whose
//!    newest epoch is held are never asked; an unchanged ask is not repeated inside 60 s; a stale-epoch channel is re-asked
//!    by the tick only on desktop's exponential back-off (5 min doubling to 2 h); a stale channel names the epochs it
//!    lacks, only a keyless one asks for "everything".
//!  * the repair sweep (`GET /servers/:sid/key-epochs`) names every server-registered epoch (inside the 30-day prune horizon,
//!    not past what any holder keeps) the device does not hold, and asks for exactly those; an UNCHANGED gap is re-asked
//!    on the same 5 min -> 2 h back-off (`decide_gap_reask`) because an epoch no online holder has can never be served and
//!    every ask makes every holder re-send what it has. A held epoch whose fingerprint differs from the server's arbitrated
//!    one is discarded and re-requested; one the server has no fingerprint for is claimed (capped per sweep).
//!  * one `Limiter` is the account-wide view of the API's key-request bucket (a sliding 60 s window: background asks stop at
//!    50 POSTs, an interactive one at 58) plus a 429 back-off (5 s doubling to 60 s, Retry-After honoured); every path that
//!    POSTs a request records into it. A throttled ask goes BACK in the queue (<= 8 tries), it is not dropped.
//!  * the `Queue` is one background worker, priority order forced > keyless > stale > gap, one entry per channel (a second
//!    ask merges), and everything queued for one server goes in ONE `POST /servers/:sid/key-requests` (<= 100 channels). The
//!    batch bucket is 10 calls / 10 s on the API, so batch POSTs are spaced 1.1 s (desktop 150 ms; its serial per-server
//!    sweep was slower than that anyway). An API without the route (404/405) falls back to the per-channel route, remembered.
//!  * a queued ask is re-checked just before it is sent: it names only what is STILL missing, and one whose newest epoch
//!    arrived meanwhile becomes the history-gap ask instead of being dropped (`refine_queued_ask`).
//!
//! What runs when (battery-2): the connect sweep and the 5-minute tick run only in the foreground (`sweep_allowed`; the lean
//! background open / push wake pass never starts one, and the missed sweep is made up by the next foreground); opening a
//! server (the UI's `refresh_server_layout`) and joining one run on demand. The decisions here are pure and clock-injected.
use std::collections::{HashMap, HashSet};

use cl_net::api::now_ms;
use cl_net::reqwest::Method;
use serde_json::{json, Value};

use crate::engine::Engine;
use crate::key_pacing::KEY_REQUEST_BATCH_MAX;

// ── constants (desktop `channelKeyPrefetch.ts`) ─────────────────────────────────────────

/// Background (planned) asks stop at this many POSTs in any 60 s window...
pub const ASK_SOFT_CEILING: usize = 50;
/// ...and even a forced / interactive ask stops at this, leaving the last slots to the account's other device(s).
pub const ASK_HARD_CEILING: usize = 58;
pub const ASK_WINDOW_MS: i64 = 60_000;
/// Minimum spacing between two single (per-channel) key-request POST starts.
pub const ASK_MIN_GAP_MS: i64 = 150;
/// ...and between two BATCH POSTs (the API's `keyRequestBatch` bucket is 10 / 10 s).
pub const BATCH_MIN_GAP_MS: i64 = 1_100;
/// Cadence of the all-servers background re-evaluation.
pub const PREFETCH_TICK_MS: u64 = 5 * 60_000;
/// A channel asked about inside this window is not asked again by an event trigger.
pub const REASK_DEDUP_MS: i64 = 60_000;
/// A newer newest-epoch than the one last asked about is asked at once, but not twice inside this gap.
pub const NEWER_EPOCH_MIN_GAP_MS: i64 = 10_000;
/// A planned (non-forced) "everything" ask for a channel that ANOTHER path asked about this recently is moot.
pub const DUP_GUARD_MS: i64 = 10_000;
/// A throttled ask goes back in the queue at most this many times.
pub const QUEUE_MAX_TRIES: u32 = 8;
pub const QUEUE_SLEEP_SLICE_MS: i64 = 1_000;
/// Most epochs one request names (the API's `KEY_REQUEST_EPOCHS_MAX`).
pub const REQUEST_EPOCHS_MAX: usize = 100;
/// First re-ask of an unchanged history gap, doubling, never beyond the max (desktop `GAP_REASK_*`).
pub const GAP_REASK_BASE_MS: i64 = 5 * 60_000;
pub const GAP_REASK_MAX_MS: i64 = 2 * 60 * 60_000;
/// Epochs older than this are not asked for (holders prune at the same horizon).
pub const EPOCH_PRUNE_HORIZON_MS: i64 = 30 * 24 * 60 * 60_000;
/// A holder keeps the newest this-many epochs whatever their age (`electron/channel-keys.ts RETAIN_NEWEST_COUNT`).
pub const HOLDER_RETAIN_NEWEST_COUNT: u32 = 50;
/// The 75 s retry of channels still waiting on a first key (desktop's interval in Dashboard).
pub const RETRY_TICK_MS: u64 = 75_000;
/// A server's whole sweep is not re-run more often than this unless forced (bounds GET channels + key-epochs).
pub const SERVER_SWEEP_MIN_GAP_MS: i64 = 15_000;
/// Repair-claims one sweep posts at most (the first run of a long-time member can have one per held epoch).
pub const CLAIMS_PER_SWEEP: usize = 20;

// ── who may hold a key ───────────────────────────────────────────────────────────────────

/// May this member hold the channel's Sender Key? Mirrors the API's `requiredKeyPermissionsForKind`: VIEW_CHANNEL for
/// text, VIEW_CHANNEL | CONNECT for a Calls channel. A permission string that does not parse -> true (the server stays the
/// authority; an unknown must not strand a channel).
pub fn may_hold_channel_key(kind: &str, my_permissions: &str) -> bool {
    use crate::server_admin::bits;
    let Ok(have) = my_permissions.trim().parse::<u64>() else { return true };
    let need = if crate::key_serve::is_calls_kind(kind) { bits::VIEW_CHANNEL | bits::CONNECT } else { bits::VIEW_CHANNEL };
    have & need == need
}

// ── epoch lists ──────────────────────────────────────────────────────────────────────────

/// The epochs a device holding `held_newest` must ask for to reach `latest`: held_newest+1 ..= latest, newest-first-capped
/// at `REQUEST_EPOCHS_MAX` (the newest are the ones sending and reading depend on).
pub fn askable_epoch_range(held_newest: u32, latest: u32) -> Vec<u32> {
    let lo = (held_newest + 1).max(latest.saturating_sub(REQUEST_EPOCHS_MAX as u32 - 1)).max(1);
    (lo..=latest).collect()
}

/// A precise epoch list for a request body: positive, deduped, ascending, at most `REQUEST_EPOCHS_MAX` (the newest kept).
/// Empty -> `None` (= "everything").
pub fn request_epoch_list(epochs: &[u32]) -> Option<Vec<u32>> {
    let mut v: Vec<u32> = epochs.iter().copied().filter(|e| *e >= 1).collect();
    v.sort_unstable();
    v.dedup();
    if v.is_empty() { return None; }
    let n = v.len();
    Some(v.split_off(n.saturating_sub(REQUEST_EPOCHS_MAX)))
}

/// Two asks for one channel: absent ("everything") absorbs a list; lists union.
pub fn merge_ask_epochs(a: &Option<Vec<u32>>, b: &Option<Vec<u32>>) -> Option<Vec<u32>> {
    match (a, b) {
        (Some(x), Some(y)) => { let all: Vec<u32> = x.iter().chain(y.iter()).copied().collect(); request_epoch_list(&all) }
        _ => None,
    }
}

// ── the ledger ───────────────────────────────────────────────────────────────────────────

/// What this device last asked for, per channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LedgerEntry { pub target_epoch: u32, pub at: i64, pub count: u32 }

#[derive(Default)]
pub struct Ledger { by_channel: HashMap<String, LedgerEntry> }
impl Ledger {
    pub fn get(&self, c: &str) -> Option<LedgerEntry> { self.by_channel.get(c).copied() }
    /// A request for `target` reached the API.
    pub fn note_sent(&mut self, c: &str, target: u32, now: i64) {
        let prev = self.by_channel.get(c).copied();
        let count = prev.filter(|p| p.target_epoch >= target).map_or(1, |p| p.count + 1);
        self.by_channel.insert(c.to_owned(), LedgerEntry { target_epoch: target.max(prev.map_or(0, |p| p.target_epoch)), at: now, count });
    }
    pub fn delete(&mut self, c: &str) { self.by_channel.remove(c); }
    pub fn clear(&mut self) { self.by_channel.clear(); }
    pub fn len(&self) -> usize { self.by_channel.len() }
}

// ── gap back-off (desktop `decideGapReask`) ──────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GapAsk { pub epochs: Vec<u32>, pub asked_at: i64, pub count: u32 }

pub fn gap_reask_delay_ms(count: u32) -> i64 { GAP_REASK_MAX_MS.min(GAP_REASK_BASE_MS.saturating_mul(1i64 << (count.max(1) - 1).min(20))) }

/// Whether the repair sweep should file a request for a channel's history gap, and what to remember. Pure: the caller always
/// stores `next` (`None` = healed, forget). When `ask` is false `next` keeps the old clock (a smaller gap is not asked sooner).
pub fn decide_gap_reask(missing: &[u32], prev: Option<&GapAsk>, now: i64) -> (bool, Option<GapAsk>) {
    if missing.is_empty() { return (false, None); }
    let mut epochs = missing.to_vec();
    epochs.sort_unstable();
    epochs.dedup();
    let fresh = GapAsk { epochs: epochs.clone(), asked_at: now, count: 1 };
    let Some(prev) = prev else { return (true, Some(fresh)) };
    let known: HashSet<u32> = prev.epochs.iter().copied().collect();
    if epochs.iter().any(|e| !known.contains(e)) { return (true, Some(fresh)); } // grew: a new gap
    let count = if epochs.len() < prev.epochs.len() { 1 } else { prev.count };
    if now - prev.asked_at < gap_reask_delay_ms(count) { return (false, Some(GapAsk { epochs, asked_at: prev.asked_at, count })); }
    (true, Some(GapAsk { epochs, asked_at: now, count: count + 1 }))
}

// ── the repair sweep's pure parts ────────────────────────────────────────────────────────

/// One epoch the server registered for a channel (`GET /servers/:sid/key-epochs`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerEpoch { pub epoch: u32, pub fingerprint_b64: Option<String>, pub created_at_ms: Option<i64> }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepairAction { Keep, Claim, DiscardAndRequest }

/// Repair decision for ONE epoch this device holds: no server row / no fingerprint -> claim it (so a later divergence is
/// arbitrated, not silent); equal -> keep; different -> this device lost a race it never saw: discard and ask for the winner's.
pub fn resolve_epoch_divergence(local_fp: &str, server: Option<&ServerEpoch>) -> RepairAction {
    match server.and_then(|s| s.fingerprint_b64.as_deref()) { None => RepairAction::Claim, Some(f) if f == local_fp => RepairAction::Keep, Some(_) => RepairAction::DiscardAndRequest }
}

/// Is this epoch past EVERYTHING a holder keeps (older than the prune horizon, outside the newest 50, not pinned)? Then
/// no device can serve it. Unknown age is never "past": ask as before.
pub fn epoch_past_holder_bound(epoch: u32, latest: u32, created_at_ms: Option<i64>, pinned: bool, now: i64) -> bool {
    if pinned { return false; }
    let Some(c) = created_at_ms else { return false };
    if now - c < EPOCH_PRUNE_HORIZON_MS { return false; }
    epoch <= latest.saturating_sub(HOLDER_RETAIN_NEWEST_COUNT)
}

/// Server-registered epochs (inside the 30-day prune horizon) this device does not hold, and whether the newest is one.
pub fn compute_missing_epochs(server: &[ServerEpoch], held: &[u32], now: i64) -> (Vec<u32>, bool) {
    let held: HashSet<u32> = held.iter().copied().collect();
    let latest = server.iter().map(|e| e.epoch).max().unwrap_or(0);
    let missing: Vec<u32> = server.iter().filter(|e| e.created_at_ms.is_none_or(|c| now - c < EPOCH_PRUNE_HORIZON_MS)).map(|e| e.epoch).filter(|e| !held.contains(e)).collect();
    let missing_latest = latest > 0 && missing.contains(&latest);
    (missing, missing_latest)
}

/// Parse `GET …/key-epochs`: `[{channel_id, epochs:[{epoch, fingerprint_b64, created_at}]}]`.
pub fn parse_key_epochs(v: &Value) -> HashMap<String, Vec<ServerEpoch>> {
    let mut out = HashMap::new();
    for c in v.as_array().into_iter().flatten() {
        let Some(id) = c.get("channel_id").and_then(Value::as_str) else { continue };
        let list = c.get("epochs").and_then(Value::as_array).into_iter().flatten().filter_map(|e| Some(ServerEpoch {
            epoch: e.get("epoch")?.as_u64().filter(|n| (1..=u32::MAX as u64).contains(n))? as u32,
            fingerprint_b64: e.get("fingerprint_b64").and_then(Value::as_str).map(str::to_owned),
            created_at_ms: e.get("created_at").and_then(Value::as_str).and_then(parse_iso_ms),
        })).collect();
        out.insert(id.to_owned(), list);
    }
    out
}

fn parse_iso_ms(s: &str) -> Option<i64> { cl_crypto::time::parse_iso_ms(s) }

/// The channel's newest epoch to add to a row-driven ask: the server's listed latest, when this device does not hold it.
pub fn row_ask_latest(listed: Option<u32>, held: &[u32]) -> Option<u32> {
    listed.filter(|l| *l > 0 && !held.contains(l))
}

// ── the planner ──────────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug)]
pub struct PrefetchChannel { pub channel_id: String, pub kind: String, pub latest_epoch: Option<u32>, pub my_permissions: String }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AskReason { New, NewerEpoch, Reask, StaleBackoff }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkipReason { NoHoldPermission, UnknownEpoch, Queued, RecentlyAsked, Backoff }

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlannedAsk {
    pub channel_id: String,
    pub target_epoch: u32,
    pub keyless: bool,
    pub reason: AskReason,
    /// `None` = every epoch (a keyless channel, history included); a stale channel names exactly the epochs above its newest.
    pub epochs: Option<Vec<u32>>,
}

#[derive(Debug, Default)]
pub struct PrefetchPlan {
    /// In send order: keyless channels first.
    pub asks: Vec<PlannedAsk>,
    /// Channels whose newest epoch is held (forget their ledger entry).
    pub satisfied: Vec<String>,
    /// Keyed-kind channels at epoch 0 this device holds nothing for (the mint path owns them; nothing to ask).
    pub unminted: Vec<String>,
    pub skipped: Vec<(String, SkipReason)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// connect / reconnect / permission or channel-list change / join / open: an unchanged ask repeats after the 60 s dedup.
    Event,
    /// the periodic safety net: a channel holding an OLDER epoch is re-asked only on the exponential back-off.
    Tick,
}

pub struct PlanArgs<'a> {
    pub channels: &'a [PrefetchChannel],
    /// channel -> highest epoch held (None = none).
    pub held: &'a dyn Fn(&str) -> Option<u32>,
    pub ledger: &'a Ledger,
    /// When a request was last POSTed for the channel, by ANY path.
    pub last_asked_at: &'a dyn Fn(&str) -> Option<i64>,
    pub is_queued: &'a dyn Fn(&str) -> bool,
    pub now: i64,
    pub mode: Mode,
}

pub fn plan_key_prefetch(a: &PlanArgs) -> PrefetchPlan {
    let mut plan = PrefetchPlan::default();
    let (mut keyless, mut stale): (Vec<PlannedAsk>, Vec<PlannedAsk>) = (vec![], vec![]);
    for c in a.channels {
        if !crate::key_serve::carries_sender_keys(&c.kind) { continue; }
        let cid = &c.channel_id;
        if !may_hold_channel_key(&c.kind, &c.my_permissions) { plan.skipped.push((cid.clone(), SkipReason::NoHoldPermission)); continue; }
        let Some(latest) = c.latest_epoch else { plan.skipped.push((cid.clone(), SkipReason::UnknownEpoch)); continue };
        let mine = (a.held)(cid);
        if latest == 0 { if mine.is_none() { plan.unminted.push(cid.clone()); } continue; }
        if mine.is_some_and(|m| m >= latest) { plan.satisfied.push(cid.clone()); continue; }
        if (a.is_queued)(cid) { plan.skipped.push((cid.clone(), SkipReason::Queued)); continue; }
        let is_keyless = mine.is_none();
        let entry = a.ledger.get(cid);
        let last = (a.last_asked_at)(cid).unwrap_or(0).max(entry.map_or(0, |e| e.at));
        let now = a.now;
        let reason = match entry {
            None => if now - last >= REASK_DEDUP_MS { Some(AskReason::New) } else { plan.skipped.push((cid.clone(), SkipReason::RecentlyAsked)); None },
            Some(e) if e.target_epoch < latest => if now - last >= NEWER_EPOCH_MIN_GAP_MS { Some(AskReason::NewerEpoch) } else { plan.skipped.push((cid.clone(), SkipReason::RecentlyAsked)); None },
            Some(_) if now - last < REASK_DEDUP_MS => { plan.skipped.push((cid.clone(), SkipReason::RecentlyAsked)); None }
            Some(e) if a.mode == Mode::Tick && !is_keyless => if now - e.at >= gap_reask_delay_ms(e.count) { Some(AskReason::StaleBackoff) } else { plan.skipped.push((cid.clone(), SkipReason::Backoff)); None },
            Some(_) => Some(AskReason::Reask),
        };
        if let Some(reason) = reason {
            let ask = PlannedAsk { channel_id: cid.clone(), target_epoch: latest, keyless: is_keyless, reason, epochs: if is_keyless { None } else { Some(askable_epoch_range(mine.unwrap_or(0), latest)) } };
            if is_keyless { keyless.push(ask) } else { stale.push(ask) }
        }
    }
    keyless.extend(stale);
    plan.asks = keyless;
    plan
}

// ── the limiter ──────────────────────────────────────────────────────────────────────────

/// Account-wide pacing for key-request POSTs. EVERY path that sends one records here, so the window reflects what the API's
/// bucket has really been charged.
#[derive(Default)]
pub struct Limiter { stamps: Vec<i64>, blocked_until: i64, failures: u32 }
impl Limiter {
    fn prune(&mut self, now: i64) { self.stamps.retain(|t| *t > now - ASK_WINDOW_MS); }
    /// A request POST is starting.
    pub fn record(&mut self, now: i64) { self.prune(now); self.stamps.push(now); }
    /// The API answered 429 (optionally with its Retry-After): 5 s, 10 s, ... up to 60 s.
    pub fn on_throttled(&mut self, now: i64, retry_after_ms: Option<i64>) -> i64 {
        self.failures += 1;
        let exp = (5_000i64 << (self.failures - 1).min(10)).min(60_000);
        let wait = exp.max(retry_after_ms.unwrap_or(0).min(60_000));
        self.blocked_until = self.blocked_until.max(now + wait);
        wait
    }
    pub fn on_accepted(&mut self) { self.failures = 0; }
    pub fn blocked_for_ms(&self, now: i64) -> i64 { (self.blocked_until - now).max(0) }
    pub fn in_window(&mut self, now: i64) -> usize { self.prune(now); self.stamps.len() }
    /// How long until a request of this class may start (0 = now). `urgent` may use the bucket up to the hard ceiling.
    pub fn wait_ms(&mut self, urgent: bool, now: i64, min_gap: i64) -> i64 {
        let blocked = self.blocked_for_ms(now);
        if blocked > 0 { return blocked; }
        self.prune(now);
        let mut wait = 0;
        if let Some(last) = self.stamps.last() { if now - last < min_gap { wait = min_gap - (now - last); } }
        let ceiling = if urgent { ASK_HARD_CEILING } else { ASK_SOFT_CEILING };
        if self.stamps.len() >= ceiling {
            let frees = self.stamps[self.stamps.len() - ceiling] + ASK_WINDOW_MS - now;
            wait = wait.max(frees);
        }
        wait.max(0)
    }
}

// ── the queue ────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Priority { Forced, Keyless, Stale, Gap }

#[derive(Clone, Debug)]
pub struct QueuedAsk {
    pub server_id: String,
    pub channel_id: String,
    pub priority: Priority,
    /// The newest epoch to be held for the ask to be moot.
    pub target_epoch: Option<u32>,
    /// `None` = every epoch.
    pub epochs: Option<Vec<u32>>,
    seq: u64,
    tries: u32,
}
impl QueuedAsk {
    pub fn new(server_id: &str, channel_id: &str, priority: Priority, target_epoch: Option<u32>, epochs: Option<Vec<u32>>) -> Self {
        QueuedAsk { server_id: server_id.to_owned(), channel_id: channel_id.to_owned(), priority, target_epoch, epochs, seq: 0, tries: 0 }
    }
}

#[derive(Default)]
pub struct Queue { items: HashMap<String, QueuedAsk>, seq: u64, gen: u64 }
impl Queue {
    pub fn len(&self) -> usize { self.items.len() }
    pub fn has(&self, c: &str) -> bool { self.items.contains_key(c) }
    /// One entry per channel: a second ask merges (best priority, newest target, union of the epochs; "every epoch" absorbs).
    pub fn enqueue(&mut self, mut ask: QueuedAsk) -> bool {
        if let Some(ex) = self.items.get_mut(&ask.channel_id) {
            ex.priority = ex.priority.min(ask.priority);
            ex.target_epoch = ex.target_epoch.max(ask.target_epoch).filter(|n| *n > 0);
            ex.epochs = merge_ask_epochs(&ex.epochs, &ask.epochs);
            return false;
        }
        ask.seq = self.seq; self.seq += 1;
        self.items.insert(ask.channel_id.clone(), ask);
        true
    }
    /// Sign-out / account switch.
    pub fn clear(&mut self) { self.items.clear(); self.gen += 1; }
    fn best(&self) -> Option<&QueuedAsk> { self.items.values().min_by_key(|e| (e.priority, e.seq)) }
    /// Put an ask back after a throttle: counts a try; dropped after `QUEUE_MAX_TRIES`.
    fn put_back(&mut self, mut e: QueuedAsk) {
        e.tries += 1;
        if e.tries >= QUEUE_MAX_TRIES { return; }
        match self.items.get_mut(&e.channel_id) { Some(again) => again.tries = again.tries.max(e.tries), None => { self.items.insert(e.channel_id.clone(), e); } }
    }
}

/// The last look at a queued ask before it is sent: is it still wanted, and exactly which epochs should it name?
///  - A PRECISE ask is judged on what it names: whatever of it is still missing is sent.
///  - An "everything" ask is moot if another path asked within `DUP_GUARD_MS` (forced exempt).
///  - An "everything" ask whose newest epoch ARRIVED while it waited becomes the ask for the known history gap (still missing).
pub fn refine_queued_ask(ask: &QueuedAsk, held: &[u32], known_gap: &[u32], last_asked_at: Option<i64>, now: i64) -> (bool, Option<Vec<u32>>) {
    let held_set: HashSet<u32> = held.iter().copied().collect();
    if let Some(eps) = &ask.epochs {
        let left: Vec<u32> = eps.iter().copied().filter(|e| !held_set.contains(e)).collect();
        return match request_epoch_list(&left) { Some(l) => (true, Some(l)), None => (false, None) };
    }
    if ask.priority != Priority::Forced && last_asked_at.is_some_and(|t| now - t < DUP_GUARD_MS) { return (false, None); }
    let newest = held.iter().copied().max();
    if let (Some(t), Some(n)) = (ask.target_epoch, newest) {
        if n >= t {
            let gap: Vec<u32> = known_gap.iter().copied().filter(|e| !held_set.contains(e)).collect();
            return match request_epoch_list(&gap) { Some(g) => (true, Some(g)), None => (false, None) };
        }
    }
    (true, None)
}

/// Everything the prefetch remembers for one engine (kept inside `key_pacing::Pacing`).
#[derive(Default)]
pub struct State {
    pub ledger: Ledger,
    pub limiter: Limiter,
    pub queue: Queue,
    pub gaps: HashMap<String, GapAsk>,
    worker: bool,
    last_sweep: HashMap<String, i64>,
    /// Requests POSTed through the prefetch worker (tests / diagnostics): (batch posts, single posts).
    pub posts: (u32, u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome { Sent, Throttled, Failed, Skipped }

// ── engine glue ──────────────────────────────────────────────────────────────────────────

impl Engine {
    fn with_prefetch<R>(&self, f: impl FnOnce(&mut State) -> R) -> R {
        let p = self.pacing();
        let mut g = p.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut g.prefetch)
    }

    /// A POST of a key request is starting on a path that does not go through the queue (opening a channel, the re-ask
    /// schedule, a failed install's re-ask): the shared window must see it.
    pub(crate) fn prefetch_note_post(&self) { self.with_prefetch(|s| s.limiter.record(now_ms())); }
    /// The API answered a key-request POST with this error: a 429 pauses the account's queue.
    pub(crate) fn prefetch_note_error(&self, e: &cl_net::NetError) {
        self.cooldown_note_error(e);
        if matches!(e, cl_net::NetError::Api { status: 429, .. }) { self.with_prefetch(|s| s.limiter.on_throttled(now_ms(), crate::key_pacing::retry_after_of(e))); }
    }
    pub(crate) fn prefetch_note_accepted(&self) { self.cooldown_note_ok(); self.with_prefetch(|s| s.limiter.on_accepted()); }

    /// Sign-out / account switch: nothing queued, remembered or backed off carries into the next session.
    pub(crate) fn prefetch_reset(&self) {
        self.with_prefetch(|s| { s.queue.clear(); s.ledger.clear(); s.gaps.clear(); s.last_sweep.clear(); s.limiter = Limiter::default(); });
        self.first_key_ask.lock().unwrap().clear();
        { let p = self.pacing(); let mut g = p.lock().unwrap_or_else(|e| e.into_inner()); g.cooldown.clear_all(); g.lookups.clear(); }
    }

    #[cfg(test)]
    #[allow(dead_code)]
    pub(crate) fn prefetch_state<R>(&self, f: impl FnOnce(&mut State) -> R) -> R { self.with_prefetch(f) }

    /// The foreground sweep over EVERY joined server (desktop's connect-time effect + the 5-minute tick). Servers run one
    /// after another (the pull + channel list of each is its own pair of round trips; the asks they plan are queued and
    /// sent by the one worker, paced).
    pub async fn prefetch_all_servers(&self, tick: bool) {
        if !self.is_signed_in() { return; }
        for sv in self.servers().unwrap_or_default() {
            if !self.is_signed_in() { return; }
            let _ = self.prefetch_server_keys(&sv.server_id, if tick { Mode::Tick } else { Mode::Event }, false).await;
        }
    }

    /// Opening a server (the UI's layout read) and joining one: the foreground sweep of that server. Not from the lean
    /// background open / push wake pass (those never call it); coalesced to once per 15 s per server.
    pub fn server_opened_for_keys(&self, server_id: &str) {
        if !self.is_signed_in() || self.lean_open() { return; }
        let Some(h) = self.own_rt() else { return };
        let _g = h.enter();
        let (e, sid) = (self.arc(), server_id.to_owned());
        tokio::spawn(async move { let _ = e.prefetch_server_keys(&sid, Mode::Event, false).await; });
    }

    /// Desktop `requestMissingChannelKeys` for one server: pull the envelopes waiting for this device, read the
    /// VIEW-filtered channel list with each channel's newest epoch, plan + queue the asks for every channel short of its
    /// newest epoch, then the repair sweep (history gaps by exact epoch, diverged epochs). Returns how many asks it queued.
    pub async fn prefetch_server_keys(&self, server_id: &str, mode: Mode, force: bool) -> crate::Result<usize> {
        let now = now_ms();
        let go = self.with_prefetch(|s| {
            if !force && s.last_sweep.get(server_id).is_some_and(|t| now - *t < SERVER_SWEEP_MIN_GAP_MS) { return false; }
            s.last_sweep.insert(server_id.to_owned(), now);
            true
        });
        if !go { return Ok(0); }
        // The list does not depend on the pull: both go out together.
        let path = format!("/servers/{server_id}/channels");
        let (_, list) = tokio::join!(self.pull_channel_keys(server_id), self.api.request::<Value>(Method::GET, &path, None::<&()>, true));
        let list = list?;
        let channels: Vec<PrefetchChannel> = list.as_array().into_iter().flatten().filter_map(|c| Some(PrefetchChannel {
            channel_id: c.get("channel_id")?.as_str()?.to_owned(),
            kind: c.get("kind").and_then(Value::as_str).unwrap_or("text").to_owned(),
            latest_epoch: c.get("latest_epoch").and_then(Value::as_u64).map(|n| n.min(u32::MAX as u64) as u32),
            my_permissions: c.get("my_permissions").and_then(Value::as_str).unwrap_or("0").to_owned(),
        })).collect();
        Ok(self.prefetch_channels(server_id, &channels, mode).await)
    }

    /// The plan + queue + repair half of `prefetch_server_keys`, for a caller that already has the server's channel list
    /// (a layout read). Returns how many asks it queued.
    pub(crate) async fn prefetch_channels(&self, server_id: &str, channels: &[PrefetchChannel], mode: Mode) -> usize {
        let held_map: HashMap<String, Option<u32>> = channels.iter().filter(|c| crate::key_serve::carries_sender_keys(&c.kind)).map(|c| (c.channel_id.clone(), self.keyring(&c.channel_id).latest_epoch(&c.channel_id))).collect();
        let now = now_ms();
        let queued = {
            let p = self.pacing();
            let mut g = p.lock().unwrap_or_else(|e| e.into_inner());
            let last = |c: &str| g.asks_last_ask(c);
            let held = |c: &str| held_map.get(c).copied().flatten();
            let plan = {
                let pf = &g.prefetch;
                plan_key_prefetch(&PlanArgs { channels, held: &held, ledger: &pf.ledger, last_asked_at: &last, is_queued: &|c| pf.queue.has(c), now, mode })
            };
            let n = plan.asks.len();
            for c in &plan.satisfied { g.prefetch.ledger.delete(c); }
            for a in plan.asks {
                let prio = if a.keyless { Priority::Keyless } else { Priority::Stale };
                g.prefetch.queue.enqueue(QueuedAsk::new(server_id, &a.channel_id, prio, Some(a.target_epoch), a.epochs));
            }
            n
        };
        if queued > 0 { self.kick_ask_worker(); }
        // Desktop self-heal for the OPEN never-minted channel (a channel nobody holds a key of cannot be asked for): mint it,
        // jittered 500-3500 ms. Other channels heal when opened (sync_channel_page).
        if let Some(cid) = crate::key_fallback::active_unminted_channel(channels, crate::key_wait_pane::active_channel().as_deref(), &|c| held_map.get(c).copied().flatten().is_some()) {
            self.spawn_jittered_bootstrap(server_id, &cid);
        }
        // Pinned messages stay readable: the pinned epochs are fetched on open and hourly (key_lifecycle.rs; it asks for any it lacks), and
        // the repair sweep below needs them to tell an unobtainable epoch from a wanted one.
        let _ = self.refresh_protected_epochs(server_id, false).await;
        // The repair sweep must never fail the sweep above (desktop: "non-fatal").
        let _ = self.repair_epochs(server_id, channels).await;
        queued
    }

    /// Desktop's "split-brain repair + full-epoch-set backfill sweep" for one server.
    async fn repair_epochs(&self, server_id: &str, channels: &[PrefetchChannel]) -> crate::Result<()> {
        let v: Value = self.api.request(Method::GET, &format!("/servers/{server_id}/key-epochs"), None::<&()>, true).await?;
        let by_channel = parse_key_epochs(&v);
        let pinned = self.protected_epochs(server_id);
        let mut claims = 0usize;
        for c in channels.iter().filter(|c| crate::key_serve::carries_sender_keys(&c.kind) && may_hold_channel_key(&c.kind, &c.my_permissions)) {
            let cid = &c.channel_id;
            let server_list = by_channel.get(cid).cloned().unwrap_or_default();
            let kr = self.keyring(cid);
            let mut held = kr.epochs(cid);
            if held.is_empty() && server_list.is_empty() { continue; }
            let fps = kr.fingerprints(cid);
            drop(kr);
            let by_epoch: HashMap<u32, &ServerEpoch> = server_list.iter().map(|e| (e.epoch, e)).collect();
            let now = now_ms();
            for epoch in held.clone() {
                let Some(fp) = fps.get(&epoch) else { continue };
                match resolve_epoch_divergence(fp, by_epoch.get(&epoch).copied()) {
                    RepairAction::Keep => {}
                    RepairAction::Claim => {
                        if claims >= CLAIMS_PER_SWEEP { continue; }
                        claims += 1;
                        let body = json!({ "epoch": epoch, "fingerprint_b64": fp, "rotation_reason": "backfill" });
                        let _ = self.api.request::<Value>(Method::POST, &format!("/channels/{cid}/epoch"), Some(&body), true).await; // next sweep retries
                    }
                    RepairAction::DiscardAndRequest => {
                        self.emit(crate::engine::EngineEvent::Diagnostic(format!("key repair {cid}#{epoch}: discarding a diverged epoch")));
                        let _ = self.update_keyring(cid, |kr| kr.discard(cid, epoch));
                        held.retain(|e| *e != epoch);
                    }
                }
            }
            let (missing, missing_latest) = compute_missing_epochs(&server_list, &held, now);
            // An epoch past everything a holder keeps can never be supplied: no ask, no wait.
            let latest = server_list.iter().map(|e| e.epoch).max().unwrap_or(0);
            let missing: Vec<u32> = missing.into_iter().filter(|e| !by_epoch.get(e).is_some_and(|s| epoch_past_holder_bound(*e, latest, s.created_at_ms, pinned.get(cid).is_some_and(|p| p.contains(e)), now))).collect();
            let queued = self.with_prefetch(|s| {
                let (ask, next) = decide_gap_reask(&missing, s.gaps.get(cid), now);
                match next { Some(n) => { s.gaps.insert(cid.clone(), n); } None => { s.gaps.remove(cid); } }
                if ask {
                    // No target epoch: the newest may be held already (it is the intermediate ones that are missing), which must
                    // not read as "moot". The ask names the gap: holders send only those epochs.
                    s.queue.enqueue(QueuedAsk::new(server_id, cid, Priority::Gap, None, request_epoch_list(&missing)));
                }
                ask
            });
            if missing_latest && held.is_empty() { crate::key_wait_pane::note_newest_key_pending(cid, true); }
            if queued { self.kick_ask_worker(); }
        }
        Ok(())
    }

    /// Epochs a channel's own rows are waiting on (desktop `askForRowEpochs`): an epoch NEWER than the newest held is asked at
    /// once (it is what sending and the live feed need; the 60 s dedup applies); older ones are a history gap and share the
    /// repair sweep's back-off (5 min doubling to 2 h), so an epoch nobody holds any more is not re-asked on every open.
    pub(crate) async fn ask_for_row_epochs(&self, server_id: &str, channel_id: &str, epochs: &[u32]) {
        let held = self.held_epochs(channel_id);
        let Some(missing) = request_epoch_list(&epochs.iter().copied().filter(|e| !held.contains(e)).collect::<Vec<_>>()) else { return };
        let newest = held.iter().copied().max().unwrap_or(0);
        if missing.iter().any(|e| *e > newest) {
            // signin-keys: the rows on a page are often far older than the channel's current key (owner, prod 2026-11-29: a fresh
            // sign-in asked for #10 because the newest rows were sealed under it, got #10, and stayed "server latest #66, held #10": the
            // 60 s dedup kept the sweep from asking for #66 and the channel was no longer keyless, so nothing fast asked again). The ask
            // that goes out anyway names the channel's newest epoch too (sending and the live feed need it; holders send newest first).
            let listed = row_ask_latest(self.server_layout(server_id).and_then(|l| l.channels.into_iter().find(|c| c.channel_id == channel_id)).map(|c| c.latest_epoch), &held);
            let with_latest = match listed { Some(l) => request_epoch_list(&missing.iter().copied().chain([l]).collect::<Vec<_>>()).unwrap_or(missing), None => missing };
            let _ = self.request_channel_keys(server_id, channel_id, &with_latest).await;
            return;
        }
        let now = now_ms();
        let queued = self.with_prefetch(|s| {
            let (ask, next) = decide_gap_reask(&missing, s.gaps.get(channel_id), now);
            match next { Some(n) => { s.gaps.insert(channel_id.to_owned(), n); } None => { s.gaps.remove(channel_id); } }
            if ask { s.queue.enqueue(QueuedAsk::new(server_id, channel_id, Priority::Gap, None, Some(missing.clone()))); }
            ask
        });
        if queued { self.kick_ask_worker(); }
    }

    #[cfg(test)]
    pub(crate) fn kick_ask_worker_for_tests(&self) { self.kick_ask_worker(); }

    fn kick_ask_worker(&self) {
        let start = self.with_prefetch(|s| if s.worker { false } else { s.worker = true; true });
        if !start { return; }
        let Some(h) = self.own_rt() else { self.with_prefetch(|s| s.worker = false); return };
        let _g = h.enter();
        let me = self.me.clone();
        tokio::spawn(async move {
            // The worker holds only a weak engine between iterations.
            loop {
                let Some(e) = me.upgrade() else { break };
                if !e.ask_worker_step().await { break; }
            }
        });
    }

    /// One iteration of the queue worker. False = the queue drained (the worker flag is cleared under the same lock, so an
    /// enqueue that races the exit starts a new worker).
    async fn ask_worker_step(&self) -> bool {
        enum Pick { Idle, Wait(i64), Send(Vec<QueuedAsk>, bool, u64) }
        let batch_ok = self.pacing().lock().unwrap_or_else(|e| e.into_inner()).request_batch_supported();
        // phone-battery-keys: what ANY key / count pass was just told ("not now", or no link) holds the queued asks off too (a person's
        // "Ask again" is `Forced` and goes anyway): after one failed batch the next server's batch used to go out a few ms later.
        let cool = self.cooldown_remaining_ms();
        let pick = self.with_prefetch(|s| {
            let Some(item) = s.queue.best().cloned() else { s.worker = false; return Pick::Idle };
            let now = now_ms();
            let wait = s.limiter.wait_ms(item.priority == Priority::Forced, now, if batch_ok { BATCH_MIN_GAP_MS } else { ASK_MIN_GAP_MS });
            let wait = if item.priority == Priority::Forced { wait } else { wait.max(cool) };
            if wait > 0 { return Pick::Wait(wait); }
            s.queue.items.remove(&item.channel_id);
            let mut batch = vec![item.clone()];
            if batch_ok {
                let mut rest: Vec<QueuedAsk> = s.queue.items.values().filter(|e| e.server_id == item.server_id).cloned().collect();
                rest.sort_by_key(|e| (e.priority, e.seq));
                for e in rest.into_iter().take(KEY_REQUEST_BATCH_MAX - 1) { s.queue.items.remove(&e.channel_id); batch.push(e); }
            }
            Pick::Send(batch, batch_ok, s.queue.gen)
        });
        match pick {
            Pick::Idle => false,
            Pick::Wait(ms) => { tokio::time::sleep(std::time::Duration::from_millis(ms.min(QUEUE_SLEEP_SLICE_MS).max(1) as u64)).await; true }
            Pick::Send(batch, batch_ok, gen) => {
                // The last look: still wanted (the server still joined, the key not arrived meanwhile), naming what is still missing.
                let joined: HashSet<String> = self.servers().unwrap_or_default().into_iter().map(|s| s.server_id).collect();
                let now = now_ms();
                let mut live: Vec<QueuedAsk> = Vec::new();
                for mut a in batch {
                    if !joined.contains(&a.server_id) { continue; }
                    let held = self.held_epochs(&a.channel_id);
                    let gap = self.with_prefetch(|s| s.gaps.get(&a.channel_id).map(|g| g.epochs.clone()).unwrap_or_default());
                    let last = self.pacing().lock().unwrap_or_else(|e| e.into_inner()).asks_last_ask(&a.channel_id);
                    let (send, epochs) = refine_queued_ask(&a, &held, &gap, last, now);
                    if !send { continue; }
                    if epochs.is_some() { a.epochs = epochs; }
                    live.push(a);
                }
                if live.is_empty() { return true; }
                if batch_ok && live.len() > 1 {
                    match self.send_many(&live[0].server_id.clone(), &live).await {
                        None => { self.pacing().lock().unwrap_or_else(|e| e.into_inner()).set_request_batch_unsupported(); self.with_prefetch(|s| for a in live { s.queue.items.entry(a.channel_id.clone()).or_insert(a); }); }
                        Some(outs) => self.with_prefetch(|s| { if s.queue.gen == gen { for (a, o) in live.into_iter().zip(outs) { if o == Outcome::Throttled { s.queue.put_back(a); } } } }),
                    }
                } else {
                    for a in live {
                        let o = self.send_one(&a).await;
                        self.with_prefetch(|s| if o == Outcome::Throttled && s.queue.gen == gen { s.queue.put_back(a); });
                    }
                }
                true
            }
        }
    }
}

// ── timers and locks ─────────────────────────────────────────────────────────────────────

fn pull_locks() -> &'static std::sync::Mutex<HashMap<(usize, String), std::sync::Arc<tokio::sync::Mutex<()>>>> {
    static M: std::sync::OnceLock<std::sync::Mutex<HashMap<(usize, String), std::sync::Arc<tokio::sync::Mutex<()>>>>> = std::sync::OnceLock::new();
    M.get_or_init(Default::default)
}

impl Engine {
    pub(crate) fn pull_lock(&self, server_id: &str) -> std::sync::Arc<tokio::sync::Mutex<()>> {
        pull_locks().lock().unwrap_or_else(|e| e.into_inner()).entry((self as *const Engine as usize, server_id.to_owned())).or_default().clone()
    }

    /// Servers (from the cached layouts, no network) that have a channel this device may hold a key for, that has been minted,
    /// and that this device holds NO key for: what desktop's 75 s timer calls "gated" channels.
    pub(crate) fn servers_with_keyless_channels(&self) -> Vec<String> {
        self.servers().unwrap_or_default().into_iter().map(|s| s.server_id).filter(|sid| {
            self.server_layout(sid).is_some_and(|l| l.channels.iter().any(|c| crate::key_serve::carries_sender_keys(&c.kind) && c.latest_epoch > 0
                && may_hold_channel_key(&c.kind, &c.my_permissions) && self.keyring(&c.channel_id).latest_epoch(&c.channel_id).is_none()))
        }).collect()
    }

    /// Desktop's two background clocks for the requester side: every 5 minutes the all-servers re-evaluation (a stale channel on
    /// its exponential back-off only), and every 75 s a re-request for servers that still have a keyless channel (a stale-epoch
    /// channel never drives this one: that was the 2026-10-07 storm). Foreground only (`sweep_allowed`): a missed sweep is
    /// made up by the next foreground (`catch_up_skipped_sweeps` / the foreground nudge).
    pub(crate) fn spawn_key_prefetch_timers(&self) {
        for (name, secs, tick) in [("key_prefetch", PREFETCH_TICK_MS / 1000, true), ("key_retry", RETRY_TICK_MS / 1000, false)] {
            let me = self.me.clone();
            let (_, alive) = self.timer_generation(name);
            let addr = self as *const Engine as usize;
            tokio::spawn(async move {
                let _loop = crate::key_rotation::LoopGuard::new(addr);
                while alive() {
                    tokio::time::sleep(crate::key_rotation::timer_period(addr, secs)).await;
                    if !alive() { break; }
                    let Some(e) = me.upgrade() else { break };
                    if !e.is_signed_in() || !e.sweep_allowed() { continue; }
                    if tick { e.prefetch_all_servers(true).await; continue; }
                    for sid in e.servers_with_keyless_channels() { let _ = e.prefetch_server_keys(&sid, Mode::Event, false).await; }
                    // Desktop's same timer: a gated channel unanswered for 10+ minutes is re-keyed by this device (key_fallback.rs).
                    for sv in e.servers().unwrap_or_default() { e.fallback_rotation_sweep(&sv.server_id).await; }
                }
            });
        }
    }
}

// ── sending ──────────────────────────────────────────────────────────────────────────────

struct Prepared { epochs: Option<Vec<u32>>, keyless: bool }

impl Engine {
    /// `prepareKeyAsk`: the cool-off (a channel that just gave up on installs), what is still missing of a precise ask, the
    /// "asked now" stamp, and whether this device holds no key (a fast re-ask target).
    fn prepare_ask(&self, a: &QueuedAsk) -> Option<Prepared> {
        let now = now_ms();
        if self.pacing().lock().unwrap_or_else(|e| e.into_inner()).asks.cooling_off(&a.channel_id, now) { return None; }
        let kr = self.keyring(&a.channel_id);
        let mut epochs = a.epochs.clone();
        if let Some(e) = &epochs {
            let held = kr.epochs(&a.channel_id);
            epochs = Some(request_epoch_list(&e.iter().copied().filter(|x| !held.contains(x)).collect::<Vec<_>>())?); // all of it arrived meanwhile
        }
        let keyless = kr.latest_epoch(&a.channel_id).is_none();
        self.pacing().lock().unwrap_or_else(|e| e.into_inner()).asks.stamp(&a.channel_id, now);
        self.note_first_key_ask(&a.channel_id);
        Some(Prepared { epochs, keyless })
    }

    /// `finishKeyAsk`: the API's answer (`latest` = its `latest_epoch`) or the error, applied.
    fn finish_ask(&self, server_id: &str, channel_id: &str, p: &Prepared, answer: Result<Option<u64>, &cl_net::NetError>) -> Outcome {
        match answer {
            Ok(latest) => {
                self.with_prefetch(|s| s.ledger.note_sent(channel_id, latest.map_or(1, |l| l.min(u32::MAX as u64) as u32), now_ms()));
                crate::key_wait_pane::note_key_request_acked(channel_id, now_ms());
                // Desktop `shouldMintAfterKeyRequest`: nobody ever minted a key here, so no holder exists to answer: mint.
                if latest == Some(0) { self.spawn_bootstrap_channel_key(server_id, channel_id); }
                if p.keyless && latest != Some(0) {
                    self.reask_arm(server_id, channel_id, latest.map_or(1, |l| l.min(u32::MAX as u64) as u32));
                    crate::key_wait_pane::note_newest_key_pending(channel_id, true);
                }
                Outcome::Sent
            }
            Err(e) => {
                self.emit(crate::engine::EngineEvent::Diagnostic(format!("key request failed: {}", e.status().map_or_else(|| "no answer".to_string(), |s| s.to_string()))));
                if matches!(e, cl_net::NetError::Api { status: 429, .. }) {
                    // Refused, so NOT asked: forget the stamp (it would suppress the retry for 60 s); the queue puts it back.
                    self.pacing().lock().unwrap_or_else(|x| x.into_inner()).asks.unstamp(channel_id);
                    return Outcome::Throttled;
                }
                self.asks().note_failed_ask(channel_id, now_ms(), crate::key_pacing::retry_after_of(e));
                // A history ask that did not get through was not asked: forget the gap's back-off so the next sweep asks again.
                if p.epochs.is_some() { self.with_prefetch(|s| { s.gaps.remove(channel_id); }); }
                if p.keyless && crate::key_pacing::retryable(e) { self.reask_arm(server_id, channel_id, 1); }
                Outcome::Failed
            }
        }
    }

    async fn send_one(&self, a: &QueuedAsk) -> Outcome {
        let Some(p) = self.prepare_ask(a) else { return Outcome::Skipped };
        let body = match &p.epochs { Some(e) => json!({ "epochs": e }), None => json!({}) };
        self.with_prefetch(|s| { s.limiter.record(now_ms()); s.posts.1 += 1; });
        match self.api.request::<Value>(Method::POST, &format!("/servers/{}/channels/{}/key-request", a.server_id, a.channel_id), Some(&body), true).await {
            Ok(v) => { self.prefetch_note_accepted(); self.finish_ask(&a.server_id, &a.channel_id, &p, Ok(v.get("latest_epoch").and_then(Value::as_u64))) }
            Err(e) => { self.prefetch_note_error(&e); self.finish_ask(&a.server_id, &a.channel_id, &p, Err(&e)) }
        }
    }

    /// `fileKeyRequests`: several channels of ONE server in one `POST /servers/:sid/key-requests`. `None` = the API has no
    /// such route (404/405): nothing was filed, and the queue sends one per call from now on.
    async fn send_many(&self, server_id: &str, asks: &[QueuedAsk]) -> Option<Vec<Outcome>> {
        let prepared: Vec<Option<Prepared>> = asks.iter().map(|a| self.prepare_ask(a)).collect();
        let live: Vec<usize> = (0..asks.len()).filter(|i| prepared[*i].is_some()).collect();
        let mut outs: Vec<Outcome> = prepared.iter().map(|p| if p.is_some() { Outcome::Sent } else { Outcome::Skipped }).collect();
        if live.is_empty() { return Some(outs); }
        let requests: Vec<Value> = live.iter().map(|i| { let (a, p) = (&asks[*i], prepared[*i].as_ref().unwrap()); match &p.epochs { Some(e) => json!({ "channel_id": a.channel_id, "epochs": e }), None => json!({ "channel_id": a.channel_id }) } }).collect();
        self.with_prefetch(|s| { s.limiter.record(now_ms()); s.posts.0 += 1; });
        match self.api.request::<Value>(Method::POST, &format!("/servers/{server_id}/key-requests"), Some(&json!({ "requests": requests })), true).await {
            Ok(v) => {
                self.prefetch_note_accepted();
                self.pacing().lock().unwrap_or_else(|e| e.into_inner()).set_request_batch_supported();
                let results = v.get("results").and_then(Value::as_array).cloned().unwrap_or_default();
                for i in live {
                    let (a, p) = (&asks[i], prepared[i].as_ref().unwrap());
                    let r = results.iter().find(|r| r.get("channel_id").and_then(Value::as_str) == Some(a.channel_id.as_str()));
                    outs[i] = match r {
                        Some(r) if r.get("refused").and_then(Value::as_bool) != Some(true) => self.finish_ask(server_id, &a.channel_id, p, Ok(r.get("latest_epoch").and_then(Value::as_u64))),
                        _ => self.finish_ask(server_id, &a.channel_id, p, Err(&cl_net::NetError::Api { status: 403, message: "key request refused".into(), code: None, retry_after: None })),
                    };
                }
                Some(outs)
            }
            Err(e) if matches!(e, cl_net::NetError::Api { status: 404 | 405, .. }) => {
                // An API without the route: nothing was filed. Undo "asked now" so the one-by-one resend is not suppressed.
                for i in live { self.pacing().lock().unwrap_or_else(|x| x.into_inner()).asks.unstamp(&asks[i].channel_id); }
                None
            }
            Err(e) => {
                self.prefetch_note_error(&e);
                for i in live { outs[i] = self.finish_ask(server_id, &asks[i].channel_id, prepared[i].as_ref().unwrap(), Err(&e)); }
                Some(outs)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::key_pacing::tests::{engine_on, serve};
    use std::sync::{Arc, Mutex};

    fn ch(id: &str, latest: u32) -> PrefetchChannel { PrefetchChannel { channel_id: id.into(), kind: "text".into(), latest_epoch: Some(latest), my_permissions: (1u64 << 16).to_string() } }
    fn plan(channels: &[PrefetchChannel], held: &[(&str, u32)], ledger: &Ledger, last: &[(&str, i64)], queued: &[&str], now: i64, mode: Mode) -> PrefetchPlan {
        let h: HashMap<String, u32> = held.iter().map(|(c, e)| (c.to_string(), *e)).collect();
        let l: HashMap<String, i64> = last.iter().map(|(c, t)| (c.to_string(), *t)).collect();
        let q: HashSet<String> = queued.iter().map(|c| c.to_string()).collect();
        plan_key_prefetch(&PlanArgs { channels, held: &|c| h.get(c).copied(), ledger, last_asked_at: &|c| l.get(c).copied(), is_queued: &|c| q.contains(c), now, mode })
    }
    const NOW: i64 = 1_000_000_000;

    #[test]
    fn every_viewable_channel_short_of_its_newest_epoch_is_planned_without_opening_it() {
        let chans: Vec<_> = (0..12).map(|i| ch(&format!("c{i}"), 3)).collect();
        let p = plan(&chans, &[], &Ledger::default(), &[], &[], NOW, Mode::Event);
        assert_eq!(p.asks.len(), 12, "all twelve keyless channels, none opened");
        assert!(p.asks.iter().all(|a| a.keyless && a.epochs.is_none() && a.target_epoch == 3), "a keyless channel asks for everything");
    }

    #[test]
    fn stale_channels_name_exactly_the_epochs_above_what_they_hold_and_held_or_unminted_or_hidden_ones_are_not_asked() {
        let mut hidden = ch("hidden", 2);
        hidden.my_permissions = "0".into();
        let mut calls = ch("huddle", 2);
        calls.kind = "huddle".into();
        calls.my_permissions = (1u64 << 16).to_string(); // VIEW without CONNECT
        let mut voice_ok = ch("voice", 2);
        voice_ok.kind = "huddle".into();
        voice_ok.my_permissions = ((1u64 << 16) | (1 << 24)).to_string();
        let mut other_kind = ch("cat", 5);
        other_kind.kind = "category".into();
        let chans = vec![ch("stale", 5), ch("fresh", 4), ch("unminted", 0), hidden, calls, voice_ok, other_kind];
        let p = plan(&chans, &[("stale", 2), ("fresh", 4)], &Ledger::default(), &[], &[], NOW, Mode::Event);
        let by: HashMap<_, _> = p.asks.iter().map(|a| (a.channel_id.as_str(), a)).collect();
        assert_eq!(by["stale"].epochs, Some(vec![3, 4, 5]));
        assert!(!by["stale"].keyless);
        assert_eq!(p.satisfied, vec!["fresh".to_string()]);
        assert_eq!(p.unminted, vec!["unminted".to_string()], "never minted: the mint path owns it, not an ask");
        assert!(!by.contains_key("hidden") && !by.contains_key("huddle") && !by.contains_key("cat"));
        assert!(by.contains_key("voice"), "a Calls channel needs VIEW and CONNECT");
        assert!(p.skipped.iter().any(|(c, r)| c == "hidden" && *r == SkipReason::NoHoldPermission));
        // keyless first
        let p2 = plan(&[ch("a", 2), ch("b", 2)], &[("a", 1)], &Ledger::default(), &[], &[], NOW, Mode::Event);
        assert_eq!(p2.asks[0].channel_id, "b", "keyless channels are asked before stale ones");
    }

    #[test]
    fn an_unchanged_ask_waits_out_the_dedup_a_newer_epoch_is_asked_at_once_and_the_tick_backs_off_a_stale_channel() {
        let mut ledger = Ledger::default();
        ledger.note_sent("k", 3, NOW - 30_000);
        ledger.note_sent("s", 3, NOW - 90_000);
        let chans = vec![ch("k", 3), ch("s", 3), ch("n", 4)];
        // k keyless asked 30 s ago -> deduped; s stale asked 90 s ago -> event mode repeats it; tick mode backs off (5 min).
        let ev = plan(&chans, &[("s", 1)], &ledger, &[("k", NOW - 30_000)], &[], NOW, Mode::Event);
        let ids: Vec<_> = ev.asks.iter().map(|a| a.channel_id.as_str()).collect();
        assert!(!ids.contains(&"k") && ids.contains(&"s") && ids.contains(&"n"), "{ids:?}");
        let tick = plan(&chans, &[("s", 1)], &ledger, &[], &[], NOW, Mode::Tick);
        assert!(tick.asks.iter().all(|a| a.channel_id != "s"), "a stale channel is not re-asked on the tick before its back-off ({:?})", tick.skipped);
        assert!(tick.skipped.iter().any(|(c, r)| c == "s" && *r == SkipReason::Backoff));
        let later = plan(&chans, &[("s", 1)], &ledger, &[], &[], NOW + 6 * 60_000, Mode::Tick);
        assert!(later.asks.iter().any(|a| a.channel_id == "s" && a.reason == AskReason::StaleBackoff));
        // a newer epoch than the one last asked is asked at once, but not twice in 10 s
        let mut l2 = Ledger::default();
        l2.note_sent("x", 2, NOW - 20_000);
        assert_eq!(plan(&[ch("x", 3)], &[("x", 1)], &l2, &[("x", NOW - 20_000)], &[], NOW, Mode::Event).asks[0].reason, AskReason::NewerEpoch);
        assert!(plan(&[ch("x", 3)], &[("x", 1)], &l2, &[("x", NOW - 5_000)], &[], NOW, Mode::Event).asks.is_empty());
        // already queued -> skipped
        assert!(plan(&[ch("q", 3)], &[], &Ledger::default(), &[], &["q"], NOW, Mode::Event).asks.is_empty());
    }

    #[test]
    fn epoch_lists_are_capped_deduped_and_merged_like_desktop() {
        assert_eq!(askable_epoch_range(2, 5), vec![3, 4, 5]);
        assert_eq!(askable_epoch_range(0, 150).len(), 100, "capped at the API's 100");
        assert_eq!(*askable_epoch_range(0, 150).first().unwrap(), 51, "the newest are kept");
        assert_eq!(request_epoch_list(&[3, 0, 1, 3]), Some(vec![1, 3]));
        assert_eq!(request_epoch_list(&[]), None);
        assert_eq!(merge_ask_epochs(&Some(vec![1]), &Some(vec![2])), Some(vec![1, 2]));
        assert_eq!(merge_ask_epochs(&None, &Some(vec![2])), None, "'everything' absorbs a list");
    }

    #[test]
    fn an_unchanged_history_gap_is_re_asked_only_on_the_5_minute_doubling_backoff_and_a_grown_gap_at_once() {
        let (ask, next) = decide_gap_reask(&[1, 2], None, NOW);
        assert!(ask);
        let g = next.unwrap();
        assert_eq!(g.count, 1);
        let (ask, next) = decide_gap_reask(&[2, 1], Some(&g), NOW + 60_000);
        assert!(!ask, "the earlier ask already reached every online holder");
        assert_eq!(next.as_ref().unwrap().asked_at, NOW, "the clock is kept");
        let (ask, next2) = decide_gap_reask(&[1, 2], next.as_ref(), NOW + 5 * 60_000);
        assert!(ask);
        assert_eq!(next2.as_ref().unwrap().count, 2);
        assert!(!decide_gap_reask(&[1, 2], next2.as_ref(), NOW + 5 * 60_000 + 9 * 60_000).0, "10 min after the second ask");
        assert!(decide_gap_reask(&[1, 2], next2.as_ref(), NOW + 5 * 60_000 + 10 * 60_000).0);
        assert!(decide_gap_reask(&[1, 2, 3], Some(&g), NOW + 1).0, "a grown gap is asked at once");
        assert_eq!(decide_gap_reask(&[], Some(&g), NOW), (false, None), "healed: forget");
        assert_eq!(gap_reask_delay_ms(20), GAP_REASK_MAX_MS);
    }

    #[test]
    fn missing_epochs_skip_what_is_held_what_is_older_than_the_horizon_and_what_no_holder_keeps() {
        let ep = |e, age_ms| ServerEpoch { epoch: e, fingerprint_b64: Some("f".into()), created_at_ms: Some(NOW - age_ms) };
        let server = vec![ep(1, 40 * 86_400_000), ep(2, 1000), ep(3, 1000), ep(4, 1000)];
        let (missing, latest_missing) = compute_missing_epochs(&server, &[2], NOW);
        assert_eq!(missing, vec![3, 4], "epoch 1 is past the 30-day horizon, 2 is held");
        assert!(latest_missing);
        assert!(!compute_missing_epochs(&server, &[4], NOW).1);
        assert!(epoch_past_holder_bound(1, 60, Some(NOW - 40 * 86_400_000), false, NOW));
        assert!(!epoch_past_holder_bound(1, 60, Some(NOW - 40 * 86_400_000), true, NOW), "a pinned epoch is always asked for");
        assert!(!epoch_past_holder_bound(30, 60, Some(NOW - 40 * 86_400_000), false, NOW), "inside the newest 50 a holder keeps it");
        assert!(!epoch_past_holder_bound(1, 60, None, false, NOW), "unknown age is never past");
        assert_eq!(resolve_epoch_divergence("a", None), RepairAction::Claim);
        assert_eq!(resolve_epoch_divergence("a", Some(&ServerEpoch { epoch: 1, fingerprint_b64: None, created_at_ms: None })), RepairAction::Claim);
        assert_eq!(resolve_epoch_divergence("a", Some(&ServerEpoch { epoch: 1, fingerprint_b64: Some("a".into()), created_at_ms: None })), RepairAction::Keep);
        assert_eq!(resolve_epoch_divergence("a", Some(&ServerEpoch { epoch: 1, fingerprint_b64: Some("b".into()), created_at_ms: None })), RepairAction::DiscardAndRequest);
        let parsed = parse_key_epochs(&serde_json::json!([{"channel_id":"c","epochs":[{"epoch":2,"fingerprint_b64":"f","created_at":"2026-11-19T00:00:00.000Z"},{"epoch":0}]}]));
        assert_eq!(parsed["c"].len(), 1);
        assert!(parsed["c"][0].created_at_ms.is_some());
    }

    #[test]
    fn the_limiter_spaces_posts_caps_background_below_interactive_and_backs_off_a_429() {
        let mut l = Limiter::default();
        assert_eq!(l.wait_ms(false, NOW, 150), 0);
        l.record(NOW);
        assert_eq!(l.wait_ms(false, NOW + 50, 150), 100, "starts are spaced");
        for i in 0..ASK_SOFT_CEILING as i64 { l.record(NOW + i); }
        assert!(l.wait_ms(false, NOW + 1_000, 150) > 50_000, "the soft ceiling holds a background ask for the rest of the window");
        assert!(l.wait_ms(true, NOW + 1_000, 150) < 1_000, "an interactive ask may use the last slots");
        let mut b = Limiter::default();
        assert_eq!(b.on_throttled(NOW, None), 5_000);
        assert_eq!(b.on_throttled(NOW, None), 10_000);
        assert_eq!(b.blocked_for_ms(NOW + 1), 9_999);
        assert_eq!(b.wait_ms(true, NOW + 1, 150), 9_999, "even a forced ask waits out a 429");
        b.on_accepted();
        assert_eq!(b.on_throttled(NOW + 100_000, Some(90_000)), 60_000, "Retry-After honoured, capped at a minute");
    }

    #[test]
    fn the_queue_merges_per_channel_orders_by_priority_and_gives_up_after_eight_throttles() {
        let mut q = Queue::default();
        assert!(q.enqueue(QueuedAsk::new("s", "a", Priority::Gap, None, Some(vec![1]))));
        assert!(q.enqueue(QueuedAsk::new("s", "b", Priority::Keyless, Some(3), None)));
        assert!(!q.enqueue(QueuedAsk::new("s", "a", Priority::Stale, Some(4), Some(vec![2]))), "one entry per channel");
        let a = &q.items["a"];
        assert_eq!((a.priority, a.target_epoch, a.epochs.clone()), (Priority::Stale, Some(4), Some(vec![1, 2])));
        assert_eq!(q.best().unwrap().channel_id, "b", "keyless goes before stale");
        q.enqueue(QueuedAsk::new("s", "a", Priority::Gap, None, None));
        assert_eq!(q.items["a"].epochs, None, "'everything' absorbs the list");
        let mut e = q.items.remove("a").unwrap();
        for _ in 0..QUEUE_MAX_TRIES - 1 { q.put_back(e.clone()); e = q.items.remove("a").unwrap(); }
        q.put_back(e);
        assert!(!q.has("a"), "dropped after the eighth throttle");
    }

    #[test]
    fn a_queued_ask_is_re_judged_just_before_it_is_sent() {
        let every = QueuedAsk::new("s", "c", Priority::Keyless, Some(3), None);
        assert_eq!(refine_queued_ask(&every, &[], &[], None, NOW), (true, None));
        assert!(!refine_queued_ask(&every, &[], &[], Some(NOW - 5_000), NOW).0, "another path asked 5 s ago");
        let forced = QueuedAsk::new("s", "c", Priority::Forced, Some(3), None);
        assert!(refine_queued_ask(&forced, &[], &[], Some(NOW - 5_000), NOW).0, "forced is exempt");
        // newest arrived meanwhile -> the known history gap instead of dropping it
        assert_eq!(refine_queued_ask(&every, &[3], &[1, 2], None, NOW), (true, Some(vec![1, 2])));
        assert!(!refine_queued_ask(&every, &[3], &[], None, NOW).0);
        // a precise ask names only what is still missing
        let precise = QueuedAsk::new("s", "c", Priority::Gap, None, Some(vec![1, 2, 3]));
        assert_eq!(refine_queued_ask(&precise, &[2], &[], Some(NOW - 1), NOW), (true, Some(vec![1, 3])), "however recently something else was asked");
        assert!(!refine_queued_ask(&precise, &[1, 2, 3], &[], None, NOW).0);
    }

    // ── against a faked API ──────────────────────────────────────────────────────────────

    fn count(log: &Arc<Mutex<Vec<String>>>, needle: &str) -> usize { log.lock().unwrap().iter().filter(|l| l.contains(needle)).count() }
    fn hold(e: &Engine, channel: &str, epochs: &[i64]) {
        for ep in epochs { e.update_keyring(channel, |kr| kr.set(channel, *ep, &cl_crypto::encoding::b64(&[*ep as u8; 32]), &cl_crypto::time::to_iso(now_ms() + 86_400_000), None).unwrap()).unwrap(); }
    }
    fn joined(e: &Engine) { e.with_store(|st| cl_store::repo::meta_set(st.conn(), "servers_cache_v1", r#"[{"server_id":"s","name":"S"}]"#).unwrap()); assert!(e.servers().is_some(), "the seeded server list must parse"); }
    async fn idle(e: &Arc<Engine>) {
        for _ in 0..600 {
            if e.prefetch_state(|s| !s.worker && s.queue.len() == 0) { return; }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        panic!("the ask queue never drained");
    }
    fn server(channels: Vec<Value>, epochs: Value, key_requests: impl Fn(&str) -> (u16, String) + Send + Sync + 'static) -> impl Fn(&str, &str, usize) -> (u16, String) + Send + Sync + 'static {
        move |m, p, _| match (m, p) {
            ("GET", p) if p.contains("channel-keys/pending") => (200, "[]".into()),
            ("GET", p) if p.ends_with("/servers/s/channels") => (200, Value::Array(channels.clone()).to_string()),
            ("GET", p) if p.contains("/key-epochs") => (200, epochs.to_string()),
            ("GET", p) if p.contains("pinned-epochs") => (200, "[]".into()),
            ("POST", p) if p.ends_with("/servers/s/key-requests") => key_requests(p),
            ("POST", p) if p.ends_with("/key-request") => (200, r#"{"ok":true,"latest_epoch":3}"#.into()),
            ("POST", p) if p.ends_with("/epoch") => (200, r#"{"created":true}"#.into()),
            _ => (200, "{}".into()),
        }
    }
    fn api_channel(id: &str, latest: u32) -> Value { serde_json::json!({ "channel_id": id, "kind": "text", "latest_epoch": latest, "my_permissions": (1u64 << 16).to_string() }) }
    fn all_results(_: &str) -> (u16, String) {
        let ids: Vec<String> = (0..12).map(|i| format!("k{i}")).chain(["stale", "held", "a", "b", "c", "rules", "k"].map(String::from)).collect();
        (200, serde_json::json!({ "ok": true, "results": ids.iter().map(|c| serde_json::json!({ "channel_id": c, "latest_epoch": 3, "request_id": "r", "epochs": null })).collect::<Vec<_>>() }).to_string())
    }

    /// The owner's case: a device in a server with a dozen keyed channels opens the SERVER, never a channel. One sweep files the asks
    /// for every channel it holds no (newest) key for: ONE batched request, naming exactly what each one lacks.
    #[tokio::test(flavor = "multi_thread")]
    async fn opening_a_server_files_one_batched_ask_for_every_channel_it_lacks_a_key_for() {
        let log = Arc::new(Mutex::new(vec![]));
        let mut chans: Vec<Value> = (0..12).map(|i| api_channel(&format!("k{i}"), 3)).collect();
        chans.push(api_channel("stale", 4));
        chans.push(api_channel("held", 2));
        chans.push(api_channel("unminted", 0));
        let e = engine_on(serve(log.clone(), server(chans, serde_json::json!([]), all_results)).await);
        joined(&e);
        hold(&e, "stale", &[1, 2]);
        hold(&e, "held", &[1, 2]);
        let n = e.prefetch_server_keys("s", Mode::Event, true).await.unwrap();
        assert_eq!(n, 13, "twelve keyless + one stale; the held and the never-minted ones are not asked");
        idle(&e).await;
        assert_eq!(count(&log, "POST /v1/servers/s/key-requests"), 1, "thirteen channels, ONE request");
        assert_eq!(count(&log, "/key-request"), 1, "and no per-channel POSTs");
        // The body named each channel's need: a stale channel asks for the epochs above its newest, a keyless one for everything.
        let (batch, single) = e.prefetch_state(|s| s.posts);
        assert_eq!((batch, single), (1, 0));
        assert!(e.prefetch_state(|s| s.ledger.len()) == 13, "each answered ask is remembered (no repeat inside the dedup)");
        // Re-running the sweep right away files nothing new (60 s dedup / ledger): no storm.
        assert_eq!(e.prefetch_server_keys("s", Mode::Event, true).await.unwrap(), 0);
        idle(&e).await;
        assert_eq!(count(&log, "POST /v1/servers/s/key-requests"), 1);
    }

    /// Control for the above: with the planner returning nothing (everything already held) the sweep posts nothing.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_device_holding_every_newest_key_files_nothing() {
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log.clone(), server(vec![api_channel("a", 2), api_channel("b", 1)], serde_json::json!([]), all_results)).await);
        joined(&e);
        hold(&e, "a", &[1, 2]);
        hold(&e, "b", &[1]);
        assert_eq!(e.prefetch_server_keys("s", Mode::Event, true).await.unwrap(), 0);
        idle(&e).await;
        assert_eq!(count(&log, "key-request"), 0);
    }

    /// The "3 messages in #rules" case: the newest key is held, an OLDER epoch is not. The repair sweep asks for exactly that epoch.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_missing_older_epoch_is_asked_for_precisely_and_not_again_until_the_backoff() {
        let log = Arc::new(Mutex::new(vec![]));
        let bodies = Arc::new(Mutex::new(Vec::<String>::new()));
        let epochs = serde_json::json!([{ "channel_id": "rules", "epochs": [
            { "epoch": 1, "fingerprint_b64": "x", "created_at": cl_crypto::time::to_iso(now_ms() - 86_400_000) },
            { "epoch": 2, "fingerprint_b64": cl_crypto::channel::keyring::key_fingerprint(&[2u8; 32]), "created_at": cl_crypto::time::to_iso(now_ms() - 3_600_000) } ] }]);
        let e = engine_on(serve(log.clone(), server(vec![api_channel("rules", 2)], epochs, { let b = bodies.clone(); move |p| { b.lock().unwrap().push(p.to_string()); all_results(p) } })).await);
        joined(&e);
        hold(&e, "rules", &[2]);
        e.prefetch_server_keys("s", Mode::Event, true).await.unwrap();
        idle(&e).await;
        // One channel, so the per-channel route carries it (a batch of one is a single ask), naming epoch 1 only.
        assert_eq!(count(&log, "POST /v1/servers/s/channels/rules/key-request"), 1, "{:?}", log.lock().unwrap());
        assert_eq!(e.prefetch_state(|s| s.gaps.get("rules").map(|g| g.epochs.clone())), Some(vec![1]));
        e.prefetch_server_keys("s", Mode::Event, true).await.unwrap();
        idle(&e).await;
        assert_eq!(count(&log, "channels/rules/key-request"), 1, "an unchanged gap waits for its 5 minute back-off");
        // ... and after the back-off it is asked again.
        e.prefetch_state(|s| { s.gaps.get_mut("rules").unwrap().asked_at -= 6 * 60_000; s.last_sweep.clear(); });
        e.pacing().lock().unwrap().asks.unstamp("rules");
        e.prefetch_server_keys("s", Mode::Event, true).await.unwrap();
        idle(&e).await;
        assert_eq!(count(&log, "channels/rules/key-request"), 2);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_api_without_the_batch_route_falls_back_to_one_ask_per_channel_and_remembers() {
        let log = Arc::new(Mutex::new(vec![]));
        let chans: Vec<Value> = (0..4).map(|i| api_channel(&format!("k{i}"), 3)).collect();
        let e = engine_on(serve(log.clone(), server(chans, serde_json::json!([]), |_| (404, "{}".into()))).await);
        joined(&e);
        e.prefetch_server_keys("s", Mode::Event, true).await.unwrap();
        idle(&e).await;
        assert_eq!(count(&log, "POST /v1/servers/s/key-requests"), 1, "tried once");
        let singles = (0..4).filter(|i| count(&log, &format!("channels/k{i}/key-request")) == 1).count();
        assert_eq!(singles, 4, "every channel still asked, one by one: {:?}", log.lock().unwrap());
        assert!(!e.pacing().lock().unwrap().request_batch_supported());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_throttled_ask_goes_back_in_the_queue_and_the_account_waits_instead_of_hammering() {
        let log = Arc::new(Mutex::new(vec![]));
        let chans: Vec<Value> = (0..3).map(|i| api_channel(&format!("k{i}"), 3)).collect();
        let e = engine_on(serve(log.clone(), server(chans, serde_json::json!([]), |_| (429, "{}".into()))).await);
        joined(&e);
        e.prefetch_server_keys("s", Mode::Event, true).await.unwrap();
        // The worker keeps retrying behind the back-off; give it a moment, then look.
        tokio::time::sleep(std::time::Duration::from_millis(2_500)).await;
        assert!(e.prefetch_state(|s| s.queue.len()) == 3, "nothing was dropped: three channels still wait");
        assert!(e.prefetch_state(|s| s.limiter.blocked_for_ms(now_ms())) > 0, "the limiter is backing off");
        let posts = count(&log, "POST /v1/servers/s/key-requests");
        assert!(posts <= 2, "one refused batch (cl-net retries a 429 once), then silence while backed off: {posts}");
        e.prefetch_reset();
        assert_eq!(e.prefetch_state(|s| s.queue.len()), 0, "sign-out clears the queue");
    }

    /// battery-2: the lean background open / push wake pass never starts a sweep; the foreground does.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_server_open_sweep_runs_in_the_foreground_and_never_from_the_lean_background_pass() {
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log.clone(), server(vec![api_channel("a", 2), api_channel("b", 2)], serde_json::json!([]), all_results)).await);
        joined(&e);
        e.bg_gate.store(true, std::sync::atomic::Ordering::Relaxed);
        e.in_background.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(e.lean_open());
        e.server_opened_for_keys("s");
        tokio::time::sleep(std::time::Duration::from_millis(600)).await;
        assert_eq!(count(&log, "/servers/s/channels"), 0, "backgrounded: no requests at all");
        e.in_background.store(false, std::sync::atomic::Ordering::Relaxed);
        e.server_opened_for_keys("s");
        idle(&e).await;
        for _ in 0..40 { if count(&log, "key-request") > 0 { break; } tokio::time::sleep(std::time::Duration::from_millis(50)).await; }
        assert_eq!(count(&log, "POST /v1/servers/s/key-requests"), 1, "foreground: the whole server in one ask");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_diverged_epoch_is_discarded_and_asked_for_again_and_an_unclaimed_one_is_claimed() {
        let log = Arc::new(Mutex::new(vec![]));
        let epochs = serde_json::json!([{ "channel_id": "c", "epochs": [
            { "epoch": 1, "fingerprint_b64": "winner-fingerprint", "created_at": cl_crypto::time::to_iso(now_ms() - 3_600_000) },
            { "epoch": 2, "fingerprint_b64": null, "created_at": cl_crypto::time::to_iso(now_ms() - 3_600_000) } ] }]);
        let e = engine_on(serve(log.clone(), server(vec![api_channel("c", 2)], epochs, all_results)).await);
        joined(&e);
        hold(&e, "c", &[1, 2]);
        e.prefetch_server_keys("s", Mode::Event, true).await.unwrap();
        idle(&e).await;
        assert_eq!(e.held_epochs("c"), vec![2], "the diverged epoch 1 is gone");
        assert_eq!(count(&log, "POST /v1/channels/c/epoch"), 1, "the fingerprint-less epoch 2 is claimed");
        assert_eq!(count(&log, "channels/c/key-request"), 1, "and the winner's epoch 1 is asked for");
    }

    /// Opening a channel whose page holds rows under an OLDER epoch the device lacks: the ask is no longer swallowed by the 60 s
    /// dedup of the "everything" ask that came just before it, and an unchanged gap is not re-filed on every open.
    #[tokio::test(flavor = "multi_thread")]
    async fn rows_waiting_on_an_older_epoch_ask_by_epoch_even_right_after_an_everything_ask() {
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log.clone(), server(vec![], serde_json::json!([]), all_results)).await);
        joined(&e);
        hold(&e, "c", &[3]);
        // the "everything" ask for the channel was just filed by another path
        e.pacing().lock().unwrap().asks.stamp("c", now_ms());
        e.ask_for_row_epochs("s", "c", &[1]).await;
        idle(&e).await;
        assert_eq!(count(&log, "channels/c/key-request"), 1, "the dedup of the earlier ask does not swallow a precise gap ask");
        e.ask_for_row_epochs("s", "c", &[1]).await;
        idle(&e).await;
        assert_eq!(count(&log, "channels/c/key-request"), 1, "the same gap is not re-asked on the next open (5 min back-off)");
        // an epoch NEWER than anything held goes out at once, on the open channel's own path (its own 60 s dedup applies)
        e.ask_for_row_epochs("s", "c", &[4]).await;
        assert_eq!(count(&log, "channels/c/key-request"), 1, "deduped: this channel was asked a moment ago");
        e.pacing().lock().unwrap().asks.unstamp("c");
        e.ask_for_row_epochs("s", "c", &[4]).await;
        assert_eq!(count(&log, "channels/c/key-request"), 2);
    }
}
