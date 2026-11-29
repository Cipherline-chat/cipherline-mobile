//! Channel-key rotation decisions + the PERIODIC sweep (desktop `utils/channelKeyDistribution.ts`
//! "Periodic rotation" + Dashboard ~11500 `sweep`). Pure predicates are here and unit-tested; the
//! effectful mint/register/distribute is `rotate_after_access_loss` (server_admin.rs), shared with
//! the lost-access path so the jitter, the server arbitration (`POST /channels/:id/epoch` picks one
//! winner, losers discard and fetch it) and the post-change recipient list are identical.
//!
//! Why: one key covers a whole epoch, so a key leaked from any member's device reads every message
//! of that epoch until it changes. Epochs used to change only on lost access; a server where nobody
//! leaves kept one key forever although every epoch is stamped `rotates_at = +7 days`.
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use cl_net::api::now_ms;

use crate::engine::Engine;
use crate::key_serve::carries_sender_keys;

/// How often the sweep runs while the engine is up (desktop `PERIODIC_ROTATION_SWEEP_MS`).
pub const PERIODIC_ROTATION_SWEEP_SECS: u64 = 30 * 60;
/// First sweep after start — late enough not to compete with boot work.
pub const PERIODIC_ROTATION_FIRST_SWEEP_SECS: u64 = 3 * 60;
/// Cap per sweep so a long-offline device does not mint a storm at once.
pub const PERIODIC_ROTATION_MAX_PER_SWEEP: usize = 5;

const VIEW_CHANNEL: u64 = 1 << 16;
const SEND_MESSAGES: u64 = 1 << 17;
const CONNECT: u64 = 1 << 24;

/// May THIS member record an epoch for the channel? Mirrors the server's write gate: text needs
/// SEND_MESSAGES, Calls channels need VIEW_CHANNEL|CONNECT. A member who fails it must never mint
/// (the key would install locally, the server 403 the record). `None` (unparseable/unknown) → true:
/// the server stays the authority (desktop `canMintChannelKey`).
pub fn can_mint_channel_key(kind: &str, my_permissions: Option<u64>) -> bool {
    let Some(p) = my_permissions else { return true };
    let need = if crate::key_serve::is_calls_kind(kind) { VIEW_CHANNEL | CONNECT } else { SEND_MESSAGES };
    p & need == need
}

/// Should this device start a periodic rotation of the channel? (desktop `isEpochDueForPeriodicRotation`)
///  - we must hold a key (`local_latest` >= 1) and the server's latest must be KNOWN (>= 1) and not
///    ahead of ours — a device that is behind has not received the current epoch and must not judge
///    its age (that is the other holders' job);
///  - `rotates_at` must parse and be in the past.
pub fn is_due_for_periodic_rotation(rotates_at: Option<&str>, now: i64, local_latest: Option<u32>, server_latest: u32) -> bool {
    let Some(local) = local_latest.filter(|l| *l >= 1) else { return false };
    if server_latest < 1 || local < server_latest { return false; }
    let Some(due) = rotates_at.and_then(cl_crypto::time::parse_iso_ms) else { return false };
    now >= due
}

/// Another holder already rotated past the access change: the server's latest is beyond the epoch
/// that was current when the change happened. Unknown `epoch_at_signal` → false: rotate
/// (desktop `rotationAlreadyDone`).
pub fn rotation_already_done(server_latest: i64, epoch_at_signal: Option<i64>) -> bool {
    epoch_at_signal.is_some_and(|sig| server_latest > sig)
}

/// After standing down, a lost-access rotation verifies 20 s later that the other holder's epoch
/// actually reached us. Not for `periodic`: nobody lost access, so a device that is merely behind
/// would only mint a second, pointless epoch (desktop `shouldVerifyAfterStandDown`).
pub fn should_verify_after_stand_down(reason: &str) -> bool { reason != "periodic" }

/// The epoch to mint, or `None` to stand down. max(server arbitrated latest, local latest) + 1;
/// a channel the server says was never bootstrapped (`server_latest < 1`) is the bootstrap sweep's
/// job, not rotation's (desktop `computeRotationEpoch`).
pub fn compute_rotation_epoch(server_latest: i64, local_latest: Option<u32>) -> Option<u32> {
    let local = local_latest?;
    if server_latest < 1 { return None; }
    u32::try_from(server_latest.max(i64::from(local)) + 1).ok().filter(|e| *e <= 1_000_000)
}

// ── claim outcome (desktop `resolveEpochClaim` / `resolveRotationClaim`) ──────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaimOutcome {
    /// We own this epoch: the server created it from our key, or already holds our exact fingerprint.
    Won,
    /// Anyone else's key (or no fingerprint at all) holds the epoch: drop ours, ask for theirs.
    Lost,
    /// No POST ever succeeded: nobody but us knows this key exists.
    Failed,
}

/// `created` -> won; otherwise ONLY a server fingerprint equal to ours is a win. A missing / null
/// fingerprint is NOT a win (it used to be treated as one: a key the server never accepted was then
/// distributed to every member).
pub fn resolve_claim(claim: Option<&serde_json::Value>, local_fp: &str) -> ClaimOutcome {
    let Some(c) = claim else { return ClaimOutcome::Failed };
    if c.get("created").and_then(serde_json::Value::as_bool) == Some(true) { return ClaimOutcome::Won; }
    if c.get("fingerprint_b64").and_then(serde_json::Value::as_str) == Some(local_fp) { ClaimOutcome::Won } else { ClaimOutcome::Lost }
}

/// Desktop `normalizeRotationReason`: anything outside the allowlist is a `permission_change`.
pub fn normalize_reason(reason: &str) -> &'static str {
    match reason { "member_removed" => "member_removed", "periodic" => "periodic", _ => "permission_change" }
}

/// The `rotation_reason` the epoch is RECORDED with (`RecordEpochDto`'s allowlist).
pub fn epoch_reason(reason: &str) -> &'static str {
    match normalize_reason(reason) { "member_removed" => "member_left", "periodic" => "periodic", _ => "role_perm_changed" }
}

/// The API's `409 STALE_EPOCH`: a channel write under an epoch older than the current one.
pub fn is_stale_epoch(e: &cl_net::NetError) -> bool {
    matches!(e, cl_net::NetError::Api { status: 409, code: Some(c), .. } if c == "STALE_EPOCH")
}

/// How many times a send answered with STALE_EPOCH is retried (key fetch in between) before it fails.
pub const STALE_EPOCH_RETRY_CAP: u32 = 12;

/// An installed `rotates_at` is the DISTRIBUTOR's claim: clamp it into `[now, now + 7 d + skew]` so
/// a hostile or skewed one can neither postpone rotation forever nor be nonsense.
pub const ROTATES_AT_SKEW_MS: i64 = 5 * 60 * 1000;
pub fn clamp_rotates_at(iso: Option<&str>, now: i64) -> String {
    let max = now + cl_crypto::channel::keyring::ROTATION_INTERVAL_MS + ROTATES_AT_SKEW_MS;
    let ms = iso.and_then(cl_crypto::time::parse_iso_ms).unwrap_or(now + cl_crypto::channel::keyring::ROTATION_INTERVAL_MS);
    cl_crypto::time::to_iso(ms.clamp(now, max))
}

/// A channel that stays behind a registered-but-undistributed epoch this long gets a recovery
/// rotation at max(server, local) + 1 (the holder who registered it may never have delivered it).
pub const BEHIND_RECOVERY_MS: i64 = 24 * 60 * 60 * 1000;
pub fn recovery_due(behind_since: Option<i64>, now: i64, local: Option<u32>, server: u32) -> bool {
    local.is_some_and(|l| l >= 1 && l < server) && behind_since.is_some_and(|s| now - s >= BEHIND_RECOVERY_MS)
}

/// The registry's latest epoch is server-supplied: refuse to mint on top of one implausibly far
/// above both what we hold and what the channel list last said (the install path has the same idea).
pub const MAX_EPOCH_JUMP: i64 = 16;
pub fn plausible_server_latest(server_latest: i64, local: u32, layout_latest: u32) -> bool {
    server_latest <= i64::from(local.max(layout_latest)) + MAX_EPOCH_JUMP
}

// ── the sweep's decision, pure ────────────────────────────────────────────────────────────

