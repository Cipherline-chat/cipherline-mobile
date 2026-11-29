//! The keyless side of channel-key delivery: asking again, SOON, when nothing arrived (desktop
//! `utils/keyReask.ts`, wired in Dashboard `fileKeyRequest` / `reaskTickRef`).
//!
//! From the moment a request is filed for a channel this device holds NO key for, the device re-checks
//! its server on a short capped schedule: 2.5 s, 6 s, 12 s, 30 s after arming, then every 30 s until
//! 5 minutes have passed. Each check pulls first (installs anything already waiting), then
//!  * every wanted channel holds the newest epoch the API named when it was asked  -> `Done`;
//!  * one of them got its newest epoch since the last check (a holder is delivering)  -> ask nobody
//!    (`Waiting`: history landing does not count, only the NEWEST epoch);
//!  * otherwise -> re-ask a few of the channels still short (the open one first, then the least
//!    recently asked), within the account-wide budget.
//!
//! Bounds (why this cannot become a storm): only channels this device held NO key for when it asked
//! are targets (a long-time member's stale channel never is); at most 6 re-asks per server per check;
//! every re-ask passes the shared ask ledger (60 s dedup is replaced here by desktop's 2 s minimum
//! gap, but the 10-minute cool-off after repeated install failures and the 30-asks-a-minute budget
//! still apply); a channel asked by any path in the last 2 s is skipped; a window that ends
//! unsatisfied is not re-opened for 10 minutes; one loop per armed server, ended by `stop()`.
//!
//! The decisions are pure and clock-injected (tested below); the engine glue is at the bottom.
use std::collections::HashMap;

use cl_net::api::now_ms;

use crate::engine::Engine;
use crate::key_pacing::AskVerdict;

/// Check times, measured from when the schedule was armed (the first request).
pub const REASK_AT_MS: [i64; 4] = [2_500, 6_000, 12_000, 30_000];
/// After the last fixed check, every this often...
pub const REASK_STEADY_MS: i64 = 30_000;
/// ...until this long after arming (the 75 s retry timer / fallback rotation take over after).
pub const REASK_WINDOW_MS: i64 = 5 * 60_000;
/// A window that ran out without keys is not re-opened for this long.
pub const REASK_REARM_AFTER_MS: i64 = 10 * 60_000;
pub const REASK_MAX_PER_TICK: usize = 6;
/// A channel asked by any path within this long is skipped.
pub const REASK_MIN_GAP_MS: i64 = 2_000;
/// Spacing between the re-ask POSTs of one check.
pub const REASK_SPACING_MS: u64 = 150;

/// battery-3: while the app is not on screen only the four fixed checks (2.5 s, 6 s, 12 s, 30 s: the part that fits the wake's own window) run;
/// the steady every-30-s tail waits for the foreground, which pulls keys and asks again (`catch_up_skipped_sweeps`). A background process
/// that keeps one radio wake-up every 30 s for 5 minutes after EVERY wake, for as long as one channel has no key, is the cost this removes.
pub fn background_tail_skipped(step: usize, backgrounded: bool) -> bool { backgrounded && step >= REASK_AT_MS.len() }

/// Offset (from arming) of check number `step`.
pub fn offset_of(step: usize) -> i64 {
    if step < REASK_AT_MS.len() { REASK_AT_MS[step] } else { REASK_AT_MS[REASK_AT_MS.len() - 1] + (step - REASK_AT_MS.len() + 1) as i64 * REASK_STEADY_MS }
}

/// Which still-unsatisfied channels to re-ask now (desktop `planReask`).
pub fn plan_reask(now: i64, missing: &[String], progressed: bool, active: Option<&str>, last_asked: &dyn Fn(&str) -> Option<i64>, budget_available: usize) -> Vec<String> {
    if progressed || missing.is_empty() { return vec![]; }
    let mut eligible: Vec<&String> = missing.iter().filter(|c| now - last_asked(c).unwrap_or(0) >= REASK_MIN_GAP_MS).collect();
    eligible.sort_by(|a, b| {
        let (aa, ba) = (Some(a.as_str()) == active, Some(b.as_str()) == active);
        ba.cmp(&aa).then(last_asked(a).unwrap_or(0).cmp(&last_asked(b).unwrap_or(0)))
    });
    eligible.into_iter().take(REASK_MAX_PER_TICK.min(budget_available)).cloned().collect()
}

