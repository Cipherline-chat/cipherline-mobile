//! The achievements tracker on the engine — desktop `utils/achievements/tracker.ts` + the
//! `AchievementsHost` wiring, minus the DOM. ONE place where local events become progress:
//!
//! | desktop signal            | here                                                   |
//! |---------------------------|--------------------------------------------------------|
//! | `noteMessage(serverId)`   | `send.rs`: the server ACCEPTED a message of yours (not self-notes, not controls) |
//! | `noteVerified(peerId)`    | `identity_watch.rs`: a safety number was verified       |
//! | `signalCall` + 30 s `tick`| the app: `ach_signal_call` / `ach_tick` (LiveKit state lives in the UI layer) |
//! | `signalGame`              | desktop only (game detection) — never called on a phone  |
//!
//! Everything stays on the device. State persists in the encrypted store (`meta`), is shared across
//! the account's own devices only as the E2EE `CLACH1` snapshot (`own_sync/achievements.rs`), and the
//! server only ever receives the set of UNLOCKED ids (`PUT /v1/achievements/me`, add-only) and the set
//! of found egg ids (`POST /v1/profile/eggs`). Unlocks are client-attested and gate NOTHING.
use std::collections::BTreeSet;
use std::sync::Mutex;

use cl_net::api::now_ms;
use cl_net::reqwest::Method;
use serde_json::{json, Value};

use super::catalog::{by_id, satisfied, ACHIEVEMENTS};
use super::eggs::{self, is_egg_id_shape, is_registry_egg, EGG_IDS, MAX_EGG_IDS};
use super::levels::{level_for_points, points_for_level, points_from, MAX_LEVEL};
use super::state::*;
use crate::engine::{Engine, EngineEvent};
use crate::own_sync::OwnSlot;
use cl_store::repo;

/// A sleeping phone must not bank hours: no single tick credits more than this.
pub const MAX_TICK_MS: i64 = 90_000;
/// Counter progress follows the account between devices at most this often (unlocks go at once).
const COUNTER_SYNC_MS: i64 = 30 * 60_000;

const K_STATE: &str = "ach:state";
const K_EGGS: &str = "ach:eggs";
const K_CTX: &str = "ach:ctx";
const K_PENDING: &str = "ach:pending";
const K_ACKED: &str = "ach:acked";
/// Set once this account's existing progress on this phone has been adopted. Until then every unlock
/// the rules find is progress the user ALREADY had (another device, the server, a restore, account age):
/// recorded silently, never toasted.
const K_BASELINED: &str = "ach:baselined";
/// The slot name `OwnDataChanged` carries when achievements / eggs changed.
pub const CHANGED_SLOT: &str = "achievements";

#[derive(Clone, Debug)]
pub struct CallSignal {
    pub id: String,
    /// The media room is connected (not merely ringing / joining).
    pub connected: bool,
    /// People in the call, including you.
    pub people: u64,
    /// You started this call (a voice channel has no host).
    pub is_host: bool,
}

#[derive(Default)]
struct Rt {
    call: Option<CallSignal>,
    session_ms: u64,
    session_id: Option<String>,
    last_tick_at: i64,
    last_counter_dirty: i64,
    tz_offset_min: i64,
}

#[derive(Default)]
pub(crate) struct AchievementsRt {
    inner: Mutex<Rt>,
    /// Serialises every read-modify-write of the persisted state.
    gate: Mutex<()>,
}

impl AchievementsRt {
    /// Another account took over this phone: drop the in-memory call/session runtime.
    pub(crate) fn reset(&self) {
        *self.inner.lock().unwrap() = Rt::default();
    }
}