pub struct SweepCand {
    pub server_id: String,
    pub channel_id: String,
    pub kind: String,
    pub my_permissions: Option<u64>,
    pub local_latest: Option<u32>,
    pub rotates_at: Option<String>,
    pub server_latest: u32,
    pub in_progress: bool,
    /// When this device was first seen behind the server's latest epoch (None = not behind).
    pub behind_since: Option<i64>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct SweepPick { pub server_id: String, pub channel_id: String, pub as_of: i64 }

pub fn plan_sweep(cands: &[SweepCand], now: i64) -> Vec<SweepPick> {
    let mut out = Vec::new();
    for c in cands {
        if out.len() >= PERIODIC_ROTATION_MAX_PER_SWEEP { break; }
        if !carries_sender_keys(&c.kind) || c.in_progress || !can_mint_channel_key(&c.kind, c.my_permissions) { continue; }
        let due = is_due_for_periodic_rotation(c.rotates_at.as_deref(), now, c.local_latest, c.server_latest);
        let recover = recovery_due(c.behind_since, now, c.local_latest, c.server_latest);
        if due || recover {
            // "As of" our own epoch for an ordinary rotation (a server already ahead = stand down); a
            // recovery rotation is as of the registered epoch it is replacing.
            let as_of = if recover { i64::from(c.server_latest) } else { i64::from(c.local_latest.unwrap_or(0)) };
            out.push(SweepPick { server_id: c.server_id.clone(), channel_id: c.channel_id.clone(), as_of });
        }
    }
    out
}

// ── one rotation per channel: armed (jitter) -> in flight, signals coalesce ───────────────

#[derive(Default)]
struct Slot { flight: bool, reason: String, at: Option<i64>, pending: Option<(String, Option<i64>)> }

fn slots() -> &'static Mutex<HashMap<String, Slot>> { static S: OnceLock<Mutex<HashMap<String, Slot>>> = OnceLock::new(); S.get_or_init(Default::default) }

/// Desktop `mergeEpochAtSignal`: either side unknown -> unknown (rotate unconditionally); else the later.
pub fn merge_epoch_at_signal(a: Option<i64>, b: Option<i64>) -> Option<i64> {
    match (a, b) { (Some(x), Some(y)) => Some(x.max(y)), _ => None }
}

pub enum Signal { Owner(RotationGuard), Rode, Queued }

/// A signal for `channel_id`. The first one OWNS the rotation; one that lands while the owner is
/// still in its jitter window rides it (keeping the LATEST reason, desktop's armed timer); one that
/// lands while it runs queues exactly one follow-up (that rotation's recipient list may predate it).
pub fn rotation_signal(channel_id: &str, reason: &str, at: Option<i64>) -> Signal {
    let reason = normalize_reason(reason).to_owned();
    let mut g = slots().lock().unwrap_or_else(|e| e.into_inner());
    match g.get_mut(channel_id) {
        None => { g.insert(channel_id.to_owned(), Slot { flight: false, reason, at, pending: None }); Signal::Owner(RotationGuard { channel_id: channel_id.to_owned() }) }
        Some(s) if !s.flight => { s.reason = reason; s.at = merge_epoch_at_signal(s.at, at); Signal::Rode }
        Some(s) => { let at = s.pending.as_ref().map_or(at, |(_, p)| merge_epoch_at_signal(*p, at)); s.pending = Some((reason, at)); Signal::Queued }
    }
}

/// Owns a channel's rotation slot; dropping it (finish, panic, or the task being cancelled) frees it.
pub struct RotationGuard { channel_id: String }

impl RotationGuard {
    /// The jitter is over: take the (latest) reason and merged epoch, and mark the rotation in flight.
    pub fn take_armed(&self) -> (String, Option<i64>) {
        let mut g = slots().lock().unwrap_or_else(|e| e.into_inner());
        match g.get_mut(&self.channel_id) { Some(s) => { s.flight = true; (s.reason.clone(), s.at) } None => ("permission_change".into(), None) }
    }
    /// The rotation ran. `again` (a verify-after-stand-down re-trigger) merges with any queued
    /// follow-up; `true` = go round once more (slot re-armed), `false` = done (slot freed on drop).
    pub fn finish(&self, again: Option<(String, Option<i64>)>) -> bool {
        let mut g = slots().lock().unwrap_or_else(|e| e.into_inner());
        let Some(s) = g.get_mut(&self.channel_id) else { return false };
        let next = match (s.pending.take(), again) {
            (None, None) => None,
            (Some(p), None) | (None, Some(p)) => Some(p),
            (Some((r, a)), Some((_, b))) => Some((r, merge_epoch_at_signal(a, b))),
        };
        match next { Some((r, a)) => { s.flight = false; s.reason = r; s.at = a; true } None => false }
    }
}

impl Drop for RotationGuard {
    fn drop(&mut self) { slots().lock().unwrap_or_else(|e| e.into_inner()).remove(&self.channel_id); }
}

/// A rotation of this channel is armed or running: the periodic sweep leaves it alone.
pub fn rotation_in_progress(channel_id: &str) -> bool { slots().lock().unwrap_or_else(|e| e.into_inner()).contains_key(channel_id) }

// ── keyring read-modify-write, atomic per process ────────────────────────────────────────

static KEYRING_RMW: Mutex<()> = Mutex::new(());

// ── test hooks for the timer loops: short periods per engine, and a count of loops still alive ──

#[cfg(test)]
fn fast_engines() -> &'static Mutex<std::collections::HashSet<usize>> { static F: OnceLock<Mutex<std::collections::HashSet<usize>>> = OnceLock::new(); F.get_or_init(Default::default) }
#[cfg(test)]
fn live_loops() -> &'static Mutex<HashMap<usize, usize>> { static L: OnceLock<Mutex<HashMap<usize, usize>>> = OnceLock::new(); L.get_or_init(Default::default) }

/// A timer's period: `secs` in production; in a test that asked for it (per engine) 40 ms, so a loop's exit is observable.
pub(crate) fn timer_period(addr: usize, secs: u64) -> std::time::Duration {
    #[cfg(test)]
    { if fast_engines().lock().unwrap_or_else(|e| e.into_inner()).contains(&addr) { return std::time::Duration::from_millis(40); } }
    let _ = addr;
    std::time::Duration::from_secs(secs)
}

/// Counts a timer loop while it lives (tests read it to prove a retired loop really exits).
pub(crate) struct LoopGuard { #[allow(dead_code)] addr: usize }
impl LoopGuard {
    pub(crate) fn new(addr: usize) -> Self {
        #[cfg(test)]
        { *live_loops().lock().unwrap_or_else(|e| e.into_inner()).entry(addr).or_insert(0) += 1; }
        LoopGuard { addr }
    }
}
impl Drop for LoopGuard {
    fn drop(&mut self) {
        #[cfg(test)]
        { if let Some(n) = live_loops().lock().unwrap_or_else(|e| e.into_inner()).get_mut(&self.addr) { *n = n.saturating_sub(1); } }
    }
}

// ── timers: only the newest start() keeps its loop ───────────────────────────────────────

fn timer_gens() -> &'static Mutex<HashMap<(usize, &'static str), u64>> { static G: OnceLock<Mutex<HashMap<(usize, &'static str), u64>>> = OnceLock::new(); G.get_or_init(Default::default) }

impl Engine {
    /// Register a timer loop for this engine; an older loop of the same `name` sees the generation
    /// move on and exits, so a second `start()` can never leave two sweeps running.
    pub(crate) fn timer_generation(&self, name: &'static str) -> (u64, impl Fn() -> bool + Send + 'static) {
        let key = (self as *const Engine as usize, name);
        let gen = { let mut g = timer_gens().lock().unwrap_or_else(|e| e.into_inner()); let n = g.get(&key).copied().unwrap_or(0) + 1; g.insert(key, n); n };
        (gen, move || timer_gens().lock().unwrap_or_else(|e| e.into_inner()).get(&key).copied() == Some(gen))
    }

    /// Retire every timer loop of this engine (`stop()`): each sees its generation move on and exits, so a
    /// signed-out engine runs no sweep and the next `start()` begins from a clean slate.
    pub(crate) fn retire_timers(&self) {
        let me = self as *const Engine as usize;
        let mut g = timer_gens().lock().unwrap_or_else(|e| e.into_inner());
        for (k, n) in g.iter_mut() { if k.0 == me { *n += 1; } }
    }

    /// Load -> modify -> save one channel's keyring under one lock (no interleaved writer can lose an epoch).
    pub(crate) fn update_keyring<R>(&self, channel_id: &str, f: impl FnOnce(&mut cl_crypto::channel::keyring::ChannelKeyring) -> R) -> crate::Result<R> {
        let _g = KEYRING_RMW.lock().unwrap_or_else(|e| e.into_inner());
        let mut kr = self.keyring(channel_id);
        let r = f(&mut kr);
        self.save_keyring(channel_id, &kr)?;
        Ok(r)
    }

    /// Fingerprints (a hash, never the key) of the epochs this device holds — for diagnosing two devices that disagree.
    pub fn channel_key_fingerprints(&self, channel_id: &str) -> std::collections::BTreeMap<u32, String> { self.keyring(channel_id).fingerprints(channel_id) }

    /// `GET /channels/:id/epoch` with the same 0/500/1500 ms ladder as the epoch POST.
    pub(crate) async fn registered_epoch_ladder(&self, channel_id: &str) -> Option<i64> {
        for delay_ms in [0u64, 500, 1500] {
            if delay_ms > 0 { tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await; }
            if let Some(e) = self.registered_epoch(channel_id).await { return Some(e); }
        }
        None
    }

    /// One periodic pass: every keyed channel whose CURRENT epoch is past its `rotates_at` (or that
    /// has been stuck behind an undistributed epoch for a day) goes through the lost-access rotation
    /// path with reason `periodic`. Channels are read from the cached layouts (the loaded list, like
    /// desktop); the fresh server epoch is re-read inside the rotation itself. Returns how many started.
    pub async fn sweep_periodic_rotation(&self) -> usize { self.sweep_periodic_rotation_at(now_ms()).await }

    /// The sweep against an explicit clock (the test / cl-cli seam: "pretend 8 days have passed").
    pub async fn sweep_periodic_rotation_at(&self, now: i64) -> usize {
        let mut cands: Vec<SweepCand> = Vec::new();
        for sv in self.servers().unwrap_or_default() {
            let Some(layout) = self.server_layout(&sv.server_id) else { continue };
            for c in layout.channels.iter().filter(|c| carries_sender_keys(&c.kind)) {
                let kr = self.keyring(&c.channel_id);
                let local = kr.latest_epoch(&c.channel_id);
                let behind_key = format!("behind_since:{}", c.channel_id);
                let behind_since = if local.is_some_and(|l| l < c.latest_epoch) {
                    let prev = self.with_store(|s| cl_store::repo::meta_get(s.conn(), &behind_key)).ok().flatten().and_then(|v| v.parse::<i64>().ok());
                    if prev.is_none() { let _ = self.with_store(|s| cl_store::repo::meta_set(s.conn(), &behind_key, &now.to_string())); }
                    Some(prev.unwrap_or(now))
                } else {
                    let _ = self.with_store(|s| cl_store::repo::meta_set(s.conn(), &behind_key, ""));
                    None
                };
                cands.push(SweepCand {
                    server_id: sv.server_id.clone(), channel_id: c.channel_id.clone(), kind: c.kind.clone(),
                    my_permissions: c.my_permissions.parse::<u64>().ok(), local_latest: local,
                    rotates_at: kr.latest_rotates_at(&c.channel_id).map(str::to_owned), server_latest: c.latest_epoch,
                    in_progress: rotation_in_progress(&c.channel_id), behind_since,
                });
            }
        }
        let picks = plan_sweep(&cands, now);
        let started = picks.len();
        for p in picks {
            let e = self.arc();
            tokio::spawn(async move { e.rotate_after_access_loss(&p.server_id, &p.channel_id, "periodic", Some(p.as_of)).await; });
        }
        started
    }

    pub(crate) fn spawn_periodic_rotation_timer(&self) {
        let me = self.me.clone();
        let (_, alive) = self.timer_generation("periodic_rotation");
        let addr = self as *const Engine as usize;
        tokio::spawn(async move {
            let _loop = crate::key_rotation::LoopGuard::new(addr);
            tokio::time::sleep(timer_period(addr, PERIODIC_ROTATION_FIRST_SWEEP_SECS)).await;
            while alive() {
                let Some(e) = me.upgrade() else { break };
                if e.is_signed_in() && e.sweep_allowed() { e.sweep_periodic_rotation().await; }
                drop(e);
                tokio::time::sleep(timer_period(addr, PERIODIC_ROTATION_SWEEP_SECS)).await;
                if !alive() { break; }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cl_crypto::time::to_iso;

    const NOW: i64 = 1_800_000_000_000;
    const DAY: i64 = 86_400_000;

    #[test]
    fn due_only_when_past_rotates_at_and_not_behind() {
        let past = to_iso(NOW - DAY);
        let future = to_iso(NOW + DAY);
        assert!(is_due_for_periodic_rotation(Some(past.as_str()), NOW, Some(3), 3));
        assert!(is_due_for_periodic_rotation(Some(past.as_str()), NOW, Some(4), 3), "ahead of a stale cached latest is fine");
        assert!(!is_due_for_periodic_rotation(Some(future.as_str()), NOW, Some(3), 3), "not yet due");
        assert!(!is_due_for_periodic_rotation(Some(past.as_str()), NOW, Some(2), 3), "behind the server: not ours to judge");
        assert!(!is_due_for_periodic_rotation(Some(past.as_str()), NOW, None, 3), "no key held");
        assert!(!is_due_for_periodic_rotation(Some(past.as_str()), NOW, Some(0), 3));
        assert!(!is_due_for_periodic_rotation(Some(past.as_str()), NOW, Some(3), 0), "server latest unknown / never bootstrapped");
        assert!(!is_due_for_periodic_rotation(None, NOW, Some(3), 3));
        assert!(!is_due_for_periodic_rotation(Some("not a date"), NOW, Some(3), 3));
        assert!(is_due_for_periodic_rotation(Some(to_iso(NOW).as_str()), NOW, Some(1), 1), "boundary: exactly due");
    }

    #[test]
    fn mint_gate_matches_the_servers_write_rule() {
        assert!(can_mint_channel_key("text", Some(SEND_MESSAGES)));
        assert!(!can_mint_channel_key("text", Some(VIEW_CHANNEL)), "read-only channel never mints");
        assert!(can_mint_channel_key("huddle", Some(VIEW_CHANNEL | CONNECT)));
        assert!(!can_mint_channel_key("voice", Some(CONNECT)));
        assert!(!can_mint_channel_key("huddle", Some(SEND_MESSAGES)));
        assert!(can_mint_channel_key("text", None), "unknown permissions: the server decides");
    }

    #[test]
    fn stand_down_and_epoch_selection() {
        assert!(rotation_already_done(5, Some(4)));
        assert!(!rotation_already_done(4, Some(4)));
        assert!(!rotation_already_done(9, None), "unknown signal epoch rotates unconditionally");
        assert!(!should_verify_after_stand_down("periodic"));
        assert!(should_verify_after_stand_down("member_removed") && should_verify_after_stand_down("permission_change"));
        assert_eq!(compute_rotation_epoch(5, Some(3)), Some(6), "a rotation that landed server-side but not here");
        assert_eq!(compute_rotation_epoch(3, Some(5)), Some(6));
        assert_eq!(compute_rotation_epoch(0, Some(2)), None, "never bootstrapped anywhere");
        assert_eq!(compute_rotation_epoch(3, None), None, "no local key");
        assert_eq!(compute_rotation_epoch(1_000_000, Some(1)), None, "epoch ceiling");
    }

    // ── pure decisions ──────────────────────────────────────────────────────────────────

    #[test]
    fn claim_table_mirrors_desktops_resolve_epoch_claim() {
        let j = |s: &str| serde_json::from_str::<serde_json::Value>(s).unwrap();
        assert_eq!(resolve_claim(Some(&j(r#"{"created":true}"#)), "fp"), ClaimOutcome::Won);
        assert_eq!(resolve_claim(Some(&j(r#"{"created":true,"fingerprint_b64":"other"}"#)), "fp"), ClaimOutcome::Won);
        assert_eq!(resolve_claim(Some(&j(r#"{"created":false,"fingerprint_b64":"fp"}"#)), "fp"), ClaimOutcome::Won, "same key already registered");
        assert_eq!(resolve_claim(Some(&j(r#"{"created":false,"fingerprint_b64":"other"}"#)), "fp"), ClaimOutcome::Lost);
        assert_eq!(resolve_claim(Some(&j(r#"{"created":false,"fingerprint_b64":null}"#)), "fp"), ClaimOutcome::Lost, "a NULL fingerprint is not a win");
        assert_eq!(resolve_claim(Some(&j(r#"{"created":false}"#)), "fp"), ClaimOutcome::Lost, "an absent fingerprint is not a win");
        assert_eq!(resolve_claim(Some(&j("{}")), "fp"), ClaimOutcome::Lost);
        assert_eq!(resolve_claim(None, "fp"), ClaimOutcome::Failed, "every POST failed");
    }

    #[test]
    fn reasons_are_normalised_through_an_allowlist() {
        assert_eq!(normalize_reason("member_removed"), "member_removed");
        assert_eq!(normalize_reason("periodic"), "periodic");
        assert_eq!(normalize_reason("permission_change"), "permission_change");
        assert_eq!(normalize_reason("DROP TABLE"), "permission_change");
        assert_eq!(normalize_reason(""), "permission_change");
        assert_eq!(epoch_reason("member_removed"), "member_left");
        assert_eq!(epoch_reason("periodic"), "periodic");
        assert_eq!(epoch_reason("whatever"), "role_perm_changed");
    }

    #[test]
    fn only_409_stale_epoch_is_a_stale_epoch() {
        let api = |status: u16, code: Option<&str>| cl_net::NetError::Api { status, message: "m".into(), code: code.map(str::to_owned), retry_after: None };
        assert!(is_stale_epoch(&api(409, Some("STALE_EPOCH"))));
        assert!(!is_stale_epoch(&api(409, Some("ALREADY_SAVED"))));
        assert!(!is_stale_epoch(&api(409, None)));
        assert!(!is_stale_epoch(&api(400, Some("STALE_EPOCH"))));
        assert!(STALE_EPOCH_RETRY_CAP >= 3 && STALE_EPOCH_RETRY_CAP < 100, "retried, but not forever");
    }

    #[test]
    fn an_installed_rotates_at_is_clamped_into_now_to_seven_days_plus_skew() {
        let week = cl_crypto::channel::keyring::ROTATION_INTERVAL_MS;
        let p = |s: &str| cl_crypto::time::parse_iso_ms(s).unwrap();
        assert_eq!(p(&clamp_rotates_at(Some(&to_iso(NOW + 3 * DAY)), NOW)), NOW + 3 * DAY, "a sane value passes");
        assert_eq!(p(&clamp_rotates_at(Some(&to_iso(NOW + 400 * DAY)), NOW)), NOW + week + ROTATES_AT_SKEW_MS, "far future cannot postpone rotation");
        assert_eq!(p(&clamp_rotates_at(Some(&to_iso(NOW - 400 * DAY)), NOW)), NOW, "far past is not older than now");
        assert_eq!(p(&clamp_rotates_at(Some("garbage"), NOW)), NOW + week, "unparseable -> a full interval");
        assert_eq!(p(&clamp_rotates_at(None, NOW)), NOW + week);
    }

    #[test]
    fn recovery_rotation_only_after_a_day_behind_with_a_key_held() {
        assert!(!recovery_due(Some(NOW - DAY + 1), NOW, Some(2), 3));
        assert!(recovery_due(Some(NOW - DAY), NOW, Some(2), 3));
        assert!(!recovery_due(None, NOW, Some(2), 3), "not known to be behind");
        assert!(!recovery_due(Some(NOW - 9 * DAY), NOW, Some(3), 3), "caught up");
        assert!(!recovery_due(Some(NOW - 9 * DAY), NOW, None, 3), "holds nothing to rotate from");
    }

    fn cand(id: &str) -> SweepCand {
        SweepCand { server_id: "s".into(), channel_id: id.into(), kind: "text".into(), my_permissions: Some(SEND_MESSAGES), local_latest: Some(2),
            rotates_at: Some(to_iso(NOW - DAY)), server_latest: 2, in_progress: false, behind_since: None }
    }

    #[test]
    fn the_sweep_caps_skips_and_gates() {
        let many: Vec<SweepCand> = (0..9).map(|i| cand(&format!("c{i}"))).collect();
        let picks = plan_sweep(&many, NOW);
        assert_eq!(picks.len(), PERIODIC_ROTATION_MAX_PER_SWEEP, "at most 5 per sweep");
        assert_eq!(picks[0], SweepPick { server_id: "s".into(), channel_id: "c0".into(), as_of: 2 }, "as of our own epoch");
        let mut busy = cand("busy"); busy.in_progress = true;
        assert!(plan_sweep(&[busy], NOW).is_empty(), "a channel already rotating is left alone");
        let mut ro = cand("ro"); ro.my_permissions = Some(VIEW_CHANNEL);
        assert!(plan_sweep(&[ro], NOW).is_empty(), "no SEND_MESSAGES: never rotates");
        let mut behind = cand("behind"); behind.server_latest = 3;
        assert!(plan_sweep(&[behind], NOW).is_empty(), "a device behind the server never mints on age alone");
        let mut calls = cand("call"); calls.kind = "huddle".into(); calls.my_permissions = Some(VIEW_CHANNEL | CONNECT);
        assert_eq!(plan_sweep(&[calls], NOW).len(), 1, "a Calls channel needs VIEW + CONNECT");
        let mut dm = cand("dm"); dm.kind = "dm".into();
        assert!(plan_sweep(&[dm], NOW).is_empty(), "no Sender Key, nothing to rotate");
        let mut fresh = cand("fresh"); fresh.rotates_at = Some(to_iso(NOW + DAY));
        assert!(plan_sweep(&[fresh], NOW).is_empty());
        let mut stuck = cand("stuck"); stuck.server_latest = 3; stuck.rotates_at = Some(to_iso(NOW + DAY)); stuck.behind_since = Some(NOW - 2 * DAY);
        assert_eq!(plan_sweep(&[stuck], NOW), vec![SweepPick { server_id: "s".into(), channel_id: "stuck".into(), as_of: 3 }], "recovery: as of the epoch it replaces");
    }

    #[test]
    fn an_implausible_registry_epoch_never_mints() {
        assert!(plausible_server_latest(5, 4, 5));
        assert!(plausible_server_latest(20, 4, 4), "exactly the allowed jump");
        assert!(!plausible_server_latest(21, 4, 4));
        assert!(!plausible_server_latest(999_999, 3, 3), "a lying server cannot walk us to the ceiling");
    }

    #[test]
    fn the_epoch_ceiling_boundary() {
        assert_eq!(compute_rotation_epoch(999_998, Some(1)), Some(999_999));
        assert_eq!(compute_rotation_epoch(999_999, Some(1)), Some(1_000_000), "the last legal epoch");
        assert_eq!(compute_rotation_epoch(1_000_000, Some(1)), None);
        assert_eq!(compute_rotation_epoch(5_000_000, Some(1)), None, "an implausible registry value never mints");
        assert_eq!(compute_rotation_epoch(-1, Some(1)), None);
    }

    #[test]
    fn a_signal_in_the_jitter_window_rides_and_keeps_the_latest_reason() {
        let c = "slot-ride";
        let Signal::Owner(g) = rotation_signal(c, "permission_change", Some(3)) else { panic!("first signal owns") };
        assert!(matches!(rotation_signal(c, "member_removed", Some(5)), Signal::Rode), "inside the jitter: rides");
        assert!(matches!(rotation_signal(c, "bogus", Some(4)), Signal::Rode));
        let (reason, at) = g.take_armed();
        assert_eq!((reason.as_str(), at), ("permission_change", Some(5)), "latest reason (bogus normalised), the LATER epoch");
        assert!(matches!(rotation_signal(c, "member_removed", Some(9)), Signal::Queued), "in flight: one follow-up");
        assert!(matches!(rotation_signal(c, "periodic", None), Signal::Queued));
        assert!(rotation_in_progress(c));
        assert!(g.finish(None), "the queued follow-up goes round once more");
        let (r2, a2) = g.take_armed();
        assert_eq!((r2.as_str(), a2), ("periodic", None), "an unknown epoch makes the merged follow-up unconditional");
        assert!(!g.finish(None), "then done");
        drop(g);
        assert!(!rotation_in_progress(c), "the slot is free again");
    }

    #[test]
    fn a_dropped_guard_frees_the_slot_even_mid_flight() {
        let c = "slot-drop";
        {
            let Signal::Owner(g) = rotation_signal(c, "periodic", None) else { panic!() };
            g.take_armed();
            assert!(rotation_in_progress(c));
        } // a panic or a cancelled task drops the guard exactly like this
        assert!(!rotation_in_progress(c));
        assert!(matches!(rotation_signal(c, "periodic", None), Signal::Owner(_)), "usable again");
    }

    #[test]
    fn merge_epoch_at_signal_unknown_wins() {
        assert_eq!(merge_epoch_at_signal(Some(2), Some(5)), Some(5));
        assert_eq!(merge_epoch_at_signal(None, Some(5)), None);
        assert_eq!(merge_epoch_at_signal(Some(2), None), None);
    }

    // ── engine-level: a faked API ───────────────────────────────────────────────────────

    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// A tiny API: `route(method, path)` -> (status, body). Every request is logged as "METHOD path".
    async fn serve(log: Arc<Mutex<Vec<String>>>, route: impl Fn(&str, &str) -> (u16, String) + Send + Sync + 'static) -> u16 {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let route = Arc::new(route);
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = l.accept().await else { break };
                let (log, route) = (log.clone(), route.clone());
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 16384];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let head = String::from_utf8_lossy(&buf[..n]).to_string();
                    let mut first = head.lines().next().unwrap_or("").split(' ');
                    let (m, p) = (first.next().unwrap_or("").to_owned(), first.next().unwrap_or("").to_owned());
                    log.lock().unwrap().push(format!("{m} {p}"));
                    if let Some((_, b)) = head.split_once("\r\n\r\n") { if !b.is_empty() { log.lock().unwrap().push(format!("BODY {b}")); } }
                    let (code, body) = route(&m, &p);
                    let _ = sock.write_all(format!("HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await;
                });
            }
        });
        port
    }

    const S: &str = "srv";

    fn engine_on(port: u16) -> Arc<Engine> {
        let e = Engine::open(crate::engine::EngineConfig {
            db_path: None, db_key: [9; 32],
            api: cl_net::ApiConfig { base_url: format!("http://127.0.0.1:{port}/v1"), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(), platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
            device_name: "t".into(), media_dir: None,
        }).unwrap();
        e.ensure_identity().unwrap();
        e.persist_session("user-a", cl_net::TokenPair { access: "a".into(), refresh: "r".into() }).unwrap();
        e.with_store(|s| cl_store::repo::meta_set(s.conn(), crate::engine::keys::DEVICE_ID, "dev-1").unwrap());
        e.api.set_device_id(Some("dev-1".into()));
        e
    }

    /// A keyed text channel in the cached layout, holding epoch 1.
    fn keyed(e: &Engine, ch: &str, perms: u64) {
        let layout = crate::servers::ServerLayout { channels: vec![crate::servers::Channel {
            channel_id: ch.into(), server_id: S.into(), kind: "text".into(), name: "x".into(), my_permissions: perms.to_string(), latest_epoch: 1, ..Default::default() }], ..Default::default() };
        e.cache_put_pub(&format!("server_layout_v1:{S}"), &layout).unwrap();
        let mut kr = cl_crypto::channel::keyring::ChannelKeyring::new();
        kr.set(ch, 1, &cl_crypto::encoding::b64(&[7u8; 32]), &to_iso(now_ms() + DAY), None).unwrap();
        e.save_keyring(ch, &kr).unwrap();
    }

    fn epoch_route(get_epoch: (u16, &'static str), post_epoch: (u16, &'static str)) -> impl Fn(&str, &str) -> (u16, String) + Send + Sync + 'static {
        move |m, p| match (m, p) {
            ("GET", p) if p.ends_with("/epoch") => (get_epoch.0, get_epoch.1.into()),
            ("POST", p) if p.ends_with("/epoch") => (post_epoch.0, post_epoch.1.into()),
            ("GET", p) if p.ends_with("/recipient-devices") => (200, "[]".into()),
            _ => (200, "{}".into()),
        }
    }

    fn count(log: &Arc<Mutex<Vec<String>>>, needle: &str) -> usize { log.lock().unwrap().iter().filter(|l| l.contains(needle)).count() }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_lost_claim_never_leaves_a_key_the_sending_path_could_use() {
        for (ch, post) in [("lost-a", r#"{"created":false,"fingerprint_b64":"someone-elses"}"#), ("lost-b", r#"{"created":false,"fingerprint_b64":null}"#), ("lost-c", r#"{"created":false}"#)] {
            let log = Arc::new(Mutex::new(vec![]));
            let e = engine_on(serve(log.clone(), epoch_route((200, r#"{"epoch":1}"#), (200, post))).await);
            keyed(&e, ch, SEND_MESSAGES);
            e.rotate_after_access_loss(S, ch, "member_removed", None).await;
            assert_eq!(e.held_epochs(ch), vec![1], "{post}: the minted epoch must not be in the keyring");
            assert_eq!(e.keyring(ch).latest_epoch(ch), Some(1), "so a send still uses the registered epoch");
            assert_eq!(count(&log, "POST /v1/channels/"), 1);
            assert_eq!(count(&log, "key-request"), 1, "it asks for the winner's key");
            assert_eq!(count(&log, "recipient-devices"), 0, "and distributes nothing");
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_won_claim_installs_then_distributes() {
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log.clone(), epoch_route((200, r#"{"epoch":1}"#), (200, r#"{"created":true}"#))).await);
        keyed(&e, "won", SEND_MESSAGES);
        e.rotate_after_access_loss(S, "won", "member_removed", None).await;
        assert_eq!(e.held_epochs("won"), vec![1, 2]);
        assert_eq!(count(&log, "recipient-devices"), 1);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_kick_still_rotates_when_the_epoch_lookup_keeps_failing() {
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log.clone(), epoch_route((500, "{}"), (200, r#"{"created":true}"#))).await);
        keyed(&e, "kick", SEND_MESSAGES);
        e.rotate_after_access_loss(S, "kick", "member_removed", None).await;
        assert_eq!(count(&log, "GET /v1/channels/kick/epoch"), 3, "the lookup retries on the POST's ladder");
        assert_eq!(e.held_epochs("kick"), vec![1, 2], "then rotates at local + 1 and lets the server arbitrate");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_periodic_rotation_with_a_failing_lookup_waits_for_the_next_sweep() {
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log.clone(), epoch_route((500, "{}"), (200, r#"{"created":true}"#))).await);
        keyed(&e, "per", SEND_MESSAGES);
        e.rotate_after_access_loss(S, "per", "periodic", Some(1)).await;
        assert_eq!(count(&log, "POST /v1/channels/per/epoch"), 0);
        assert_eq!(e.held_epochs("per"), vec![1]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn when_every_epoch_post_fails_nothing_is_kept() {
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log.clone(), epoch_route((200, r#"{"epoch":1}"#), (500, "{}"))).await);
        keyed(&e, "dead", SEND_MESSAGES);
        e.rotate_after_access_loss(S, "dead", "periodic", Some(1)).await;
        assert_eq!(count(&log, "POST /v1/channels/dead/epoch"), 3, "0/500/1500 ms ladder");
        assert_eq!(e.held_epochs("dead"), vec![1]);
        assert_eq!(count(&log, "recipient-devices"), 0);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_member_who_may_not_send_never_rotates() {
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log.clone(), epoch_route((200, r#"{"epoch":1}"#), (200, r#"{"created":true}"#))).await);
        keyed(&e, "ro", VIEW_CHANNEL);
        e.rotate_after_access_loss(S, "ro", "member_removed", None).await;
        assert_eq!(count(&log, "/epoch"), 0, "not even a lookup");
        assert_eq!(e.held_epochs("ro"), vec![1]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_bootstrap_mint_obeys_the_same_claim_table() {
        // Won: created.
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log.clone(), epoch_route((200, r#"{"epoch":0}"#), (200, r#"{"created":true}"#))).await);
        assert_eq!(e.sending_key(S, "boot-won").await, Ok(1));
        assert_eq!(e.held_epochs("boot-won"), vec![1]);
        // NULL fingerprint, not created: a loss -> nothing stored, nothing distributed.
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log.clone(), epoch_route((200, r#"{"epoch":0}"#), (200, r#"{"created":false,"fingerprint_b64":null}"#))).await);
        assert!(e.sending_key(S, "boot-null").await.is_err());
        assert!(e.held_epochs("boot-null").is_empty(), "an unregistered epoch is never in the sending path");
        assert_eq!(count(&log, "recipient-devices"), 0);
        // Every POST fails: retry later, nothing stored.
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log.clone(), epoch_route((200, r#"{"epoch":0}"#), (500, "{}"))).await);
        assert!(e.sending_key(S, "boot-dead").await.is_err());
        assert!(e.held_epochs("boot-dead").is_empty());
    }

    /// A server whose channel `ch` is minted (latest epoch `latest`), that this engine holds NO key for.
    fn gated(e: &Engine, ch: &str, perms: u64, latest: u32) {
        let layout = crate::servers::ServerLayout { channels: vec![crate::servers::Channel {
            channel_id: ch.into(), server_id: S.into(), kind: "text".into(), name: "x".into(), my_permissions: perms.to_string(), latest_epoch: latest, ..Default::default() }], ..Default::default() };
        e.cache_put_pub(&format!("server_layout_v1:{S}"), &layout).unwrap();
    }

    fn asked_long_ago(e: &Engine, ch: &str, ms_ago: i64) { e.first_key_ask.lock().unwrap().insert(ch.into(), now_ms() - ms_ago); }

    #[tokio::test(flavor = "multi_thread")]
    async fn fallback_rotation_re_keys_a_gated_channel_after_ten_minutes_and_distributes_everything_held() {
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log.clone(), epoch_route((200, r#"{"epoch":3}"#), (200, r#"{"created":true}"#))).await);
        gated(&e, "fb", SEND_MESSAGES | VIEW_CHANNEL, 3);
        asked_long_ago(&e, "fb", crate::key_fallback::FALLBACK_ROTATION_AFTER_MS);
        e.fallback_rotation_sweep(S).await;
        assert_eq!(e.held_epochs("fb"), vec![4], "server latest 3 + 1, installed after the claim was won");
        let l = log.lock().unwrap().join("\n");
        assert!(l.contains(r#""rotation_reason":"recovery""#) && l.contains(r#""epoch":4"#), "{l}");
        assert_eq!(count(&log, "recipient-devices"), 1, "distributed to the recipient devices");
        assert!(e.first_key_ask_at("fb").is_none(), "no longer waiting");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn fallback_rotation_waits_for_the_ten_minutes_and_never_touches_a_stale_or_unasked_channel() {
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log.clone(), epoch_route((200, r#"{"epoch":3}"#), (200, r#"{"created":true}"#))).await);
        gated(&e, "young", SEND_MESSAGES | VIEW_CHANNEL, 3);
        asked_long_ago(&e, "young", crate::key_fallback::FALLBACK_ROTATION_AFTER_MS - 1_000);
        e.fallback_rotation_sweep(S).await;
        assert_eq!(count(&log, "/epoch"), 0, "9 min 59 s: not yet");
        // A STALE channel (holds epoch 1 of 3) never recovers by itself: desktop's storm of 2026-10-07.
        keyed(&e, "stale", SEND_MESSAGES);
        let layout = crate::servers::ServerLayout { channels: vec![crate::servers::Channel { channel_id: "stale".into(), server_id: S.into(), kind: "text".into(), name: "x".into(), my_permissions: SEND_MESSAGES.to_string(), latest_epoch: 3, ..Default::default() }], ..Default::default() };
        e.cache_put_pub(&format!("server_layout_v1:{S}"), &layout).unwrap();
        asked_long_ago(&e, "stale", 3_600_000);
        e.fallback_rotation_sweep(S).await;
        assert_eq!(count(&log, "/epoch"), 0);
        assert_eq!(e.held_epochs("stale"), vec![1]);
        assert!(e.first_key_ask_at("stale").is_none(), "a held key forgets the clock");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn fallback_rotation_never_mints_for_a_member_who_may_not_send() {
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log.clone(), epoch_route((200, r#"{"epoch":3}"#), (200, r#"{"created":true}"#))).await);
        gated(&e, "ro", VIEW_CHANNEL, 3);
        assert!(!e.attempt_fallback_rotation(S, "ro").await);
        assert_eq!(count(&log, "/epoch"), 0, "not even a lookup (the server would 403 the epoch record)");
        assert!(e.held_epochs("ro").is_empty());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn fallback_rotation_that_loses_the_race_discards_and_asks_for_the_winners_key() {
        // Two devices racing: a holder answered first, so the server already has a different epoch-4 key.
        for post in [r#"{"created":false,"fingerprint_b64":"the-holders"}"#, r#"{"created":false,"fingerprint_b64":null}"#] {
            let log = Arc::new(Mutex::new(vec![]));
            let e = engine_on(serve(log.clone(), epoch_route((200, r#"{"epoch":3}"#), (200, post))).await);
            gated(&e, "race", SEND_MESSAGES, 3);
            assert!(!e.attempt_fallback_rotation(S, "race").await);
            assert!(e.held_epochs("race").is_empty(), "{post}: the attempt is never installed");
            assert_eq!(count(&log, "key-request"), 1, "it asks for the winner's key (epoch 4)");
            assert_eq!(count(&log, "recipient-devices"), 0, "and distributes nothing");
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn fallback_rotation_with_an_unreadable_registry_or_a_failed_claim_keeps_nothing() {
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log.clone(), epoch_route((500, "{}"), (200, r#"{"created":true}"#))).await);
        gated(&e, "nolookup", SEND_MESSAGES, 3);
        assert!(!e.attempt_fallback_rotation(S, "nolookup").await);
        assert_eq!(count(&log, "POST /v1/channels/nolookup/epoch"), 0, "an unknown server latest is never guessed");
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log.clone(), epoch_route((200, r#"{"epoch":3}"#), (500, "{}"))).await);
        gated(&e, "noclaim", SEND_MESSAGES, 3);
        assert!(!e.attempt_fallback_rotation(S, "noclaim").await);
        assert!(e.held_epochs("noclaim").is_empty());
        assert_eq!(count(&log, "recipient-devices"), 0);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn bootstrap_mints_an_unkeyed_channel_only_for_a_member_who_may_send() {
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log.clone(), epoch_route((200, r#"{"epoch":0}"#), (200, r#"{"created":true}"#))).await);
        gated(&e, "new-ro", VIEW_CHANNEL, 0);
        e.bootstrap_channel_key(S, "new-ro").await;
        assert!(e.held_epochs("new-ro").is_empty() && count(&log, "/epoch") == 0, "read-only: wait for a holder");
        gated(&e, "new-rw", SEND_MESSAGES, 0);
        e.bootstrap_channel_key(S, "new-rw").await;
        assert_eq!(e.held_epochs("new-rw"), vec![1]);
        assert!(log.lock().unwrap().join("\n").contains(r#""rotation_reason":"create""#));
    }

    #[test]
    fn bootstrap_jitter_is_desktops_500_to_3499_ms() {
        use crate::key_fallback::bootstrap_jitter_ms as j;
        assert_eq!(j(0.0), 500);
        assert_eq!(j(0.5), 2_000);
        assert_eq!(j(0.999_999), 3_499);
        assert_eq!(j(1.0), 3_499, "never reaches 3500");
        assert_eq!(j(7.0), 3_499);
        assert_eq!(j(-1.0), 500);
        assert_eq!(j(f64::NAN.max(0.0)), 500);
    }

    #[test]
    fn the_sweep_self_heals_only_the_open_never_minted_mintable_unheld_channel() {
        use crate::key_fallback::active_unminted_channel as f;
        use crate::key_prefetch::PrefetchChannel as P;
        let ch = |id: &str, kind: &str, latest: Option<u32>, perms: u64| P { channel_id: id.into(), kind: kind.into(), latest_epoch: latest, my_permissions: perms.to_string() };
        let none = |_: &str| false;
        let list = vec![ch("a", "text", Some(0), SEND_MESSAGES), ch("b", "text", Some(2), SEND_MESSAGES), ch("ro", "text", Some(0), VIEW_CHANNEL),
            ch("u", "text", None, SEND_MESSAGES), ch("h", "huddle", Some(0), VIEW_CHANNEL | CONNECT), ch("cat", "category", Some(0), SEND_MESSAGES)];
        assert_eq!(f(&list, Some("a"), &none).as_deref(), Some("a"));
        assert_eq!(f(&list, Some("h"), &none).as_deref(), Some("h"), "a Calls channel needs VIEW|CONNECT");
        assert_eq!(f(&list, None, &none), None, "no open channel: nothing to heal");
        assert_eq!(f(&list, Some("b"), &none), None, "already minted");
        assert_eq!(f(&list, Some("u"), &none), None, "unknown epoch is not 'never minted'");
        assert_eq!(f(&list, Some("ro"), &none), None, "may not mint");
        assert_eq!(f(&list, Some("cat"), &none), None, "carries no sender keys");
        assert_eq!(f(&list, Some("gone"), &none), None);
        assert_eq!(f(&list, Some("a"), &|_| true), None, "a key is already held");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_jittered_mint_is_skipped_when_a_key_arrives_during_the_wait() {
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log.clone(), epoch_route((200, r#"{"epoch":0}"#), (200, r#"{"created":true}"#))).await);
        gated(&e, "jit-held", SEND_MESSAGES, 0);
        let (e2, t0) = (e.clone(), std::time::Instant::now());
        let h = tokio::spawn(async move { e2.bootstrap_after(S, "jit-held", 400).await });
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        e.update_keyring("jit-held", |kr| kr.set("jit-held", 1, &cl_crypto::encoding::b64(&[9u8; 32]), &to_iso(now_ms() + DAY), None).is_ok()).unwrap();
        h.await.unwrap();
        assert!(t0.elapsed().as_millis() >= 400, "the mint really waited");
        assert_eq!(count(&log, "POST /v1/channels/jit-held/epoch"), 0, "another route delivered the key: nothing minted or recorded");
        assert_eq!(e.held_epochs("jit-held"), vec![1]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_jittered_mint_is_skipped_when_another_device_records_the_epoch_during_the_wait() {
        // The server's registry reads epoch 0 when the sweep planned the mint, and 1 once the wait is over.
        let log = Arc::new(Mutex::new(vec![]));
        let flipped = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let f2 = flipped.clone();
        let e = engine_on(serve(log.clone(), move |m, p| {
            if m == "GET" && p.contains("/epoch") { return (200, format!(r#"{{"epoch":{}}}"#, f2.load(std::sync::atomic::Ordering::SeqCst) as u32)); }
            (200, r#"{"created":true}"#.into())
        }).await);
        gated(&e, "jit-srv", SEND_MESSAGES, 0);
        let (e2, f3) = (e.clone(), flipped.clone());
        let h = tokio::spawn(async move { e2.bootstrap_after(S, "jit-srv", 300).await });
        tokio::time::sleep(std::time::Duration::from_millis(80)).await;
        f3.store(true, std::sync::atomic::Ordering::SeqCst);
        h.await.unwrap();
        assert_eq!(count(&log, "POST /v1/channels/jit-srv/epoch"), 0, "no second epoch-1 key is minted");
        assert!(e.held_epochs("jit-srv").is_empty(), "nothing installed");
        assert_eq!(count(&log, "key-request"), 1, "it asks the holder instead");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn sending_mints_only_for_a_member_the_mint_permission_allows() {
        // Read-only on a never-minted channel: the send waits for a holder (desktop never mints here), files the ask, records nothing.
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log.clone(), epoch_route((200, r#"{"epoch":0}"#), (200, r#"{"created":true}"#))).await);
        gated(&e, "snd-ro", VIEW_CHANNEL, 0);
        let err = e.sending_key(S, "snd-ro").await.unwrap_err();
        assert!(err.contains("waiting for this channel"), "{err}");
        assert_eq!(count(&log, "POST /v1/channels/snd-ro/epoch"), 0, "no epoch recorded");
        assert!(e.held_epochs("snd-ro").is_empty(), "no local key");
        assert_eq!(count(&log, "key-request"), 1, "the ask a holder answers is filed");
        assert!(crate::key_wait::is_marked("snd-ro"));
        // The decision table desktop's canMintChannelKey draws, through the send path.
        for (id, kind, perms, mints) in [("snd-rw", "text", Some(SEND_MESSAGES), true), ("snd-no-send", "text", Some(VIEW_CHANNEL | CONNECT), false),
            ("snd-calls", "huddle", Some(VIEW_CHANNEL | CONNECT), true), ("snd-calls-no", "huddle", Some(SEND_MESSAGES), false), ("snd-unknown", "text", None, true)] {
            let log = Arc::new(Mutex::new(vec![]));
            let e = engine_on(serve(log.clone(), epoch_route((200, r#"{"epoch":0}"#), (200, r#"{"created":true}"#))).await);
            let layout = crate::servers::ServerLayout { channels: vec![crate::servers::Channel { channel_id: id.into(), server_id: S.into(), kind: kind.into(), name: "x".into(),
                my_permissions: perms.map_or("not-a-number".into(), |p| p.to_string()), latest_epoch: 0, ..Default::default() }], ..Default::default() };
            e.cache_put_pub(&format!("server_layout_v1:{S}"), &layout).unwrap();
            assert_eq!(e.sending_key(S, id).await.is_ok(), mints, "{id}");
            assert_eq!(count(&log, &format!("POST /v1/channels/{id}/epoch")), usize::from(mints), "{id}");
        }
        // A channel the layout does not list: the server stays the authority, so the send mints.
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log.clone(), epoch_route((200, r#"{"epoch":0}"#), (200, r#"{"created":true}"#))).await);
        assert_eq!(e.sending_key(S, "snd-unlisted").await, Ok(1));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_keyring_update_is_atomic_across_concurrent_writers() {
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log, |_, _| (200, "{}".into())).await);
        let handles: Vec<_> = (1..=24i64).map(|n| { let e = e.clone(); std::thread::spawn(move || {
            e.update_keyring("atomic", |kr| kr.set("atomic", n, &cl_crypto::encoding::b64(&[n as u8; 32]), &to_iso(now_ms() + DAY), None).is_ok()).unwrap()
        }) }).collect();
        for h in handles { assert!(h.join().unwrap()); }
        assert_eq!(e.held_epochs("atomic").len(), 24, "no epoch lost to an interleaved read-modify-write");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_retired_timer_loop_really_exits_and_a_second_start_leaves_one_of_each() {
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log, |_, _| (200, "{}".into())).await);
        let addr = Arc::as_ptr(&e) as usize;
        fast_engines().lock().unwrap().insert(addr);
        let live = || live_loops().lock().unwrap().get(&addr).copied().unwrap_or(0);
        for _ in 0..2 { e.spawn_retention_timer(); e.spawn_key_serve_timer(); e.spawn_key_check_timer(); e.spawn_periodic_rotation_timer(); }
        // Eight loops were spawned; the second start retired the first four, which exit at their next wake-up.
        for _ in 0..100 { if live() == 4 { break; } tokio::time::sleep(std::time::Duration::from_millis(50)).await; }
        assert_eq!(live(), 4, "a second start() leaves exactly one loop of each timer");
        e.stop();
        for _ in 0..100 { if live() == 0 { break; } tokio::time::sleep(std::time::Duration::from_millis(50)).await; }
        assert_eq!(live(), 0, "stop() retires every loop and each one really exits");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_second_start_leaves_only_the_newest_timer_alive() {
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log, |_, _| (200, "{}".into())).await);
        let (_, first) = e.timer_generation("t");
        assert!(first());
        let (_, second) = e.timer_generation("t");
        assert!(!first() && second(), "the older loop sees the generation move on and exits");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_stale_epoch_409_fetches_the_key_and_retries_instead_of_failing() {
        use crate::send::Outcome;
        let log = Arc::new(Mutex::new(vec![]));
        let route = |m: &str, p: &str| match (m, p) {
            ("POST", p) if p.ends_with("/messages") => (409, r#"{"statusCode":409,"code":"STALE_EPOCH","latest_epoch":2,"message":"stale"}"#.to_owned()),
            ("GET", p) if p.ends_with("/epoch") => (200, r#"{"epoch":2}"#.to_owned()),
            ("GET", p) if p.contains("channel-keys") || p.contains("key-requests") => (200, "[]".to_owned()),
            _ => (200, "{}".to_owned()),
        };
        let e = engine_on(serve(log.clone(), route).await);
        keyed(&e, "stale", SEND_MESSAGES);
        let item = cl_store::repo::OutboxItem { id: "m1".into(), conversation_id: "stale".into(), content_json: r#"{"type":"text","text":"hi","client_msg_id":"m1"}"#.into(), sent_at: "2026-01-01T00:00:00Z".into(), attempts: 0 };
        for i in 1..=STALE_EPOCH_RETRY_CAP {
            let out = e.transmit_channel(S, &item).await;
            assert!(matches!(out, Outcome::Retry(_)), "attempt {i}: a missed rotation is retried, never a red failure");
        }
        assert!(count(&log, "key-request") >= STALE_EPOCH_RETRY_CAP as usize, "each retry asks for the newest key");
        assert!(matches!(e.transmit_channel(S, &item).await, Outcome::Failed(why) if why.contains("newest key")), "capped, with desktop's wording");
    }

    // ── placeholder healing ─────────────────────────────────────────────────────────────

    /// A message row as the API returns it, sealed with `key` at `epoch` by this device's own identity.
    fn api_row(e: &Engine, ch: &str, epoch: u32, key: &[u8; 32], text: &str, cm: &str, sid: &str, at: &str) -> serde_json::Value {
        use cl_crypto::channel::{encrypt_channel_message, ChannelSender};
        let identity = e.identity().unwrap();
        let wire = encrypt_channel_message(key, ch, epoch, &format!(r#"{{"type":"text","text":"{text}","client_msg_id":"{cm}"}}"#),
            ChannelSender { user_id: Some("user-a"), device_id: Some("dev-1") }, &identity).unwrap();
        serde_json::json!({ "id": sid, "kind": "message", "sender_user_id": "user-a", "sender_device_id": "dev-1",
            "sender_identity_pub_b64": cl_crypto::encoding::b64(identity.verifying_key().as_bytes()), "epoch": wire.epoch,
            "nonce_b64": wire.nonce_b64, "ciphertext_b64": wire.ciphertext_b64, "signature_b64": wire.signature_b64, "created_at": at })
    }

    fn thread(e: &Engine, ch: &str) -> Vec<(String, bool)> {
        e.with_store(|s| cl_store::repo::messages(s.conn(), ch, 50)).unwrap().into_iter().map(|m| (m.body_text.unwrap_or_default(), m.placeholder)).collect()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_later_sync_replaces_a_stored_placeholder_with_the_real_row() {
        let key = [5u8; 32];
        let log = Arc::new(Mutex::new(vec![]));
        let rows = Arc::new(Mutex::new(serde_json::json!([])));
        let r2 = rows.clone();
        let port = serve(log, move |m, p| match (m, p) {
            ("GET", p) if p.contains("/messages") => (200, r2.lock().unwrap().to_string()),
            _ => (200, "{}".into()),
        }).await;
        let e = engine_on(port);
        *rows.lock().unwrap() = serde_json::json!([api_row(&e, "heal", 3, &key, "hello", "cm1", "srv1", "2026-01-01T00:00:01Z")]);
        e.sync_channel(S, "heal", None).await.unwrap();
        assert_eq!(thread(&e, "heal"), vec![(String::new(), true)], "no key yet: one placeholder");
        e.update_keyring("heal", |kr| kr.set("heal", 3, &cl_crypto::encoding::b64(&key), &to_iso(now_ms() + DAY), None).is_ok()).unwrap();
        e.sync_channel(S, "heal", None).await.unwrap();
        assert_eq!(thread(&e, "heal"), vec![("hello".to_owned(), false)], "the placeholder is replaced, not kept beside the row");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn installing_a_key_heals_stored_placeholders_by_id_without_another_page_read() {
        let key = [6u8; 32];
        let sid = "11111111-1111-1111-1111-111111111111";
        let log = Arc::new(Mutex::new(vec![]));
        let rows = Arc::new(Mutex::new(serde_json::json!([])));
        let r2 = rows.clone();
        let port = serve(log.clone(), move |m, p| match (m, p) {
            ("GET", p) if p.contains("/messages") => (200, r2.lock().unwrap().to_string()),
            _ => (200, "{}".into()),
        }).await;
        let e = engine_on(port);
        let epoch_row = |epoch: u32, k: &[u8; 32], text: &str, cm: &str, id: &str, at: &str| api_row(&e, "heal2", epoch, k, text, cm, id, at);
        *rows.lock().unwrap() = serde_json::json!([epoch_row(4, &key, "secret", "cm2", sid, "2026-01-01T00:00:02Z")]);
        e.sync_channel(S, "heal2", None).await.unwrap();
        assert_eq!(thread(&e, "heal2"), vec![(String::new(), true)]);
        assert_eq!(e.heal_channel_placeholders(S, "heal2").await.unwrap(), 0, "no key held for epoch 4: nothing to retry yet");
        e.update_keyring("heal2", |kr| kr.set("heal2", 4, &cl_crypto::encoding::b64(&key), &to_iso(now_ms() + DAY), None).is_ok()).unwrap();
        let before = count(&log, "/messages");
        assert_eq!(e.heal_channel_placeholders(S, "heal2").await.unwrap(), 1);
        assert_eq!(thread(&e, "heal2"), vec![("secret".to_owned(), false)], "healed immediately");
        assert_eq!(count(&log, "/messages") - before, 1, "one by-id fetch");
        assert!(log.lock().unwrap().iter().any(|l| l.contains(&format!("ids={sid}"))), "asked for exactly the placeholder's id");
        assert_eq!(e.heal_channel_placeholders(S, "heal2").await.unwrap(), 0, "and nothing is left to retry");
    }

    /// Fault injection: the registry lookup of a brand-new channel fails EXACTLY ONCE (a throttle, a hiccup), then answers
    /// `{epoch:0}`. The first send must go on to mint and register the key: no key-wait mark, no key request, no failure.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_first_send_survives_the_epoch_lookup_failing_once() {
        let seen = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let s2 = seen.clone();
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log.clone(), move |m, p| match (m, p) {
            ("GET", p) if p.ends_with("/epoch") => if s2.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 { (500, "{}".into()) } else { (200, r#"{"epoch":0}"#.into()) },
            ("POST", p) if p.ends_with("/epoch") => (200, r#"{"created":true}"#.into()),
            ("GET", p) if p.ends_with("/recipient-devices") => (200, "[]".into()),
            _ => (200, "{}".into()),
        }).await);
        assert_eq!(e.sending_key(S, "first-once").await, Ok(1), "the retry ladder rides over the one failure and the key is minted");
        assert_eq!(count(&log, "GET /v1/channels/first-once/epoch"), 2, "one failed lookup, one answered");
        assert_eq!(count(&log, "key-request"), 0, "no request nobody can answer");
        assert!(!crate::key_wait::is_marked("first-once"), "and no key-wait state");
        assert_eq!(e.held_epochs("first-once"), vec![1]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_failed_epoch_lookup_is_not_keyed_elsewhere_for_a_first_send() {
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log.clone(), epoch_route((500, "{}"), (200, r#"{"created":true}"#))).await);
        let err = e.sending_key(S, "first-a").await.unwrap_err();
        assert!(err.contains("will retry") && !err.contains("waiting for this channel"), "{err}");
        assert!(!crate::key_wait::is_marked("first-a"), "no key-wait state for an unknown answer");
        assert_eq!(count(&log, "key-request"), 0, "and no key request nobody can answer");
        assert_eq!(count(&log, "GET /v1/channels/first-a/epoch"), 3, "the lookup retried first");
        // A registry that really has epochs does mean keyed elsewhere.
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log.clone(), epoch_route((200, r#"{"epoch":3}"#), (200, "{}"))).await);
        assert!(e.sending_key(S, "first-b").await.unwrap_err().contains("waiting for this channel"));
        assert_eq!(count(&log, "key-request"), 1);
        assert!(crate::key_wait::is_marked("first-b"));
    }
}