/// Channels asked for while keyless, with the newest epoch the API named for each.
#[derive(Default)]
pub struct Targets { by_channel: HashMap<String, (String, u32)> }
impl Targets {
    pub fn add(&mut self, server: &str, channel: &str, latest: u32) {
        let e = self.by_channel.entry(channel.to_owned()).or_insert_with(|| (server.to_owned(), 0));
        e.0 = server.to_owned();
        e.1 = e.1.max(latest);
    }
    pub fn for_server(&self, server: &str) -> Vec<String> {
        let mut v: Vec<String> = self.by_channel.iter().filter(|(_, t)| t.0 == server).map(|(c, _)| c.clone()).collect();
        v.sort();
        v
    }
    pub fn latest_of(&self, channel: &str) -> Option<u32> { self.by_channel.get(channel).map(|t| t.1) }
    pub fn delete(&mut self, channel: &str) { self.by_channel.remove(channel); }
    pub fn clear_server(&mut self, server: &str) { self.by_channel.retain(|_, t| t.0 != server); }
    pub fn clear(&mut self) { self.by_channel.clear(); }
    pub fn len(&self) -> usize { self.by_channel.len() }
    /// (channel, server, newest epoch the API named) for every target, sorted.
    pub fn all(&self) -> Vec<(String, String, u32)> { let mut v: Vec<_> = self.by_channel.iter().map(|(c, t)| (c.clone(), t.0.clone(), t.1)).collect(); v.sort(); v }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TickResult { Done, Waiting, Reasked }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arm { /// A new schedule; the caller starts its loop with this generation.
    Started(u64), Already, /// A window that ran out is closed for 10 minutes.
    Blocked }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next { Wait(i64), Exhausted, Disarmed }

struct Armed { armed_at: i64, step: usize, gen: u64 }

/// One capped re-check schedule per server (desktop `KeyReaskScheduler`, minus the timers: the engine
/// glue owns those and asks this for the delay).
#[derive(Default)]
pub struct Scheduler { armed: HashMap<String, Armed>, exhausted_at: HashMap<String, i64>, next_gen: u64 }
impl Scheduler {
    pub fn is_armed(&self, server: &str) -> bool { self.armed.contains_key(server) }
    pub fn arm(&mut self, server: &str, now: i64) -> Arm {
        if self.armed.contains_key(server) { return Arm::Already; }
        if self.exhausted_at.get(server).is_some_and(|t| now - *t < REASK_REARM_AFTER_MS) { return Arm::Blocked; }
        self.next_gen += 1;
        self.armed.insert(server.to_owned(), Armed { armed_at: now, step: 0, gen: self.next_gen });
        Arm::Started(self.next_gen)
    }
    /// How long until the next check of generation `gen`; a check past the window ends the schedule.
    /// `div` scales every offset and the window (1 in production; tests compress the 5 minutes).
    pub fn next(&mut self, server: &str, gen: u64, now: i64, div: i64) -> Next {
        let Some(a) = self.armed.get(server).filter(|a| a.gen == gen) else { return Next::Disarmed };
        let off = offset_of(a.step) / div.max(1);
        if off > REASK_WINDOW_MS / div.max(1) {
            self.armed.remove(server);
            self.exhausted_at.insert(server.to_owned(), now);
            return Next::Exhausted;
        }
        Next::Wait((a.armed_at + off - now).max(0))
    }
    /// A check ran. `Done` ends the schedule cleanly; anything else moves to the next step.
    pub fn after_check(&mut self, server: &str, gen: u64, r: TickResult) {
        let Some(a) = self.armed.get_mut(server).filter(|a| a.gen == gen) else { return };
        if r == TickResult::Done { self.armed.remove(server); self.exhausted_at.remove(server); } else { a.step += 1; }
    }
    /// End generation `gen`'s window now, exactly as running out of window does (closed for [`REASK_REARM_AFTER_MS`]). The step the loop is about to
    /// wait for is `step`; the app calls this for the steady every-30-s part when it is not on screen.
    pub fn close_early(&mut self, server: &str, gen: u64, now: i64) -> bool {
        if !self.armed.get(server).is_some_and(|a| a.gen == gen) { return false; }
        self.armed.remove(server);
        self.exhausted_at.insert(server.to_owned(), now);
        true
    }
    /// The step the next check of `gen` would be, if it is still the current generation.
    pub fn step_of(&self, server: &str, gen: u64) -> Option<usize> { self.armed.get(server).filter(|a| a.gen == gen).map(|a| a.step) }
    pub fn still_armed(&self, server: &str, gen: u64) -> bool { self.armed.get(server).is_some_and(|a| a.gen == gen) }
    pub fn disarm_all(&mut self) { self.armed.clear(); self.exhausted_at.clear(); }
}

/// Targets + schedule of one engine. `time_div` divides every wait (a test cannot sit through 5 minutes).
pub struct Reask { pub targets: Targets, pub sched: Scheduler, pub time_div: i64 }
impl Default for Reask { fn default() -> Self { Reask { targets: Targets::default(), sched: Scheduler::default(), time_div: 1 } } }

// ── engine glue ─────────────────────────────────────────────────────────────────────────

impl Engine {
    /// A key request was filed (or failed) for a channel this device holds NO key for: make it a re-ask
    /// target and make sure its server's schedule runs. `latest` is the newest epoch the API named
    /// (1 when the answer named none: any key then satisfies it).
    pub(crate) fn reask_arm(&self, server_id: &str, channel_id: &str, latest: u32) {
        let started = {
            let p = self.pacing();
            let mut g = p.lock().unwrap_or_else(|e| e.into_inner());
            match g.reask.sched.arm(server_id, now_ms()) {
                Arm::Blocked => return,
                Arm::Already => { g.reask.targets.add(server_id, channel_id, latest); None }
                Arm::Started(gen) => { g.reask.targets.add(server_id, channel_id, latest); Some(gen) }
            }
        };
        if let Some(gen) = started { self.spawn_reask_loop(server_id.to_owned(), gen); }
    }