fn load_json(e: &Engine, key: &str) -> Option<Value> {
    e.meta(key).ok().flatten().and_then(|s| serde_json::from_str(&s).ok())
}
fn save_str(e: &Engine, key: &str, v: &str) {
    let _ = e.with_store(|s| repo::meta_set(s.conn(), key, v));
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EggStore {
    pub found: Vec<String>,
    pub synced: Vec<String>,
    pub tier: u64,
    pub server_count: u64,
}

fn clean_ids(v: Option<&Value>) -> Vec<String> {
    let Some(a) = v.and_then(Value::as_array) else { return vec![] };
    let mut out: Vec<String> = vec![];
    for id in a.iter().filter_map(Value::as_str) {
        if is_egg_id_shape(id) && !out.iter().any(|x| x == id) && out.len() < MAX_EGG_IDS {
            out.push(id.to_owned());
        }
    }
    out
}

impl EggStore {
    fn parse(v: Option<Value>) -> EggStore {
        let v = v.unwrap_or(Value::Null);
        let n = |k: &str| v.get(k).and_then(Value::as_f64).filter(|f| f.is_finite() && *f >= 0.0).map_or(0, |f| f.floor() as u64);
        EggStore { found: clean_ids(v.get("found")), synced: clean_ids(v.get("synced")), tier: n("tier"), server_count: n("serverCount") }
    }
    fn to_json(&self) -> String {
        json!({ "found": self.found, "synced": self.synced, "tier": self.tier, "serverCount": self.server_count }).to_string()
    }
    /// How many found ids are CURRENT registry eggs (a retired id never counts).
    pub fn count(&self) -> u64 {
        self.found.iter().filter(|id| is_registry_egg(id)).count() as u64
    }
    fn unsynced(&self) -> Vec<String> {
        self.found.iter().filter(|id| !self.synced.contains(id)).cloned().collect()
    }
}

impl Engine {
    // ── persisted pieces ─────────────────────────────────────────────────────────────────────

    /// This device's achievements state (sanitized; empty before anything happened).
    pub fn ach_state(&self) -> AchievementsState {
        parse_state(self.meta(K_STATE).ok().flatten().as_deref())
    }
    fn ach_save(&self, s: &AchievementsState) {
        save_str(self, K_STATE, &serde_json::to_string(s).unwrap_or_default());
    }
    pub fn ach_eggs(&self) -> EggStore {
        EggStore::parse(load_json(self, K_EGGS))
    }
    fn ach_save_eggs(&self, s: &EggStore) {
        save_str(self, K_EGGS, &s.to_json());
    }
    pub(crate) fn ach_ctx(&self) -> (Option<i64>, bool) {
        let v = load_json(self, K_CTX).unwrap_or(Value::Null);
        (v.get("created_ms").and_then(Value::as_i64), v.get("profile_custom").and_then(Value::as_bool) == Some(true))
    }
    fn ach_acked(&self) -> BTreeSet<String> {
        load_json(self, K_ACKED).and_then(|v| v.as_array().map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect())).unwrap_or_default()
    }
    fn ach_baselined(&self) -> bool {
        self.meta(K_BASELINED).ok().flatten().is_some()
    }
    fn ach_pending(&self) -> Vec<String> {
        load_json(self, K_PENDING).and_then(|v| v.as_array().map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect())).unwrap_or_default()
    }
    fn ach_save_pending(&self, p: &[String]) {
        save_str(self, K_PENDING, &json!(p).to_string());
    }
    fn ach_totals(&self, s: &AchievementsState, now: i64) -> Totals {
        let (created, custom) = self.ach_ctx();
        compute_totals(s, &TotalsContext { egg_count: self.ach_eggs().count(), account_created_ms: created, profile_custom: custom, now })
    }

    // ── the tracker ──────────────────────────────────────────────────────────────────────────

    /// Re-check every rule; record and queue what is newly satisfied. Never removes. Returns the fresh ids.
    /// `announce = false` records the unlocks without queueing a toast (adopting progress that was earned
    /// before this moment or elsewhere); the fresh ids are still returned so they get published.
    fn ach_evaluate(&self, s: &mut AchievementsState, now: i64, announce: bool) -> Vec<String> {
        let sat = satisfied(&self.ach_totals(s, now));
        let fresh: Vec<String> = sat.into_iter().filter(|id| !s.unlocked.contains_key(*id)).map(str::to_owned).collect();
        if fresh.is_empty() {
            return fresh;
        }
        *s = unlock_ids(std::mem::take(s), &fresh, &month_key(now));
        if !announce {
            return fresh;
        }
        let mut pending = self.ach_pending();
        pending.extend(fresh.iter().cloned());
        self.ach_save_pending(&pending);
        fresh
    }

    /// Apply a pure mutation, evaluate the rules, persist, and announce. `counters` = the change is
    /// counter progress (published at most every 30 min) rather than an unlock/pref (published at once).
    fn ach_commit(&self, now: i64, counters: bool, f: impl FnOnce(AchievementsState) -> AchievementsState) {
        self.ach_commit_ex(now, counters, self.ach_baselined(), f);
    }

    fn ach_commit_ex(&self, now: i64, counters: bool, announce: bool, f: impl FnOnce(AchievementsState) -> AchievementsState) {
        let (changed, fresh) = {
            let _g = self.achievements.gate.lock().unwrap();
            let before = self.ach_state();
            let mut next = f(before.clone());
            let fresh = self.ach_evaluate(&mut next, now, announce);
            if next == before {
                return;
            }
            self.ach_save(&next);
            (true, fresh)
        };
        if changed {
            self.ach_after_change(now, counters && fresh.is_empty());
        }
    }

    fn ach_after_change(&self, now: i64, counters_only: bool) {
        self.emit(EngineEvent::OwnDataChanged(CHANGED_SLOT.into()));
        let publish = {
            let mut rt = self.achievements.inner.lock().unwrap();
            if !counters_only || now - rt.last_counter_dirty >= COUNTER_SYNC_MS {
                rt.last_counter_dirty = now;
                true
            } else {
                false
            }
        };
        if publish {
            self.own_sync_changed(OwnSlot::Achievements);
        }
    }

    fn ach_local_day(&self, now: i64) -> (String, u32) {
        let off = self.achievements.inner.lock().unwrap().tz_offset_min;
        let local = now + off * 60_000;
        (day_key(now, off), (local.rem_euclid(DAY_MS) / 3_600_000) as u32)
    }

    /// The server accepted a message of yours. `server_id` = the server it went to (None for a DM/group).
    pub fn ach_note_message(&self, server_id: Option<&str>) {
        self.ach_note_message_at(server_id, now_ms());
    }
    pub fn ach_note_message_at(&self, server_id: Option<&str>, now: i64) {
        let (Some(dev), true) = (self.device_id(), self.is_signed_in()) else { return };
        let (day, _) = self.ach_local_day(now);
        self.ach_commit(now, true, |s| add_message(s, &dev, server_id, &day));
    }

    /// A safety number was verified with `peer_user_id` (a user id in a set; nothing is sent).
    pub fn ach_note_verified(&self, peer_user_id: &str) {
        self.ach_commit(now_ms(), false, |s| add_verified(s, peer_user_id));
    }

    /// The call / voice-channel lifecycle: credit the time under the OLD signal, then switch.
    pub fn ach_signal_call(&self, next: Option<CallSignal>) {
        self.ach_signal_call_at(next, now_ms());
    }
    pub fn ach_signal_call_at(&self, next: Option<CallSignal>, now: i64) {
        self.ach_tick_at(now);
        let Some(dev) = self.device_id() else { return };
        {
            let mut rt = self.achievements.inner.lock().unwrap();
            let next_id = next.as_ref().filter(|c| c.connected).map(|c| c.id.clone());
            if next_id != rt.session_id {
                rt.session_id = next_id;
                rt.session_ms = 0; // a new (or ended) call restarts "how long"
            }
            rt.call = next.clone();
        }
        if let Some(c) = next.filter(|c| c.connected) {
            self.ach_commit(now, true, |s| note_people(s, &dev, c.people, c.is_host));
        }
    }

    /// Flush elapsed call time (the app calls this every 30 s while a call is up).
    pub fn ach_tick(&self) {
        self.ach_tick_at(now_ms());
    }
    pub fn ach_tick_at(&self, now: i64) {
        let Some(dev) = self.device_id() else { return };
        let credit = {
            let mut rt = self.achievements.inner.lock().unwrap();
            let first = rt.last_tick_at == 0;
            let dt = if first { 0 } else { (now - rt.last_tick_at).clamp(0, MAX_TICK_MS) };
            rt.last_tick_at = now;
            if dt <= 0 {
                None
            } else if let Some(c) = rt.call.clone().filter(|c| c.connected) {
                rt.session_ms += dt as u64;
                Some((dt, c, rt.session_ms))
            } else {
                None
            }
        };
        if let Some((dt, c, session_ms)) = credit {
            let (day, hour) = self.ach_local_day(now);
            self.ach_commit(now, true, |s| add_call_time(s, &dev, &CallTick { dt_ms: dt, people: c.people, is_host: c.is_host, session_ms, hour, day: &day }));
        }
    }

    /// Account facts the rules read but no event carries (creation time, "profile is customized"),
    /// plus the phone's UTC offset (for the local-day streak and the 2-5 am rule). Re-evaluates.
    pub fn ach_set_context(&self, created_ms: Option<i64>, profile_custom: bool, tz_offset_min: i64) {
        // The FIRST call on a signed-in account is the baseline: whatever the rules already find (account
        // age, a customized profile, counters synced in earlier) was earned before, so adopt it silently.
        let announce = self.ach_baselined();
        let old = load_json(self, K_CTX);
        let ctx = json!({ "created_ms": created_ms, "profile_custom": profile_custom });
        if old.as_ref() != Some(&ctx) {
            save_str(self, K_CTX, &ctx.to_string());
        }
        self.achievements.inner.lock().unwrap().tz_offset_min = tz_offset_min.clamp(-14 * 60, 14 * 60);
        if self.device_id().is_none() {
            return; // not registered yet: nothing to baseline against, wait for the next call
        }
        self.ach_commit_ex(now_ms(), false, announce, |s| s);
        if !announce {
            save_str(self, K_BASELINED, "1");
        }
    }

    /// Re-evaluate without a toast: used when progress arrives from elsewhere (restore).
    fn ach_reevaluate_silent(&self) {
        if self.device_id().is_some() {
            self.ach_commit_ex(now_ms(), false, false, |s| s);
        }
    }

    /// Adopt the unlocks the SERVER already holds for this account (earned on another device, or before a
    /// reinstall) so a new phone neither re-earns nor announces them. Silent, add-only, best-effort.
    pub async fn ach_adopt_server(&self) {
        let (Some(uid), true) = (self.user_id(), self.is_signed_in()) else { return };
        let Ok(held) = self.user_achievements(&uid).await else { return };
        let now = now_ms();
        let held: Vec<(String, String)> = held.into_iter().filter(|(id, _)| by_id(id).is_some()).map(|(id, m)| (id, m.unwrap_or_else(|| month_key(now)))).collect();
        if held.is_empty() {
            return;
        }
        let changed = {
            let _g = self.achievements.gate.lock().unwrap();
            let before = self.ach_state();
            let mut next = before.clone();
            for (id, m) in held {
                next.unlocked.entry(id).or_insert(m);
            }
            self.ach_evaluate(&mut next, now, false);
            if next == before {
                false
            } else {
                self.ach_save(&next);
                true
            }
        };
        if changed {
            self.emit(EngineEvent::OwnDataChanged(CHANGED_SLOT.into()));
        }
    }

    /// An egg find / account-age / profile change can satisfy a rule without any tracker event.
    pub fn ach_reevaluate(&self) {
        if self.device_id().is_none() {
            return;
        }
        self.ach_commit(now_ms(), false, |s| s);
    }

    pub fn ach_set_most_played(&self, on: bool) {
        let now = now_ms();
        self.ach_commit(now, false, |s| set_most_played_pref(s, on, now.max(0) as u64));
    }

    /// Adopt a merged snapshot from another device (the slot's `apply`). True when anything changed.
    pub(crate) fn ach_merge_remote(&self, remote: &AchievementsState) -> bool {
        let now = now_ms();
        let (changed, fresh) = {
            let _g = self.achievements.gate.lock().unwrap();
            let local = self.ach_state();
            let mut merged = merge_state(&local, remote);
            if merged == local {
                return false;
            }
            // Synced-in progress was earned elsewhere: adopt it, never toast it.
            let fresh = self.ach_evaluate(&mut merged, now, false);
            self.ach_save(&merged);
            (true, fresh)
        };
        if changed {
            self.emit(EngineEvent::OwnDataChanged(CHANGED_SLOT.into()));
            // A merge that made us unlock something local must reach the others too.
            if !fresh.is_empty() {
                self.own_sync_changed(OwnSlot::Achievements);
            }
        }
        changed
    }

    /// Unlocks nobody has been told about yet (the UI shows ONE toast per gather window, then calls
    /// this to clear them). Anything unlocked while the UI was away is delivered on the next call.
    pub fn ach_take_unlocks(&self) -> Vec<String> {
        let _g = self.achievements.gate.lock().unwrap();
        let p = self.ach_pending();
        if !p.is_empty() {
            self.ach_save_pending(&[]);
        }
        p
    }

    // ── eggs ─────────────────────────────────────────────────────────────────────────────────

    /// An easter egg just fired — remember it (dedupes; never throws). True the first time.
    pub fn ach_record_egg(&self, id: &str) -> bool {
        if !is_egg_id_shape(id) || self.device_id().is_none() {
            return false;
        }
        {
            let _g = self.achievements.gate.lock().unwrap();
            let mut s = self.ach_eggs();
            if s.found.iter().any(|x| x == id) || s.found.len() >= MAX_EGG_IDS {
                return false;
            }
            s.found.push(id.to_owned());
            self.ach_save_eggs(&s);
        }
        self.emit(EngineEvent::OwnDataChanged(CHANGED_SLOT.into()));
        self.ach_reevaluate();
        true
    }

    // ── server mirror (unlocked ids + found eggs; never a counter) ───────────────────────────

    /// `PUT /v1/achievements/me` with the unlocked ids the server does not hold yet, then
    /// `POST /v1/profile/eggs` with the found set when it changed. Best-effort: a failure leaves
    /// everything as it was (the next call retries). Returns `{unlockedPushed, eggTierUp|null}`.
    pub async fn ach_push_now(&self) -> Value {
        let mut out = json!({ "unlockedPushed": 0, "eggTierUp": null });
        if !self.is_signed_in() {
            return out;
        }
        self.ach_adopt_server().await;
        let state = self.ach_state();
        let known: Vec<String> = state.unlocked.keys().filter(|id| by_id(id).is_some()).cloned().collect();
        let mut acked = self.ach_acked();
        if !known.is_empty() && known.iter().any(|id| !acked.contains(id)) {
            let put = |ids: Vec<String>| async move { self.api.request::<Value>(Method::PUT, "/achievements/me", Some(&json!({ "ids": ids })), true).await };
            let mut res = put(known.clone()).await;
            // A server that does not know a newer id rejects the WHOLE set (400): retry once without the starters.
            if let Err(e) = &res {
                let older: Vec<String> = known.iter().filter(|id| !by_id(id).is_some_and(|d| d.starter)).cloned().collect();
                if e.status() == Some(400) && !older.is_empty() && older.len() < known.len() {
                    res = put(older).await;
                }
            }
            if let Ok(v) = res {
                let held: BTreeSet<String> = v.get("unlocked").and_then(Value::as_array).map(|a| a.iter().filter_map(|u| u.get("id").and_then(Value::as_str)).map(str::to_owned).collect()).unwrap_or_default();
                let before = acked.len();
                for id in &known {
                    if held.contains(id) {
                        acked.insert(id.clone());
                    }
                }
                save_str(self, K_ACKED, &json!(acked).to_string());
                out["unlockedPushed"] = json!(acked.len() - before);
            }
        }
        let eggs = self.ach_eggs();
        if !eggs.unsynced().is_empty() {
            if let Ok(v) = self.api.request::<Value>(Method::POST, "/profile/eggs", Some(&json!({ "ids": eggs.found })), true).await {
                let _g = self.achievements.gate.lock().unwrap();
                let mut cur = self.ach_eggs();
                let tier = v.get("tier").and_then(Value::as_u64).unwrap_or(0);
                let count = v.get("count").and_then(Value::as_u64).unwrap_or(0);
                // Celebrate only growth THIS device explains (desktop `explained`).
                if tier > cur.tier && count.saturating_sub(cur.server_count) <= eggs.unsynced().len() as u64 {
                    if let Some(t) = eggs::EGG_TIERS.iter().find(|t| t.tier as u64 == tier) {
                        out["eggTierUp"] = json!({ "tier": t.tier, "name": t.name, "count": count });
                    }
                }
                for id in &eggs.found {
                    if !cur.synced.contains(id) {
                        cur.synced.push(id.clone());
                    }
                }
                cur.tier = tier;
                cur.server_count = count;
                self.ach_save_eggs(&cur);
            }
        }
        out
    }

    // ── the view the UI draws ────────────────────────────────────────────────────────────────

    /// Everything the achievements page and the profile need, as JSON.
    pub fn ach_snapshot(&self) -> Value {
        self.ach_snapshot_at(now_ms())
    }
    pub fn ach_snapshot_at(&self, now: i64) -> Value {
        let s = self.ach_state();
        let t = self.ach_totals(&s, now);
        let eggs = self.ach_eggs();
        let items: Vec<Value> = ACHIEVEMENTS
            .iter()
            .map(|a| {
                let (cur, tgt) = (a.progress)(&t);
                json!({
                    "id": a.id, "name": a.name, "description": a.description, "tier": a.tier.as_str(), "secret": a.secret,
                    "starter": a.starter, "icon": a.icon, "unit": a.unit.as_str(), "desktop_only": a.desktop_only,
                    "current": cur.min(tgt), "target": tgt, "unlocked_month": s.unlocked.get(a.id),
                })
            })
            .collect();
        let unlocked_count = ACHIEVEMENTS.iter().filter(|a| s.unlocked.contains_key(a.id)).count();
        let count = eggs.count();
        let points = points_from(s.unlocked.keys().map(String::as_str), count);
        let level = level_for_points(points);
        let next_tier = eggs::EGG_TIERS.iter().find(|t| count < t.min);
        let tier = eggs::tier_for(count);
        json!({
            "items": items,
            "unlocked_count": unlocked_count,
            "total": ACHIEVEMENTS.len(),
            "points": points,
            "level": level,
            "next_level_points": if level >= MAX_LEVEL { Value::Null } else { json!(points_for_level(level + 1)) },
            "most_played": s.prefs.most_played,
            "eggs": {
                "found": eggs.found, "count": count, "total": EGG_IDS.len(), "server_count": eggs.server_count,
                "tier": tier.map(|t| t.tier), "tier_name": tier.map(|t| t.name),
                "next_tier": next_tier.map(|t| json!({ "tier": t.tier, "name": t.name, "min": t.min })),
            },
        })
    }

    // ── backups (desktop `backupRegistry.ts`: these three keys are INCLUDED, so a restore keeps your progress) ──

    /// The portable kv entries a backup carries: `cipherline_achievements_{uid}` (the state),
    /// `cipherline_egg_progress_{uid}` (eggs found) and `cipherline_level_up_{uid}` (which level was last
    /// celebrated). Values are JSON strings in desktop's shapes; an empty piece is left out.
    pub fn ach_backup_kv(&self) -> Vec<(String, Value)> {
        let mut out = vec![];
        let state = self.ach_state();
        if !is_empty_state(&state) {
            out.push(("cipherline_achievements_{uid}".to_owned(), Value::String(serde_json::to_string(&state).unwrap_or_default())));
        }
        let eggs = self.ach_eggs();
        if !eggs.found.is_empty() {
            out.push(("cipherline_egg_progress_{uid}".to_owned(), Value::String(eggs.to_json())));
        }
        if let Some(uid) = self.user_id() {
            if let Some(rec) = self.meta(&format!("setting:level_up_{uid}")).ok().flatten().filter(|r| !r.is_empty()) {
                out.push(("cipherline_level_up_{uid}".to_owned(), Value::String(rec)));
            }
        }
        out
    }

    /// Merge what a backup carried back in. A restore can only ADD: counters merge per device (max) and
    /// sum across devices, found eggs union, and the celebrated level only ever goes up.
    pub fn ach_backup_restore(&self, kv: &serde_json::Map<String, Value>) {
        let blob = |k: &str| kv.get(k).and_then(Value::as_str).and_then(|s| serde_json::from_str::<Value>(s).ok());
        if let Some(v) = blob("cipherline_achievements_{uid}") {
            self.ach_merge_remote(&sanitize_state(&v, None));
        }
        if let Some(v) = blob("cipherline_egg_progress_{uid}") {
            let theirs = EggStore::parse(Some(v));
            let mut added = false;
            {
                let _g = self.achievements.gate.lock().unwrap();
                let mut mine = self.ach_eggs();
                for id in theirs.found {
                    if !mine.found.contains(&id) && mine.found.len() < MAX_EGG_IDS {
                        mine.found.push(id);
                        added = true;
                    }
                }
                // `synced` is NOT restored: the server is told again, it unions.
                if added {
                    self.ach_save_eggs(&mine);
                }
            }
            if added {
                self.emit(EngineEvent::OwnDataChanged(CHANGED_SLOT.into()));
                self.ach_reevaluate_silent();
            }
        }
        if let (Some(uid), Some(v)) = (self.user_id(), blob("cipherline_level_up_{uid}")) {
            let key = format!("setting:level_up_{uid}");
            let level = |v: &Value| v.get("level").and_then(Value::as_i64).filter(|l| (0..=MAX_LEVEL as i64).contains(l));
            let mine = self.meta(&key).ok().flatten().and_then(|r| serde_json::from_str::<Value>(&r).ok());
            if let Some(theirs) = level(&v) {
                if mine.as_ref().and_then(level).map_or(true, |m| theirs > m) {
                    save_str(self, &key, &json!({ "level": theirs, "big": v.get("big").and_then(Value::as_bool) == Some(true) || mine.as_ref().and_then(|m| m.get("big")).and_then(Value::as_bool) == Some(true) }).to_string());
                }
            }
        }
    }
}
