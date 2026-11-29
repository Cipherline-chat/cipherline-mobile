//! Pacing, batching, cool-off and give-up for channel-key asks and key distribution (desktop
//! `utils/keyDistributionThrottle.ts`, `channelKeyDistribution.ts` cool-off / give-up, `keyReask.ts`
//! budget): what keeps a device from re-ask storms and from serving without bound.
//!
//!  * ASK side: a per-channel ask is deduped for 60 s and cooled off for 10 min after the install of a
//!    (channel, epoch) failed three times; a per-minute budget caps asks; many asks of one server go in
//!    ONE `POST /servers/:sid/key-requests` (404/405 falls back to the per-channel route, remembered).
//!  * SERVE side: handshake POSTs are paced (>= 350 ms apart, account-wide), a 429/5xx backs ALL of them
//!    off (exponential from 2 s to 30 s, honouring Retry-After up to 60 s, +50 % jitter), a refusal (4xx)
//!    is dropped, three server errors in a row end the attempt and the rest is owed and resumed later
//!    (at most 8 resumes); several epochs / recipients of one channel go in ONE
//!    `POST /servers/:sid/key-handshake/batch` (<= 100 envelopes, 404/405 falls back, remembered); one
//!    serve pass submits at most 40 POSTs and continues a second later.
//! The decisions are pure and clock-injected; the engine glue is at the bottom.
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use cl_net::api::now_ms;
use cl_net::reqwest::Method;
use cl_net::NetError;
use serde_json::{json, Value};

use crate::engine::Engine;

pub const HANDSHAKE_MIN_INTERVAL_MS: i64 = 350;
pub const BACKOFF_BASE_MS: i64 = 2_000;
pub const BACKOFF_MAX_MS: i64 = 30_000;
pub const RETRY_AFTER_MAX_MS: i64 = 60_000;
pub const SERVER_ERROR_GIVE_UP: u32 = 3;
pub const SERVE_PASS_SUBMISSION_CAP: usize = 40;
pub const PASS_CONTINUATION_DELAY_MS: u64 = 1_000;
pub const MAX_DISTRIBUTION_RESUMES: u32 = 8;
pub const BATCH_MAX_ENVELOPES: usize = 100;
pub const BATCH_MAX_ITEMS: usize = 100;
pub const KEY_REQUEST_BATCH_MAX: usize = 100;
/// Attempts to install ONE (channel, epoch) before giving up on it, and the quiet time after.
pub const CHANNEL_KEY_RETRY_LIMIT: u32 = 3;
pub const CHANNEL_KEY_COOL_OFF_MS: i64 = 10 * 60 * 1000;
/// The same channel is not asked again within this long (desktop's 60 s per-channel dedup).
pub const ASK_DEDUP_MS: i64 = 60_000;
/// At most this many asks a minute, however many channels want keys (desktop `KEY_REASK_BUDGET_PER_MIN`).
pub const ASK_BUDGET_PER_MIN: usize = 30;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandshakeClass {
    /// 429: back everything off, then retry.
    Throttled,
    /// Another 4xx: the server refused this one; drop it, the pass continues.
    Refused,
    /// 5xx / no answer: stop and back off.
    Transient,
}

pub fn classify(e: &NetError) -> HandshakeClass {
    match e {
        NetError::Api { status: 429, .. } => HandshakeClass::Throttled,
        NetError::Api { status, .. } if (400..500).contains(status) => HandshakeClass::Refused,
        _ => HandshakeClass::Transient,
    }
}

/// Account-wide back-off (desktop `HandshakeBackoff`). `jitter` is a 0..1 draw (injected for tests).
#[derive(Default)]
pub struct Backoff { blocked_until: i64, failures: u32 }

impl Backoff {
    pub fn remaining_ms(&self, now: i64) -> i64 { (self.blocked_until - now).max(0) }
    pub fn failures(&self) -> u32 { self.failures }
    /// Record a throttle / transient failure; returns how long to wait: max(Retry-After, exponential)
    /// plus up to +50 % jitter, capped (a readable Retry-After may exceed the exponential cap).
    pub fn on_failure(&mut self, now: i64, retry_after_ms: Option<i64>, jitter: f64) -> i64 {
        self.failures += 1;
        let cap = retry_after_ms.map_or(BACKOFF_MAX_MS, |r| BACKOFF_MAX_MS.max(r.min(RETRY_AFTER_MAX_MS)));
        let exp = BACKOFF_MAX_MS.min(BACKOFF_BASE_MS.saturating_mul(1i64 << (self.failures - 1).min(20)));
        let floor = cap.min(retry_after_ms.unwrap_or(0).max(exp));
        let wait = cap.min(floor + (jitter.clamp(0.0, 1.0) * floor as f64 * 0.5) as i64);
        self.blocked_until = self.blocked_until.max(now + wait);
        self.remaining_ms(now)
    }
    pub fn on_success(&mut self) { self.failures = 0; }
}