    /// `stop()` / sign-out: nothing keeps re-asking for the previous session.
    pub(crate) fn reask_reset(&self) {
        let p = self.pacing();
        let mut g = p.lock().unwrap_or_else(|e| e.into_inner());
        g.reask.sched.disarm_all();
        g.reask.targets.clear();
    }

    #[cfg(test)]
    pub(crate) fn reask_state(&self) -> (usize, bool) {
        let p = self.pacing();
        let g = p.lock().unwrap_or_else(|e| e.into_inner());
        (g.reask.targets.len(), g.reask.sched.armed.values().next().is_some())
    }

    fn spawn_reask_loop(&self, server_id: String, gen: u64) {
        let me = self.me.clone();
        tokio::spawn(async move {
            loop {
                let Some(e) = me.upgrade() else { break };
                let (next, _div) = { let p = e.pacing(); let mut g = p.lock().unwrap_or_else(|x| x.into_inner()); let d = g.reask.time_div.max(1); (g.reask.sched.next(&server_id, gen, now_ms(), d), d) };
                match next {
                    Next::Disarmed => break,
                    Next::Exhausted => { e.reask_exhausted(&server_id); break; }
                    Next::Wait(_) if e.bg_reask_tail_skipped(&server_id, gen) => { e.reask_exhausted(&server_id); break; }
                    Next::Wait(ms) => {
                        drop(e); // do not keep the engine alive while asleep
                        tokio::time::sleep(std::time::Duration::from_millis(ms as u64)).await;
                    }
                }
                let Some(e) = me.upgrade() else { break };
                if !e.pacing().lock().unwrap_or_else(|x| x.into_inner()).reask.sched.still_armed(&server_id, gen) { break; }
                if !e.is_signed_in() { break; }
                let r = e.reask_tick(&server_id).await;
                e.pacing().lock().unwrap_or_else(|x| x.into_inner()).reask.sched.after_check(&server_id, gen, r);
                if r == TickResult::Done { break; }
            }
        });
    }

    /// battery-3: the next check is in the steady tail and the app is not on screen: close the window as if it had run out (the foreground makes it up).
    fn bg_reask_tail_skipped(&self, server_id: &str, gen: u64) -> bool {
        use std::sync::atomic::Ordering::Relaxed;
        if !self.bg_gate.load(Relaxed) || !self.in_background.load(Relaxed) { return false }
        let p = self.pacing();
        let mut g = p.lock().unwrap_or_else(|x| x.into_inner());
        let Some(step) = g.reask.sched.step_of(server_id, gen) else { return false };
        if !background_tail_skipped(step, true) { return false }
        let closed = g.reask.sched.close_early(server_id, gen, now_ms());
        if closed { self.bg_sweeps_skipped.store(true, Relaxed); }
        closed
    }

    /// The window ran out unsatisfied: stop tracking the server's channels (and lift the pane's widened rule).
    fn reask_exhausted(&self, server_id: &str) {
        let wanted = {
            let p = self.pacing();
            let mut g = p.lock().unwrap_or_else(|x| x.into_inner());
            let w = g.reask.targets.for_server(server_id);
            g.reask.targets.clear_server(server_id);
            w
        };
        for c in wanted { crate::key_wait_pane::note_newest_key_pending(&c, false); }
    }

    /// One check of a server (desktop `runReaskTick`): pull, drop what now holds its newest epoch, and
    /// only if nothing arrived since the last check re-ask a few of the rest.
    pub(crate) async fn reask_tick(&self, server_id: &str) -> TickResult {
        // phone-battery-keys: the server (or the link) just said "not now" to a key / count request: this check makes none and the
        // ladder moves on (its next step is later than the block for all but the first rungs).
        if self.cooldown_remaining_ms() > 0 { return TickResult::Waiting; }
        let _ = self.pull_channel_keys(server_id).await;
        let wanted = { let p = self.pacing(); let g = p.lock().unwrap_or_else(|x| x.into_inner()); g.reask.targets.for_server(server_id) };
        let mut missing: Vec<String> = Vec::new();
        let mut satisfied = 0usize;
        for cid in wanted {
            let need = { let p = self.pacing(); let g = p.lock().unwrap_or_else(|x| x.into_inner()); g.reask.targets.latest_of(&cid).unwrap_or(1) };
            if self.keyring(&cid).latest_epoch(&cid).is_some_and(|h| h >= need) {
                self.pacing().lock().unwrap_or_else(|x| x.into_inner()).reask.targets.delete(&cid);
                crate::key_wait_pane::note_newest_key_pending(&cid, false);
                satisfied += 1;
            } else { missing.push(cid); }
        }
        if missing.is_empty() { return TickResult::Done; }
        let now = now_ms();
        let want = {
            let p = self.pacing();
            let g = p.lock().unwrap_or_else(|x| x.into_inner());
            let last = |c: &str| g.asks_last_ask(c);
            plan_reask(now, &missing, satisfied > 0, crate::key_wait_pane::active_channel().as_deref(), &last, g.asks_budget_available(now))
        };
        if want.is_empty() { return TickResult::Waiting; }
        for (i, cid) in want.iter().enumerate() {
            if i > 0 { tokio::time::sleep(std::time::Duration::from_millis(REASK_SPACING_MS)).await; }
            let _ = self.file_key_request(server_id, cid, &[], AskMode::Reask).await;
        }
        TickResult::Reasked
    }
}

/// How strictly a key request is held to the ask ledger.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AskMode {
    /// The ordinary callers: 60 s dedup, cool-off, budget.
    Normal,
    /// A person pressing "Ask again" and a few bounded callers: past the dedup and the cool-off, still in the budget.
    Force,
    /// The re-ask schedule: past the 60 s dedup (its own 2 s minimum gap was applied by the plan), but the
    /// cool-off and the budget still hold.
    Reask,
}