/// Serialises POST starts to one per `HANDSHAKE_MIN_INTERVAL_MS` however many loops ask (desktop `Pacer`).
#[derive(Default)]
pub struct Pacer { next_at: i64 }
impl Pacer {
    /// Reserve the next slot; returns how long the caller must wait before posting.
    pub fn reserve(&mut self, now: i64) -> i64 {
        let at = now.max(self.next_at);
        self.next_at = at + HANDSHAKE_MIN_INTERVAL_MS;
        at - now
    }
}

/// Ask-side memory: per-channel dedup and cool-off, per-(channel, epoch) install failures, the minute budget.
#[derive(Default)]
pub struct AskLedger {
    last_ask: HashMap<String, i64>,
    cool_off_until: HashMap<String, i64>,
    fails: HashMap<(String, u32), u32>,
    /// The latest failed install per channel: (epoch, short reason code). Structured, so diagnostics never has to search
    /// a (id-scrubbed) log.
    last_failure: HashMap<String, (u32, &'static str)>,
    window: Vec<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AskVerdict { Go, Deduped, CoolingOff, OverBudget }

impl AskLedger {
    /// May this channel be asked for keys now? `force` (a person pressing "Ask again") skips the dedup
    /// and the cool-off but still counts against the budget.
    pub fn check(&mut self, channel: &str, now: i64, force: bool) -> AskVerdict {
        self.window.retain(|t| now - *t < 60_000);
        if !force {
            if self.cool_off_until.get(channel).is_some_and(|u| now < *u) { return AskVerdict::CoolingOff; }
            if self.last_ask.get(channel).is_some_and(|t| now - *t < ASK_DEDUP_MS) { return AskVerdict::Deduped; }
        }
        if self.window.len() >= ASK_BUDGET_PER_MIN { return AskVerdict::OverBudget; }
        AskVerdict::Go
    }
    /// The re-ask schedule's variant: past the 60 s dedup (it applies its own 2 s minimum gap in its plan), but
    /// the cool-off after repeated install failures and the per-minute budget still hold.
    pub fn check_reask(&mut self, channel: &str, now: i64) -> AskVerdict {
        self.window.retain(|t| now - *t < 60_000);
        if self.cool_off_until.get(channel).is_some_and(|u| now < *u) { return AskVerdict::CoolingOff; }
        if self.window.len() >= ASK_BUDGET_PER_MIN { return AskVerdict::OverBudget; }
        AskVerdict::Go
    }
    /// Failed installs recorded for the channel (all epochs) and whether it is cooling off at `now`.
    pub fn failure_state(&self, channel: &str, now: i64) -> (u32, bool) {
        (self.fails.iter().filter(|((c, _), _)| c == channel).map(|(_, n)| *n).sum(), self.cool_off_until.get(channel).is_some_and(|t| *t > now))
    }
    /// The latest failed install for the channel: (epoch, reason code), until a key for it installs.
    pub fn last_failure(&self, channel: &str) -> Option<(u32, &'static str)> { self.last_failure.get(channel).copied() }
    /// A request that FAILED still spent a try: it counts against the dedup and the per-minute budget, and a throttle's
    /// Retry-After holds the channel (cool-off) until it is over.
    pub fn note_failed_ask(&mut self, channel: &str, now: i64, retry_after_ms: Option<i64>) {
        self.note_ask(channel, now);
        if let Some(r) = retry_after_ms { let u = now + r.clamp(0, RETRY_AFTER_MAX_MS); let e = self.cool_off_until.entry(channel.to_owned()).or_insert(0); *e = (*e).max(u); }
    }
    /// Is the channel inside its quiet period after giving up on installing a key for it?
    pub fn cooling_off(&self, channel: &str, now: i64) -> bool { self.cool_off_until.get(channel).is_some_and(|u| now < *u) }
    /// "Asked now" for the 60 s dedup of the other paths, WITHOUT charging the per-channel minute budget (the prefetch queue
    /// is paced by its own limiter on POSTs, as desktop's is: a batch of 30 channels is one POST, not 30 budget slots).
    pub fn stamp(&mut self, channel: &str, now: i64) { self.last_ask.insert(channel.to_owned(), now); }
    /// The ask was refused (429): it was not asked, so forget the stamp.
    pub fn unstamp(&mut self, channel: &str) { self.last_ask.remove(channel); }
    pub fn last_ask_at(&self, channel: &str) -> Option<i64> { self.last_ask.get(channel).copied() }
    pub fn budget_available(&mut self, now: i64) -> usize { self.window.retain(|t| now - *t < 60_000); ASK_BUDGET_PER_MIN.saturating_sub(self.window.len()) }
    pub fn note_ask(&mut self, channel: &str, now: i64) { self.last_ask.insert(channel.to_owned(), now); self.window.push(now); }
    /// An install of (channel, epoch) failed. `true` = gave up: the channel now cools off (no re-asks for 10 min).
    pub fn note_install_failure(&mut self, channel: &str, epoch: u32, now: i64) -> bool {
        self.note_install_failure_why(channel, epoch, "other", now)
    }
    /// Same, recording WHY (a code from `install_failure_code`).
    pub fn note_install_failure_why(&mut self, channel: &str, epoch: u32, code: &'static str, now: i64) -> bool {
        if self.last_failure.len() < 512 || self.last_failure.contains_key(channel) { self.last_failure.insert(channel.to_owned(), (epoch, code)); }
        let n = self.fails.entry((channel.to_owned(), epoch)).or_insert(0);
        *n += 1;
        if *n >= CHANNEL_KEY_RETRY_LIMIT {
            self.fails.remove(&(channel.to_owned(), epoch));
            self.cool_off_until.insert(channel.to_owned(), now + CHANNEL_KEY_COOL_OFF_MS);
            return true;
        }
        false
    }
    /// A key for (channel, epoch) installed: forget its failures and any cool-off.
    pub fn note_installed(&mut self, channel: &str, epoch: u32) {
        self.fails.remove(&(channel.to_owned(), epoch));
        self.cool_off_until.remove(channel);
        self.last_failure.remove(channel);
    }
}

/// A short, fixed reason code for a failed channel-key install (`[E2EE:TAG] detail` -> `tag`, lower case). Nothing from the
/// detail text is kept, so no id, key or name can ride along.
pub fn install_failure_code(why: &str) -> &'static str {
    let tag = why.strip_prefix("[E2EE:").and_then(|r| r.split_once(']')).map(|(t, _)| t).unwrap_or("");
    match tag {
        "DECRYPT" => "decrypt",
        "KEY_DISTRIBUTOR_REJECTED" => "distributor_rejected",
        "KEY_DISTRIBUTOR_NOT_AUTHORIZED" => "distributor_not_authorized",
        "KEY_MALFORMED" => "key_malformed",
        "KEY_ENVELOPE_MISMATCH" => "envelope_mismatch",
        "EPOCH_IMPLAUSIBLE" => "epoch_implausible",
        "EPOCH_CONFLICT" => "epoch_conflict",
        _ => "other",
    }
}

/// Split envelope-bearing items into POSTs of at most `BATCH_MAX_ITEMS` items / `BATCH_MAX_ENVELOPES` envelopes.
pub fn chunk_items<T>(items: Vec<(T, usize)>) -> Vec<Vec<T>> {
    let (mut out, mut cur, mut env) = (Vec::new(), Vec::new(), 0usize);
    for (it, n) in items {
        if !cur.is_empty() && (cur.len() >= BATCH_MAX_ITEMS || env + n > BATCH_MAX_ENVELOPES) { out.push(std::mem::take(&mut cur)); env = 0; }
        cur.push(it);
        env += n;
    }
    if !cur.is_empty() { out.push(cur); }
    out
}

/// Which resume attempt is next, and how long to wait for it (None = out of resumes).
pub fn resume_delay_ms(attempt: u32) -> Option<u64> {
    (attempt < MAX_DISTRIBUTION_RESUMES).then(|| (BACKOFF_BASE_MS << attempt.min(4)).min(BACKOFF_MAX_MS) as u64)
}

// ── engine glue ─────────────────────────────────────────────────────────────────────────

/// All pacing state of ONE engine (one signed-in account): its back-off, pacer, ask ledger and what the
/// API turned out to support. Kept per engine (not per process) so two engines - tests, or a future
/// multi-account host - never share a back-off.
pub(crate) struct Pacing {
    owner: std::sync::Weak<Engine>,
    backoff: Backoff,
    pacer: Pacer,
    pub(crate) asks: AskLedger,
    /// 0 unknown, 1 supported, 2 the API 404/405'd it.
    handshake_batch: u8,
    request_batch: u8,
    /// The fast re-ask schedule of channels asked for while keyless (`key_reask.rs`).
    pub(crate) reask: crate::key_reask::Reask,
    /// Proactive channel-key acquisition (`key_prefetch.rs`): ledger, limiter, ask queue, history-gap back-off.
    pub(crate) prefetch: crate::key_prefetch::State,
    /// What the server / link last said about answering key and count requests (`key_cooldown.rs`), shared by every pass.
    pub(crate) cooldown: crate::key_cooldown::Cooldown,
    /// Slots for the first request of a key pass (`key_cooldown::PASSES_IN_FLIGHT`).
    pub(crate) pass_sem: std::sync::Arc<tokio::sync::Semaphore>,
    /// A key pull's distributor / viewer answers, reused across pulls for a short while (`key_lookup_cache.rs`).
    pub(crate) lookups: crate::key_lookup_cache::LookupCache,
}

impl Pacing {
    pub(crate) fn request_batch_supported(&self) -> bool { self.request_batch != 2 }
    pub(crate) fn set_request_batch_unsupported(&mut self) { self.request_batch = 2; }
    pub(crate) fn set_request_batch_supported(&mut self) { self.request_batch = 1; }
    pub(crate) fn asks_last_ask(&self, c: &str) -> Option<i64> { self.asks.last_ask_at(c) }
    pub(crate) fn asks_budget_available(&self, now: i64) -> usize { ASK_BUDGET_PER_MIN.saturating_sub(self.asks.window.iter().filter(|t| now - **t < 60_000).count()) }
}

fn pacing_map() -> &'static Mutex<HashMap<usize, std::sync::Arc<Mutex<Pacing>>>> { static M: OnceLock<Mutex<HashMap<usize, std::sync::Arc<Mutex<Pacing>>>>> = OnceLock::new(); M.get_or_init(Default::default) }

impl Engine {
    pub(crate) fn pacing(&self) -> std::sync::Arc<Mutex<Pacing>> {
        let key = self as *const Engine as usize;
        let mut m = pacing_map().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(p) = m.get(&key) {
            // An address can be reused by a LATER engine: the old owner is gone, so start clean.
            if p.lock().unwrap_or_else(|e| e.into_inner()).owner.upgrade().is_some() { return p.clone(); }
        }
        let p = std::sync::Arc::new(Mutex::new(Pacing { owner: self.me.clone(), backoff: Backoff::default(), pacer: Pacer::default(), asks: AskLedger::default(), handshake_batch: 0, request_batch: 0, reask: Default::default(), prefetch: Default::default(), cooldown: Default::default(), pass_sem: std::sync::Arc::new(tokio::sync::Semaphore::new(crate::key_cooldown::PASSES_IN_FLIGHT)), lookups: Default::default() }));
        m.insert(key, p.clone());
        p
    }
    /// Run `f` on this engine's ask ledger.
    pub(crate) fn asks(&self) -> AsksGuard { AsksGuard(self.pacing()) }
}

/// `self.asks().check(..)` style access without exposing the lock.
pub(crate) struct AsksGuard(std::sync::Arc<Mutex<Pacing>>);
impl AsksGuard {
    pub fn check(&self, c: &str, now: i64, force: bool) -> AskVerdict { self.0.lock().unwrap_or_else(|e| e.into_inner()).asks.check(c, now, force) }
    pub fn note_ask(&self, c: &str, now: i64) { self.0.lock().unwrap_or_else(|e| e.into_inner()).asks.note_ask(c, now) }
    pub fn note_failed_ask(&self, c: &str, now: i64, retry_after_ms: Option<i64>) { self.0.lock().unwrap_or_else(|x| x.into_inner()).asks.note_failed_ask(c, now, retry_after_ms) }
    pub fn note_installed(&self, c: &str, e: u32) { self.0.lock().unwrap_or_else(|x| x.into_inner()).asks.note_installed(c, e) }
    #[cfg(test)]
    pub fn note_install_failure(&self, c: &str, e: u32, now: i64) -> bool { self.0.lock().unwrap_or_else(|x| x.into_inner()).asks.note_install_failure(c, e, now) }
    pub fn note_install_failure_why(&self, c: &str, e: u32, code: &'static str, now: i64) -> bool { self.0.lock().unwrap_or_else(|x| x.into_inner()).asks.note_install_failure_why(c, e, code, now) }
}

/// The `latest_epoch` the batch answer names for one channel (`results[].latest_epoch`).
fn results_latest(v: &Value, channel_id: &str) -> Option<u64> {
    v.get("results")?.as_array()?.iter().find(|r| r.get("channel_id").and_then(Value::as_str) == Some(channel_id))?.get("latest_epoch")?.as_u64()
}

fn jitter() -> f64 { (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0) % 1000) as f64 / 1000.0 }
/// Worth asking again: not a permanent refusal (a 4xx other than a throttle).
pub(crate) fn retryable(e: &NetError) -> bool { classify(e) != HandshakeClass::Refused }
pub(crate) fn retry_after_of(e: &NetError) -> Option<i64> { retry_after_ms(e) }
fn unsupported(e: &NetError) -> bool { matches!(e, NetError::Api { status: 404 | 405, .. }) }
fn retry_after_ms(e: &NetError) -> Option<i64> { if let NetError::Api { retry_after: Some(s), .. } = e { Some(*s as i64 * 1000) } else { None } }

/// One handshake item: a recipient's envelopes for one epoch of a channel.
#[derive(Clone, Debug)]
pub struct HandshakeItem { pub user_id: String, pub epoch: u32, pub envelopes: Vec<Value> }

/// What one delivery attempt achieved.
#[derive(Default, Debug)]
pub struct Delivery { pub sent: u32, /// Not delivered because the server struggled: owed, to be resumed.
    pub owed: Vec<HandshakeItem> }

impl Engine {
    /// Wait for the account-wide back-off, then for the pacer's next slot.
    async fn paced(&self) {
        let p = self.pacing();
        let w = { let g = p.lock().unwrap_or_else(|e| e.into_inner()); g.backoff.remaining_ms(now_ms()) };
        if w > 0 { tokio::time::sleep(std::time::Duration::from_millis(w as u64)).await; }
        let w = p.lock().unwrap_or_else(|e| e.into_inner()).pacer.reserve(now_ms());
        if w > 0 { tokio::time::sleep(std::time::Duration::from_millis(w as u64)).await; }
    }

    /// POST `items` of one channel: batched (<= 100 envelopes a POST) when the API has the route, one by
    /// one otherwise; paced; a throttle backs everything off and retries the POST, a refusal drops that
    /// item, three server errors in a row stop the attempt and the rest comes back as `owed`.
    pub(crate) async fn post_handshakes(&self, server_id: &str, channel_id: &str, items: Vec<HandshakeItem>) -> Delivery {
        let mut d = Delivery::default();
        let mut rest: std::collections::VecDeque<Vec<HandshakeItem>> = if self.pacing().lock().unwrap_or_else(|e| e.into_inner()).handshake_batch == 2 {
            items.into_iter().map(|i| vec![i]).collect()
        } else {
            chunk_items(items.into_iter().map(|i| { let n = i.envelopes.len(); (i, n) }).collect()).into()
        };
        let mut server_errors = 0u32;
        while let Some(group) = rest.pop_front() {
            if server_errors >= SERVER_ERROR_GIVE_UP { d.owed.extend(group); continue; }
            self.paced().await;
            let batch = group.len() > 1 || self.pacing().lock().unwrap_or_else(|e| e.into_inner()).handshake_batch == 1;
            let (path, body) = if batch && self.pacing().lock().unwrap_or_else(|e| e.into_inner()).handshake_batch != 2 {
                (format!("/servers/{server_id}/key-handshake/batch"), json!({
                    "recipient_user_id": group[0].user_id, "channel_id": channel_id,
                    "items": group.iter().map(|i| json!({ "recipient_user_id": i.user_id, "epoch": i.epoch, "envelopes": i.envelopes })).collect::<Vec<_>>(),
                }))
            } else {
                // The single route carries one (epoch, recipient): split a multi-item group.
                if group.len() > 1 { for i in group.into_iter().rev() { rest.push_front(vec![i]); } continue; }
                let i = &group[0];
                (format!("/servers/{server_id}/key-handshake"), json!({ "recipient_user_id": i.user_id, "channel_id": channel_id, "epoch": i.epoch, "envelopes": i.envelopes }))
            };
            match self.api.request::<Value>(Method::POST, &path, Some(&body), true).await {
                Ok(_) => {
                    if path.ends_with("/batch") { self.pacing().lock().unwrap_or_else(|e| e.into_inner()).handshake_batch = 1; }
                    self.pacing().lock().unwrap_or_else(|e| e.into_inner()).backoff.on_success();
                    server_errors = 0;
                    d.sent += group.iter().map(|i| i.envelopes.len() as u32).sum::<u32>();
                }
                Err(e) if path.ends_with("/batch") && unsupported(&e) => {
                    // An API without the batch route: remember, and send these one by one.
                    self.pacing().lock().unwrap_or_else(|e| e.into_inner()).handshake_batch = 2;
                    for i in group.into_iter().rev() { rest.push_front(vec![i]); }
                }
                Err(e) => match classify(&e) {
                    HandshakeClass::Refused => {} // the server said no to this one; the pass continues
                    HandshakeClass::Throttled | HandshakeClass::Transient => {
                        let wait = self.pacing().lock().unwrap_or_else(|x| x.into_inner()).backoff.on_failure(now_ms(), retry_after_ms(&e), jitter());
                        if classify(&e) == HandshakeClass::Transient { server_errors += 1; }
                        if server_errors >= SERVER_ERROR_GIVE_UP { d.owed.extend(group); continue; }
                        tokio::time::sleep(std::time::Duration::from_millis(wait as u64)).await;
                        rest.push_front(group); // the same POST again, after the back-off
                    }
                },
            }
        }
        d
    }

    /// Ask for keys of several channels of one server: ONE `POST /servers/:sid/key-requests` (<= 100
    /// channels), the per-channel route when the API does not have it. Each channel passes the ask
    /// ledger first (dedup, cool-off, budget). `force` is a person pressing "Ask again".
    pub async fn request_keys_batch(&self, server_id: &str, asks: &[(String, Vec<u32>)], force: bool) -> Result<u32, crate::SyncError> {
        let now = now_ms();
        let ledger = self.asks();
        let allowed: Vec<&(String, Vec<u32>)> = asks.iter().filter(|(c, _)| ledger.check(c, now, force) == AskVerdict::Go).collect();
        let mut filed = 0;
        // Channels this device holds no key for when it asks: re-ask targets (key_reask.rs).
        let keyless: std::collections::HashSet<String> = allowed.iter().filter(|(c, _)| self.keyring(c).latest_epoch(c).is_none()).map(|(c, _)| c.clone()).collect();
        for chunk in allowed.chunks(KEY_REQUEST_BATCH_MAX) {
            let one = |c: &(String, Vec<u32>)| if c.1.is_empty() { json!({ "channel_id": c.0 }) } else { json!({ "channel_id": c.0, "epochs": c.1 }) };
            let mut ok = false;
            if chunk.len() > 1 && self.pacing().lock().unwrap_or_else(|e| e.into_inner()).request_batch != 2 {
                let body = json!({ "requests": chunk.iter().map(|c| one(c)).collect::<Vec<_>>() });
                self.prefetch_note_post();
                let posted = self.api.request::<Value>(Method::POST, &format!("/servers/{server_id}/key-requests"), Some(&body), true).await;
                match &posted { Ok(_) => self.prefetch_note_accepted(), Err(e) => self.prefetch_note_error(e) }
                match posted {
                    Ok(v) => {
                        self.pacing().lock().unwrap_or_else(|e| e.into_inner()).request_batch = 1; ok = true;
                        for c in chunk { self.arm_after_ask(server_id, &c.0, &keyless, results_latest(&v, &c.0)); }
                    }
                    Err(e) if unsupported(&e) => self.pacing().lock().unwrap_or_else(|e| e.into_inner()).request_batch = 2,
                    Err(e) => {
                        // A failed batch ask still spent its tries, honours a throttle's Retry-After, and (when worth retrying)
                        // makes every keyless channel of it a re-ask target: the lost first ask is retried at 2.5 s.
                        for c in chunk {
                            self.asks().note_failed_ask(&c.0, now_ms(), retry_after_ms(&e));
                            if keyless.contains(&c.0) && retryable(&e) { self.reask_arm(server_id, &c.0, 1); }
                        }
                        return Err(e.into());
                    }
                }
            }
            if !ok {
                for c in chunk {
                    let body = if c.1.is_empty() { json!({}) } else { json!({ "epochs": c.1 }) };
                    match self.api.request::<Value>(Method::POST, &format!("/servers/{server_id}/channels/{}/key-request", c.0), Some(&body), true).await {
                        Ok(v) => { self.arm_after_ask(server_id, &c.0, &keyless, v.get("latest_epoch").and_then(Value::as_u64)); }
                        Err(e) => {
                            self.asks().note_failed_ask(&c.0, now_ms(), retry_after_ms(&e));
                            if keyless.contains(&c.0) && retryable(&e) { self.reask_arm(server_id, &c.0, 1); }
                            continue;
                        }
                    }
                    self.note_ask_filed(&c.0);
                    filed += 1;
                }
                continue;
            }
            for c in chunk { self.note_ask_filed(&c.0); filed += 1; }
        }
        Ok(filed)
    }

    /// The API named `latest` as the newest epoch of a channel just asked for: a keyless one becomes a re-ask
    /// target unless nobody ever minted a key (0).
    fn arm_after_ask(&self, server_id: &str, channel_id: &str, keyless: &std::collections::HashSet<String>, latest: Option<u64>) {
        if keyless.contains(channel_id) && latest != Some(0) { self.reask_arm(server_id, channel_id, latest.map_or(1, |l| l.min(u32::MAX as u64) as u32)); }
    }

    fn note_ask_filed(&self, channel_id: &str) {
        self.asks().note_ask(channel_id, now_ms());
        crate::key_wait_pane::note_key_request_acked(channel_id, now_ms());
        if self.keyring(channel_id).latest_epoch(channel_id).is_none() { crate::key_wait_pane::note_newest_key_pending(channel_id, true); }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn errors_are_classified_like_desktop() {
        let api = |s: u16| NetError::Api { status: s, message: "m".into(), code: None, retry_after: None };
        assert_eq!(classify(&api(429)), HandshakeClass::Throttled);
        assert_eq!(classify(&api(403)), HandshakeClass::Refused);
        assert_eq!(classify(&api(404)), HandshakeClass::Refused);
        assert_eq!(classify(&api(500)), HandshakeClass::Transient);
        assert_eq!(classify(&api(503)), HandshakeClass::Transient);
        assert_eq!(classify(&NetError::Timeout), HandshakeClass::Transient);
    }

    #[test]
    fn backoff_grows_honours_retry_after_and_resets() {
        let mut b = Backoff::default();
        assert_eq!(b.on_failure(0, None, 0.0), 2_000);
        assert_eq!(b.on_failure(0, None, 0.0), 4_000);
        assert_eq!(b.on_failure(0, None, 0.0), 8_000);
        for _ in 0..10 { b.on_failure(0, None, 0.0); }
        assert_eq!(b.remaining_ms(0), 30_000, "capped");
        assert_eq!(b.remaining_ms(31_000), 0);
        let mut b = Backoff::default();
        assert_eq!(b.on_failure(0, Some(45_000), 0.0), 45_000, "a readable Retry-After may exceed the exponential cap");
        let mut b = Backoff::default();
        assert_eq!(b.on_failure(0, Some(999_000), 0.0), 60_000, "but never past 60 s");
        let mut b = Backoff::default();
        assert_eq!(b.on_failure(0, None, 1.0), 3_000, "jitter adds up to 50 %");
        b.on_success();
        assert_eq!(b.failures(), 0);
        assert_eq!(b.on_failure(100_000, None, 0.0), 2_000, "restarts from the base");
    }

    #[test]
    fn the_pacer_spaces_posts_350ms_apart() {
        let mut p = Pacer::default();
        assert_eq!(p.reserve(1_000), 0);
        assert_eq!(p.reserve(1_000), 350);
        assert_eq!(p.reserve(1_000), 700, "concurrent callers queue behind each other");
        assert_eq!(p.reserve(5_000), 0, "a quiet pacer starts immediately");
    }

    #[test]
    fn asks_dedup_cool_off_give_up_and_budget() {
        let mut a = AskLedger::default();
        let t = 1_000_000;
        assert_eq!(a.check("c", t, false), AskVerdict::Go);
        a.note_ask("c", t);
        assert_eq!(a.check("c", t + 59_000, false), AskVerdict::Deduped, "not twice inside a minute");
        assert_eq!(a.check("c", t + 59_000, true), AskVerdict::Go, "a person pressing Ask again is let through");
        assert_eq!(a.check("c", t + 61_000, false), AskVerdict::Go);
        // Three failed installs of one epoch: give up and cool off 10 minutes.
        assert!(!a.note_install_failure("c", 4, t));
        assert!(!a.note_install_failure("c", 4, t));
        assert!(a.note_install_failure("c", 4, t), "the third failure gives up");
        assert_eq!(a.check("c", t + 9 * 60_000, false), AskVerdict::CoolingOff);
        assert_eq!(a.check("c", t + 9 * 60_000, true), AskVerdict::Go, "force skips the cool-off");
        assert_eq!(a.check("c", t + 10 * 60_000 + 1, false), AskVerdict::Go, "then it is asked again");
        a.note_install_failure("c", 5, t); a.note_installed("c", 5);
        assert!(!a.note_install_failure("c", 5, t), "an installed key forgets its failures");
        // The budget.
        let mut a = AskLedger::default();
        for i in 0..ASK_BUDGET_PER_MIN { let c = format!("ch{i}"); assert_eq!(a.check(&c, t, false), AskVerdict::Go); a.note_ask(&c, t); }
        assert_eq!(a.check("another", t + 1, false), AskVerdict::OverBudget, "no more than 30 asks a minute");
        assert_eq!(a.check("another", t + 61_000, false), AskVerdict::Go, "the window moves on");
    }

    #[test]
    fn batches_are_chunked_by_items_and_envelopes() {
        let one: Vec<Vec<usize>> = chunk_items((0..30).map(|i| (i, 2)).collect());
        assert_eq!(one.len(), 1, "60 envelopes fit one POST");
        let two = chunk_items((0..60).map(|i| (i, 2)).collect::<Vec<_>>());
        assert_eq!(two.len(), 2, "120 envelopes need two");
        assert!(two[0].len() * 2 <= BATCH_MAX_ENVELOPES);
        let many = chunk_items((0..250).map(|i| (i, 1)).collect::<Vec<_>>());
        assert_eq!(many.iter().map(Vec::len).collect::<Vec<_>>(), vec![100, 100, 50], "<= 100 items a POST");
        assert!(chunk_items::<u8>(vec![]).is_empty());
    }

    #[test]
    fn resumes_are_bounded_and_back_off() {
        assert_eq!(resume_delay_ms(0), Some(2_000));
        assert_eq!(resume_delay_ms(1), Some(4_000));
        assert_eq!(resume_delay_ms(5), Some(30_000));
        assert!(resume_delay_ms(MAX_DISTRIBUTION_RESUMES).is_none(), "out of resumes after 8");
    }

    // ── a faked API ─────────────────────────────────────────────────────────────────────

    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    pub(crate) async fn serve(log: Arc<Mutex<Vec<String>>>, route: impl Fn(&str, &str, usize) -> (u16, String) + Send + Sync + 'static) -> u16 {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let route = Arc::new(route);
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = l.accept().await else { break };
                let (log, route) = (log.clone(), route.clone());
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 65536];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let head = String::from_utf8_lossy(&buf[..n]).to_string();
                    let mut first = head.lines().next().unwrap_or("").split(' ');
                    let (m, p) = (first.next().unwrap_or("").to_owned(), first.next().unwrap_or("").to_owned());
                    let nth = { let mut l = log.lock().unwrap(); l.push(format!("{m} {p}")); l.iter().filter(|x| x.ends_with(&p) && x.starts_with(&m)).count() };
                    let (code, body) = route(&m, &p, nth);
                    let _ = sock.write_all(format!("HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await;
                });
            }
        });
        port
    }

    pub(crate) fn engine_on(port: u16) -> Arc<Engine> {
        let e = Engine::open(crate::engine::EngineConfig {
            db_path: None, db_key: [4; 32],
            api: cl_net::ApiConfig { base_url: format!("http://127.0.0.1:{port}/v1"), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(), platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
            device_name: "t".into(), media_dir: None,
        }).unwrap();
        e.ensure_identity().unwrap();
        e.persist_session("user-a", cl_net::TokenPair { access: "a".into(), refresh: "r".into() }).unwrap();
        e.with_store(|s| cl_store::repo::meta_set(s.conn(), crate::engine::keys::DEVICE_ID, "dev-1").unwrap());
        e.api.set_device_id(Some("dev-1".into()));
        e
    }

    fn items(n: usize) -> Vec<HandshakeItem> { (0..n).map(|i| HandshakeItem { user_id: format!("u{i}"), epoch: 3, envelopes: vec![json!({ "device_id": format!("d{i}"), "ciphertext_b64": "x" })] }).collect() }
    fn count(log: &Arc<Mutex<Vec<String>>>, needle: &str) -> usize { log.lock().unwrap().iter().filter(|l| l.contains(needle)).count() }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_rotations_fan_out_is_one_batch_post() {
        
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log.clone(), |_, _, _| (200, "{}".into())).await);
        let d = e.post_handshakes("s", "c", items(5)).await;
        assert_eq!((d.sent, d.owed.len()), (5, 0));
        assert_eq!(count(&log, "key-handshake/batch"), 1, "five recipients, one POST");
        assert_eq!(count(&log, "POST /v1/servers/s/key-handshake "), 0);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_api_without_the_batch_route_falls_back_once_and_remembers() {
        
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log.clone(), |_, p, _| if p.ends_with("/batch") { (404, "{}".into()) } else { (200, "{}".into()) }).await);
        let d = e.post_handshakes("s", "c", items(3)).await;
        assert_eq!(d.sent, 3);
        assert_eq!(count(&log, "key-handshake/batch"), 1, "tried once");
        assert_eq!(count(&log, "POST /v1/servers/s/key-handshake"), 4, "1 batch + 3 singles");
        let d = e.post_handshakes("s", "c", items(2)).await;
        assert_eq!(d.sent, 2);
        assert_eq!(count(&log, "key-handshake/batch"), 1, "and never tried again");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_throttle_backs_off_and_retries_the_same_post() {
        
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log.clone(), |_, _, nth| if nth <= 2 { (429, "{}".into()) } else { (200, "{}".into()) }).await);
        let t0 = std::time::Instant::now();
        let d = e.post_handshakes("s", "c", items(1)).await;
        assert_eq!(d.sent, 1);
        // cl-net waits a 429 out once itself (1 s); the second 429 reaches the back-off (2 s) and the same POST is retried.
        assert!(t0.elapsed() >= std::time::Duration::from_millis(2_900), "{:?}", t0.elapsed());
        assert_eq!(count(&log, "key-handshake"), 3);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_refusal_is_dropped_and_three_server_errors_leave_the_rest_owed() {
        
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log.clone(), |_, _, _| (403, "{}".into())).await);
        let d = e.post_handshakes("s", "c", items(1)).await;
        assert_eq!((d.sent, d.owed.len()), (0, 0), "refused: nothing owed, nothing retried");
        assert_eq!(count(&log, "key-handshake"), 1);
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log.clone(), |_, _, _| (500, "{}".into())).await);
        let d = e.post_handshakes("s", "c", items(1)).await;
        assert_eq!(d.sent, 0);
        assert_eq!(d.owed.len(), 1, "the server struggled: the item is owed and will be resumed");
        assert_eq!(count(&log, "key-handshake"), SERVER_ERROR_GIVE_UP as usize, "three attempts, then stop");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn posts_are_paced_even_when_the_server_is_quick() {
        
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log.clone(), |_, p, _| if p.ends_with("/batch") { (404, "{}".into()) } else { (200, "{}".into()) }).await);
        let t0 = std::time::Instant::now();
        e.post_handshakes("s", "c", items(4)).await;
        // batch attempt + 4 singles = 5 posts >= 4 gaps of 350 ms
        assert!(t0.elapsed() >= std::time::Duration::from_millis(1_350), "{:?}", t0.elapsed());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn many_asks_of_one_server_are_one_batched_request_then_deduped() {
        
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log.clone(), |_, _, _| (200, r#"{"ok":true,"results":[]}"#.into())).await);
        let asks: Vec<(String, Vec<u32>)> = (0..6).map(|i| (format!("ch{i}"), vec![])).collect();
        assert_eq!(e.request_keys_batch("s", &asks, false).await.unwrap(), 6);
        assert_eq!(count(&log, "POST /v1/servers/s/key-requests"), 1, "six channels, one POST");
        assert_eq!(count(&log, "/key-request"), 1);
        assert_eq!(e.request_keys_batch("s", &asks, false).await.unwrap(), 0, "asked a moment ago: deduped, no storm");
        assert_eq!(count(&log, "key-request"), 1);
        assert_eq!(e.request_keys_batch("s", &asks[..2], true).await.unwrap(), 2, "a person pressing Ask again goes through");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn asks_fall_back_to_the_per_channel_route_when_the_batch_is_missing() {
        
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log.clone(), |_, p, _| if p.ends_with("/key-requests") { (404, "{}".into()) } else { (200, "{}".into()) }).await);
        let asks: Vec<(String, Vec<u32>)> = (0..3).map(|i| (format!("ch{i}"), vec![2])).collect();
        assert_eq!(e.request_keys_batch("s", &asks, false).await.unwrap(), 3);
        assert_eq!(count(&log, "channels/ch0/key-request") + count(&log, "channels/ch1/key-request") + count(&log, "channels/ch2/key-request"), 3);
        let before = count(&log, "/key-requests");
        let asks2: Vec<(String, Vec<u32>)> = (3..6).map(|i| (format!("ch{i}"), vec![])).collect();
        e.request_keys_batch("s", &asks2, false).await.unwrap();
        assert_eq!(count(&log, "/key-requests"), before, "the 404 is remembered");
    }
}