impl AskMode {
    pub(crate) fn verdict(self, l: &mut crate::key_pacing::AskLedger, channel: &str, now: i64) -> AskVerdict {
        match self { AskMode::Normal => l.check(channel, now, false), AskMode::Force => l.check(channel, now, true), AskMode::Reask => l.check_reask(channel, now) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> { v.iter().map(|x| x.to_string()).collect() }

    #[test]
    fn the_ladder_is_desktops_2_5_6_12_30_then_every_30s_for_5_minutes() {
        let offs: Vec<i64> = (0..14).map(offset_of).collect();
        assert_eq!(&offs[..6], &[2_500, 6_000, 12_000, 30_000, 60_000, 90_000]);
        let in_window = offs.iter().filter(|o| **o <= REASK_WINDOW_MS).count();
        assert_eq!(in_window, 13, "four fixed checks, then every 30 s up to and including the 5-minute mark");
        assert_eq!(*offs.last().unwrap(), 30_000 + 10 * 30_000);
    }

    #[test]
    fn the_schedule_runs_the_ladder_ends_after_the_window_and_stays_closed_for_ten_minutes() {
        let mut sc = Scheduler::default();
        let t0 = 1_000_000;
        let Arm::Started(g) = sc.arm("s", t0) else { panic!() };
        assert_eq!(sc.arm("s", t0 + 1), Arm::Already, "arming an armed server is a no-op");
        assert_eq!(sc.next("s", g, t0, 1), Next::Wait(2_500));
        sc.after_check("s", g, TickResult::Waiting);
        assert_eq!(sc.next("s", g, t0 + 2_600, 1), Next::Wait(3_400), "measured from arming, not from the last check");
        let mut n = 1;
        loop {
            sc.after_check("s", g, TickResult::Reasked);
            n += 1;
            if let Next::Exhausted = sc.next("s", g, t0 + 301_000, 1) { break; }
            assert!(n < 40);
        }
        assert!(n >= 13 && n <= 15, "{n} checks inside the window");
        assert_eq!(sc.arm("s", t0 + 302_000), Arm::Blocked, "a window that ran out is closed");
        assert_eq!(sc.arm("s", t0 + 301_000 + REASK_REARM_AFTER_MS - 1), Arm::Blocked);
        assert!(matches!(sc.arm("s", t0 + 301_000 + REASK_REARM_AFTER_MS), Arm::Started(_)), "re-armable after 10 minutes");
    }

    #[test]
    fn off_screen_only_the_four_fixed_checks_run_and_the_window_closes_like_an_exhausted_one() {
        for step in 0..REASK_AT_MS.len() { assert!(!background_tail_skipped(step, true), "check {step} still runs in the background"); }
        for step in REASK_AT_MS.len()..14 { assert!(background_tail_skipped(step, true), "check {step} waits for the foreground"); assert!(!background_tail_skipped(step, false), "on screen: the whole ladder"); }
        let mut sc = Scheduler::default();
        let t0 = 5_000_000;
        let Arm::Started(g) = sc.arm("s", t0) else { panic!() };
        for _ in 0..REASK_AT_MS.len() { sc.after_check("s", g, TickResult::Reasked); }
        assert_eq!(sc.step_of("s", g), Some(REASK_AT_MS.len()));
        assert!(sc.close_early("s", g, t0 + 31_000));
        assert!(!sc.is_armed("s"));
        assert_eq!(sc.arm("s", t0 + 32_000), Arm::Blocked, "closed for ten minutes, like a window that ran out");
        assert!(matches!(sc.arm("s", t0 + 31_000 + REASK_REARM_AFTER_MS), Arm::Started(_)));
        assert!(!sc.close_early("s", g, t0), "an old generation cannot close the new window");
    }

    #[test]
    fn done_ends_the_schedule_and_forgets_the_closed_window() {
        let mut sc = Scheduler::default();
        let Arm::Started(g) = sc.arm("s", 0) else { panic!() };
        sc.after_check("s", g, TickResult::Done);
        assert!(!sc.is_armed("s"));
        assert!(matches!(sc.arm("s", 1), Arm::Started(_)), "a satisfied schedule can arm again at once");
        assert_eq!(sc.next("s", g, 5, 1), Next::Disarmed, "an old loop sees it is no longer the current one");
    }

    #[test]
    fn the_plan_asks_the_open_channel_first_then_the_least_recently_asked_within_the_caps() {
        let last = |c: &str| match c { "a" => Some(900_000), "b" => Some(100_000), _ => None };
        let now = 1_000_000;
        assert_eq!(plan_reask(now, &s(&["a", "b", "c"]), false, None, &last, 30), s(&["c", "b", "a"]), "never-asked first, then oldest");
        assert_eq!(plan_reask(now, &s(&["a", "b", "c"]), false, Some("a"), &last, 30), s(&["a", "c", "b"]), "the open channel leads");
        assert!(plan_reask(now, &s(&["a", "b"]), true, None, &last, 30).is_empty(), "a holder is delivering: ask nobody");
        assert!(plan_reask(now, &[], false, None, &last, 30).is_empty());
        let last = |c: &str| if c == "a" { Some(now - 1_000) } else { None };
        assert_eq!(plan_reask(now, &s(&["a", "b"]), false, None, &last, 30), s(&["b"]), "asked 1 s ago: skipped (2 s minimum gap)");
        let many: Vec<String> = (0..20).map(|i| format!("c{i}")).collect();
        assert_eq!(plan_reask(now, &many, false, None, &|_| None, 30).len(), REASK_MAX_PER_TICK, "at most 6 a check");
        assert_eq!(plan_reask(now, &many, false, None, &|_| None, 2).len(), 2, "and no more than the budget has left");
        assert!(plan_reask(now, &many, false, None, &|_| None, 0).is_empty());
    }

    #[test]
    fn targets_keep_the_newest_named_epoch_and_clear_per_server() {
        let mut t = Targets::default();
        t.add("s1", "c1", 3);
        t.add("s1", "c1", 2);
        t.add("s2", "c2", 1);
        assert_eq!(t.latest_of("c1"), Some(3), "never lowered");
        assert_eq!(t.for_server("s1"), s(&["c1"]));
        t.clear_server("s1");
        assert!(t.latest_of("c1").is_none() && t.latest_of("c2").is_some());
        t.clear();
        assert_eq!(t.len(), 0);
    }

    // ── against a faked API ──────────────────────────────────────────────────────────────

    use crate::key_pacing::tests::{engine_on, serve};
    use std::sync::{Arc, Mutex};

    fn count(log: &Arc<Mutex<Vec<String>>>, needle: &str) -> usize { log.lock().unwrap().iter().filter(|l| l.contains(needle)).count() }
    fn named(latest: u64) -> impl Fn(&str, &str, usize) -> (u16, String) + Send + Sync + 'static {
        move |m, p, _| match (m, p) {
            ("POST", p) if p.ends_with("/key-request") => (200, format!(r#"{{"ok":true,"latest_epoch":{latest}}}"#)),
            ("GET", p) if p.contains("channel-keys/pending") => (200, "[]".into()),
            _ => (200, "{}".into()),
        }
    }
    fn hold(e: &Engine, channel: &str, epoch: i64) {
        e.update_keyring(channel, |kr| kr.set(channel, epoch, &cl_crypto::encoding::b64(&[7u8; 32]), &cl_crypto::time::to_iso(now_ms() + 86_400_000), None).unwrap()).unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_request_filed_without_any_key_arms_the_schedule_but_a_keyed_or_unminted_channel_does_not() {
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log.clone(), named(3)).await);
        e.request_channel_keys("s", "keyless", &[]).await.unwrap();
        assert_eq!(e.reask_state(), (1, true), "asked while holding nothing: a target, and its server's schedule runs");
        hold(&e, "keyed", 2);
        e.request_channel_keys("s", "keyed", &[3]).await.unwrap();
        assert_eq!(e.reask_state().0, 1, "a long-time member's stale channel is never a target (the 2026-10-07 storm)");
        let log0 = Arc::new(Mutex::new(vec![]));
        let e0 = engine_on(serve(log0.clone(), named(0)).await);
        e0.request_channel_keys("s", "unminted", &[]).await.unwrap();
        assert_eq!(e0.reask_state(), (0, false), "latest_epoch 0: nobody ever minted a key, nothing to wait for");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_failed_request_still_arms_so_the_next_try_is_seconds_away() {
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log.clone(), |_, p, _| if p.ends_with("/key-request") { (500, "{}".into()) } else { (200, "[]".into()) }).await);
        assert!(e.request_channel_keys("s", "c", &[]).await.is_err());
        assert_eq!(e.reask_state(), (1, true));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_batched_ask_arms_each_keyless_channel_with_the_epoch_the_api_named() {
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log.clone(), |m, p, _| match (m, p) {
            ("POST", p) if p.ends_with("/key-requests") => (200, r#"{"ok":true,"results":[{"channel_id":"a","latest_epoch":4},{"channel_id":"b","latest_epoch":0}]}"#.into()),
            _ => (200, "{}".into()),
        }).await);
        hold(&e, "c", 1);
        let asks: Vec<(String, Vec<u32>)> = ["a", "b", "c"].iter().map(|c| (c.to_string(), vec![])).collect();
        e.request_keys_batch("s", &asks, false).await.unwrap();
        let (n, armed) = e.reask_state();
        assert!(armed && n == 1, "a (needs epoch 4) is a target; b has no key minted; c is already keyed");
        let p = e.pacing(); let g = p.lock().unwrap();
        assert_eq!(g.reask.targets.latest_of("a"), Some(4));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_check_reasks_a_few_channels_then_waits_and_a_key_ends_it() {
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log.clone(), named(2)).await);
        // 12 channels this device holds nothing for, none asked yet (so the 2 s minimum gap does not bite).
        { let p = e.pacing(); let mut g = p.lock().unwrap(); for i in 0..12 { g.reask.targets.add("s", &format!("c{i:02}"), 2); } }
        assert_eq!(e.reask_tick("s").await, TickResult::Reasked);
        assert_eq!(count(&log, "POST /v1/servers/s/channels/"), REASK_MAX_PER_TICK, "at most 6 re-asks in one check");
        assert_eq!(count(&log, "channel-keys/pending"), 1, "each check pulls first");
        assert_eq!(e.reask_tick("s").await, TickResult::Reasked);
        assert_eq!(count(&log, "POST /v1/servers/s/channels/"), 12, "the next check takes the other six");
        assert_eq!(e.reask_tick("s").await, TickResult::Waiting, "all asked a moment ago: nothing more, no storm");
        assert_eq!(count(&log, "POST /v1/servers/s/channels/"), 12);
        // One channel's newest epoch lands: that is progress, so nobody else is asked even after the gap...
        hold(&e, "c00", 2);
        assert_eq!(e.reask_tick("s").await, TickResult::Waiting);
        assert_eq!(e.reask_state().0, 11, "the satisfied target is dropped");
        // ...and when every target is satisfied the schedule is done.
        for i in 1..12 { hold(&e, &format!("c{i:02}"), 2); }
        assert_eq!(e.reask_tick("s").await, TickResult::Done);
        assert_eq!(e.reask_state().0, 0);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn history_landing_is_not_progress_only_the_newest_epoch_is() {
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log.clone(), named(5)).await);
        { let p = e.pacing(); let mut g = p.lock().unwrap(); g.reask.targets.add("s", "c", 5); }
        hold(&e, "c", 3); // an older epoch arrived, the newest (5) did not
        assert_eq!(e.reask_tick("s").await, TickResult::Reasked, "still short of its newest epoch: ask again");
        assert_eq!(count(&log, "channels/c/key-request"), 1);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_cooling_off_channel_is_never_re_asked_by_the_schedule() {
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log.clone(), named(2)).await);
        { let p = e.pacing(); let mut g = p.lock().unwrap(); g.reask.targets.add("s", "c", 2); }
        for _ in 0..3 { e.asks().note_install_failure("c", 2, now_ms()); }
        e.reask_tick("s").await;
        assert_eq!(count(&log, "key-request"), 0, "three failed installs: the ask ledger's cool-off holds, nothing is sent");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_budget_caps_re_asks_account_wide() {
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log.clone(), named(2)).await);
        { let p = e.pacing(); let mut g = p.lock().unwrap(); for i in 0..4 { g.reask.targets.add("s", &format!("c{i}"), 2); } }
        for i in 0..28 { e.asks().note_ask(&format!("other{i}"), now_ms()); } // 28 of the 30 asks a minute are spent
        assert_eq!(e.reask_tick("s").await, TickResult::Reasked);
        assert_eq!(count(&log, "POST /v1/servers/s/channels/"), 2, "only what the budget has left");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_loop_follows_the_ladder_stops_when_the_key_lands_and_stop_ends_it() {
        // Timing asserts are LOWER bounds only (a loaded box may be late, never early) and every "eventually" polls.
        let times = Arc::new(Mutex::new(Vec::<std::time::Instant>::new()));
        let t2 = times.clone();
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log.clone(), move |m, p, _| {
            if m == "GET" && p.contains("channel-keys/pending") { t2.lock().unwrap().push(std::time::Instant::now()); }
            if m == "POST" && p.ends_with("/key-request") { return (200, r#"{"ok":true,"latest_epoch":2}"#.into()); }
            (200, if p.contains("channel-keys/pending") { "[]".into() } else { "{}".into() })
        }).await);
        e.pacing().lock().unwrap().reask.time_div = 20; // 2.5 s -> 125 ms, 6 s -> 300 ms, 12 s -> 600 ms, 30 s -> 1.5 s
        let t0 = std::time::Instant::now();
        e.request_channel_keys("s", "c", &[]).await.unwrap();
        for _ in 0..200 { if times.lock().unwrap().len() >= 3 { break; } tokio::time::sleep(std::time::Duration::from_millis(50)).await; }
        let seen: Vec<u128> = times.lock().unwrap().iter().map(|t| t.duration_since(t0).as_millis()).collect();
        assert!(seen.len() >= 3, "{seen:?}");
        assert!(seen[0] >= 120 && seen[1] >= 295 && seen[2] >= 595, "never earlier than the ladder: {seen:?}");
        hold(&e, "c", 2); // the key lands: the next check finds it and ends the schedule
        for _ in 0..200 { if e.reask_state() == (0, false) { break; } tokio::time::sleep(std::time::Duration::from_millis(50)).await; }
        assert_eq!(e.reask_state(), (0, false), "satisfied: schedule and target gone");
        // stop() ends a running schedule: after any in-flight check settles, no more checks come.
        e.request_channel_keys_forced("s", "c2", &[]).await.unwrap();
        assert!(e.reask_state().1);
        e.stop();
        assert_eq!(e.reask_state(), (0, false));
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        let n = times.lock().unwrap().len();
        tokio::time::sleep(std::time::Duration::from_millis(900)).await;
        assert_eq!(times.lock().unwrap().len(), n, "a stopped engine runs no more checks");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_failed_ask_spends_a_try_arms_unless_the_refusal_is_permanent_and_a_throttle_holds_the_channel() {
        // Batch route, server error: every keyless channel is a target (the lost ask is retried at 2.5 s) and each spent a try.
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log.clone(), |_, p, _| if p.ends_with("/key-requests") { (500, "{}".into()) } else { (200, "{}".into()) }).await);
        let asks: Vec<(String, Vec<u32>)> = (0..3).map(|i| (format!("f{i}"), vec![])).collect();
        assert!(e.request_keys_batch("s", &asks, false).await.is_err());
        assert_eq!(e.reask_state(), (3, true), "a failed batch ask arms the re-ask for every keyless channel");
        assert_eq!(e.asks().check("f0", now_ms(), false), AskVerdict::Deduped, "and the failed ask counted as a try");
        // A permanent refusal (403) is not retried by the schedule.
        let e2 = engine_on(serve(Arc::new(Mutex::new(vec![])), |_, p, _| if p.contains("key-request") { (403, "{}".into()) } else { (200, "{}".into()) }).await);
        assert!(e2.request_channel_keys("s", "g", &[]).await.is_err());
        assert_eq!(e2.reask_state(), (0, false), "a 4xx other than a throttle is final");
        // A throttle's Retry-After holds the channel against the schedule.
        let mut l = crate::key_pacing::AskLedger::default();
        l.note_failed_ask("h", 1_000, Some(20_000));
        assert_eq!(l.check_reask("h", 1_000 + 19_000), AskVerdict::CoolingOff);
        assert_eq!(l.check_reask("h", 1_000 + 20_001), AskVerdict::Go);
    }
}
