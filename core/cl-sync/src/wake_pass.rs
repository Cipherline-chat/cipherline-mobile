//! wake-cost: the push-wake pass, rebuilt to ask only what a notification needs.
//!
//! A wake is a content-free "come and pull". The phone does not know WHICH server or chat woke it, so it has to look everywhere, and
//! until now "everywhere" meant, per wake: every server's categories + channels + unread + dividers (4 requests), the page of every
//! counted channel (the newest 100 rows, decrypted again), one `/unread` verification per channel, the read states and the friends.
//! This pass makes the same decisions with far less:
//!
//! * DMs: `GET /messages/pull` (unchanged), and the read cursors only when something was pulled (or every few minutes, to take
//!   down banners read elsewhere).
//! * Servers: ONE request for the counts of every server (`GET /unread`, feature-detected; today's API answers a 404 and the pass falls back to
//!   one `GET /servers/:id/unread` per server). No categories / channels / dividers: the cached layout is used unless the counts name a
//!   channel it does not know (then that one server's layout is read once) or it is older than [`LAYOUT_MAX_AGE_MS`] (the foreground
//!   refreshes it; a wake does not need names of categories).
//! * A counted channel is read with a DELTA page (`after_id=<cursor>`), not the newest 100 rows again. The cursor is the newest row of the last
//!   complete page, minus a 10 s overlap (a row that committed late is fetched again, never skipped) — see [`Engine::wake_cursor`].
//! * When the server also says when the newest counted row was written (`latest_at`), a channel whose (count, latest_at) is exactly what it was
//!   when this phone last read it is NOT read at all. A bare count cannot say that (read elsewhere, then the same number of new messages),
//!   which is why the old "same count = skip" idea was rejected; the timestamp can.
//! * Muted / mentions-only channels are NOT skipped: a mention in a muted channel still rings (`decide`: alerts = All || ping), and whether a
//!   message mentions you is only known after decrypting it. Preferences cannot shrink a pass without changing what notifies.
//! * Ghost-badge lowering (edit / delete / reaction rows the server counts) is amortised: a channel is judged from its newest page once per
//!   server count (`unread_memo`: raw count -> what a person would call unread); the same raw count again is read with a delta page, and
//!   anything new in it throws the memo away and judges again from the newest page, as before.
//!
//! Single flight: a wake that arrives while a pass is running waits for it and then runs ONE more pass for everything that arrived meanwhile
//! (never zero: a pass that started before the wake's message existed cannot have seen it).

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde_json::Value;

use cl_store::repo;

use crate::engine::Engine;
use crate::Result;

/// A layout older than this is read in full by the foreground (a wake only ever reads it when the counts name an unknown channel).
pub(crate) const LAYOUT_MAX_AGE_MS: i64 = 15 * 60_000;
/// A wake pass trusts a cached member list this long (the foreground and every non-wake read keep the 5-minute rule).
pub(crate) const ROSTER_WAKE_TTL_MS: i64 = 30 * 60_000;
/// The DM read cursors are refreshed in a wake that pulled no DM at most this often (banner take-down only).
// late-notif: a wake pass re-reads the other devices' cursors at least this often even when it pulled nothing, so a read made on another
// device (whose `read_sync` push was lost or throttled) takes this phone's banners down at the very next wake of any kind.
const SEED_EVERY_MS: i64 = 60_000;
/// How long "this API has no cross-server unread" is believed.
const UNREAD_ALL_RECHECK_MS: i64 = 3 * 3_600_000;
/// Servers read at the same time (the global throttle is 300 requests a minute per account).
/// A wake pass pulls a server's pending channel keys at most this often (and only when a pulled message waits for one).
const KEY_PULL_EVERY_MS: i64 = 5 * 60_000;
/// channel-keys-slow: a woken, still-backgrounded phone answers other members' key requests (it used to, from every socket open's
/// `refresh_servers`; bg-wake-4 removed that). Per server at most this often, at most `WAKE_SERVE_MAX_SERVERS` servers per wake
/// (the ones served longest ago, only servers this phone holds a key in), each pass cut off after `WAKE_SERVE_BUDGET`.
pub(crate) const WAKE_SERVE_EVERY_MS: i64 = 10 * 60_000;
pub(crate) const WAKE_SERVE_MAX_SERVERS: usize = 3;
const WAKE_SERVE_BUDGET: Duration = Duration::from_secs(8);
const SCAN_CONCURRENCY: usize = 4;
/// A cursor is placed this far behind the newest row of the page it came from.
const CURSOR_OVERLAP_MS: i64 = 10_000;
const DELTA_ROUNDS: usize = 4;
/// The whole server scan of a pass is not waited on longer than this (each read runs to completion in its own task regardless).
/// A push wake waits at most this long for a pass already in flight.
const PUSH_GATE_WAIT: Duration = Duration::from_millis(1_500);
/// A pass a backgrounded nudge / socket open started is cut off after this long.
const BG_PASS_BUDGET: Duration = Duration::from_secs(20);
const SCAN_BUDGET: Duration = Duration::from_secs(25);
/// The mutes-slot probe of a wake pass gives up after this long (the decision then uses the last known mutes).
const MUTES_WAKE_BUDGET: Duration = Duration::from_secs(3);

/// One channel's line of an unread answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct UnreadRow {
    pub channel_id: String,
    pub count: u32,
    /// When the newest counted row was written (the cross-server endpoint only). Opaque: only ever compared for equality.
    pub latest_at: Option<String>,
}

pub(crate) fn parse_unread_rows(v: &Value) -> Option<Vec<UnreadRow>> {
    Some(v.as_array()?.iter().filter_map(|r| Some(UnreadRow {
        channel_id: r.get("channel_id")?.as_str()?.to_owned(),
        count: r.get("unread_count")?.as_u64()? as u32,
        latest_at: r.get("latest_at").and_then(Value::as_str).map(str::to_owned),
    })).collect())
}

pub(crate) struct Flight { pub(crate) gate: tokio::sync::Mutex<()>, seq: AtomicU64, covered: AtomicU64 }

fn flights() -> &'static Mutex<HashMap<String, Arc<Flight>>> { static F: OnceLock<Mutex<HashMap<String, Arc<Flight>>>> = OnceLock::new(); F.get_or_init(Default::default) }

#[cfg(test)]
pub(crate) fn flight_for_tests(e: &Engine) -> Arc<Flight> { flight_of(e.stamp_key("wake")) }

fn flight_of(key: String) -> Arc<Flight> {
    flights().lock().unwrap_or_else(|e| e.into_inner()).entry(key)
        .or_insert_with(|| Arc::new(Flight { gate: tokio::sync::Mutex::new(()), seq: AtomicU64::new(0), covered: AtomicU64::new(0) })).clone()
}

/// Rows that were NEW (a message from someone else not stored before) in the last newest / after page ingested per channel.
fn revealed_map() -> &'static Mutex<HashMap<String, u32>> { static R: OnceLock<Mutex<HashMap<String, u32>>> = OnceLock::new(); R.get_or_init(Default::default) }
pub(crate) fn note_revealed(cid: &str, n: u32) { let mut m = revealed_map().lock().unwrap_or_else(|e| e.into_inner()); if m.len() > 512 { m.clear(); } m.insert(cid.to_owned(), n); }
fn take_revealed(cid: &str) -> u32 { revealed_map().lock().unwrap_or_else(|e| e.into_inner()).remove(cid).unwrap_or(0) }

/// The newest after-page's rows from others (oldest first: true = a message, false = a reaction / edit / delete the server counts), per channel.
fn delta_tails() -> &'static Mutex<HashMap<String, Vec<bool>>> { static R: OnceLock<Mutex<HashMap<String, Vec<bool>>>> = OnceLock::new(); R.get_or_init(Default::default) }
pub(crate) fn note_delta_tail(cid: &str, tail: Vec<bool>) { let mut m = delta_tails().lock().unwrap_or_else(|e| e.into_inner()); if m.len() > 512 { m.clear(); } m.insert(cid.to_owned(), tail); }
pub(crate) fn take_delta_tail(cid: &str) -> Option<Vec<bool>> { delta_tails().lock().unwrap_or_else(|e| e.into_inner()).remove(cid) }

fn seen_key(cid: &str) -> String { format!("wake_seen:{cid}") }
fn cursor_key(cid: &str) -> String { format!("wake_cur:{cid}") }
fn memo_key(cid: &str) -> String { format!("unread_memo:{cid}") }
const SEEDED_KEY: &str = "wake_seeded_at";
const UNREAD_ALL_KEY: &str = "unread_all_probe";

impl Engine {
    fn meta_num(&self, key: &str) -> Option<i64> { self.with_read(|s| repo::meta_get(s.conn(), key)).ok().flatten().and_then(|v| v.parse().ok()) }
    fn meta_put(&self, key: &str, v: &str) { let _ = self.with_store(|s| repo::meta_set(s.conn(), key, v)); }

    /// A wake push arrived: pull what is waiting (DMs, friend requests, every server's unread channels) into the store. The platform then
    /// reads `take_notifications`. See the module doc for what a pass does and does not read.
    pub async fn on_wake(&self) -> Result<()> {
        // 0xdead10cc: a wake runs inside a window the platform opened (`resume_db` first); refused while the gate is up.
        if self.db_refused() { return Err(crate::SyncError::State("the database is suspended".into())); }
        self.bg_note_wake();
        // late-notif: until this pass (or a refresh after it) reads the other devices' cursors, an old unread message is not announced.
        self.read_state_unverified.store(true, Ordering::SeqCst);
        // item 7: a new pass starts without an answer to "is another device of mine attentive?" (the pull in this pass brings it).
        self.api.clear_attentive_elsewhere();
        self.last_wake_ms.store(cl_net::api::now_ms(), std::sync::atomic::Ordering::SeqCst);
        let r = self.wake_coalesced().await;
        self.bg_flush();
        r
    }

    /// Single flight. A wake numbers itself, waits for its turn, and is satisfied if a pass that BEGAN after it arrived has completed
    /// meanwhile (everything that woke it was committed before the push was sent, so that pass's reads saw it). Otherwise it runs a pass
    /// itself, which then also covers every wake that queued up behind it.
    pub(crate) async fn wake_coalesced(&self) -> Result<()> { self.wake_coalesced_as(true).await }

    /// `from_push`: a push wake (the one a notification waits on). It never waits longer than `PUSH_GATE_WAIT` behind another pass: a pass
    /// that a BACKGROUNDED nudge / socket open started and iOS then suspended mid-flight still holds the gate when the push wakes the
    /// process, and every request it was waiting on is dead (ios-notif-regress). The push then runs its own pass beside it (what it
    /// reads is idempotent; `take_notifications` is serialised, so still one banner). A pass that is NOT from a push is cut off after
    /// `BG_PASS_BUDGET`: its future is dropped, which releases the gate, and a suspended process counts the sleep against it on resume.
    pub(crate) async fn wake_coalesced_as(&self, from_push: bool) -> Result<()> {
        let fl = flight_of(self.stamp_key("wake"));
        let mine = fl.seq.fetch_add(1, Ordering::SeqCst) + 1;
        let turn = if from_push { tokio::time::timeout(PUSH_GATE_WAIT, fl.gate.lock()).await.ok() } else { Some(fl.gate.lock().await) };
        if turn.is_some() && fl.covered.load(Ordering::SeqCst) >= mine { return Ok(()); }
        let began_with = fl.seq.load(Ordering::SeqCst);
        let (r, complete) = if from_push { self.wake_pass().await } else {
            match tokio::time::timeout(BG_PASS_BUDGET, self.wake_pass()).await { Ok(x) => x, Err(_) => (Ok(()), false) }
        };
        // A pass that could not read everything does not vouch for the wakes behind it: each of them tries for itself.
        if complete { fl.covered.fetch_max(began_with, Ordering::SeqCst); }
        drop(turn);
        // After the pass (never delays a banner): the bounded key-serve for other members' open requests.
        if self.backgrounded() && self.is_signed_in() { let e = self.arc(); tokio::spawn(async move { e.wake_serve_keys().await; }); }
        r
    }

    /// The servers whose open key requests a woken background phone looks at now: holds a key in the server, not served within
    /// `WAKE_SERVE_EVERY_MS`, longest-ago first, at most `WAKE_SERVE_MAX_SERVERS`. Marks the ones it returns.
    pub(crate) fn wake_serve_due(&self) -> Vec<String> {
        let now = cl_net::api::now_ms();
        let mut due: Vec<(i64, String)> = Vec::new();
        for sv in self.servers().unwrap_or_default() {
            let last = self.meta_num(&format!("wake_keyserve:{}", sv.server_id)).unwrap_or(0);
            if now - last < WAKE_SERVE_EVERY_MS { continue; }
            let holds = self.server_layout(&sv.server_id).is_some_and(|l| l.channels.iter().any(|c| !self.held_epochs(&c.channel_id).is_empty()));
            if holds { due.push((last, sv.server_id)); }
        }
        due.sort();
        due.truncate(WAKE_SERVE_MAX_SERVERS);
        for (_, sid) in &due { self.meta_put(&format!("wake_keyserve:{sid}"), &now.to_string()); }
        due.into_iter().map(|(_, s)| s).collect()
    }

    pub(crate) async fn wake_serve_keys(&self) {
        for sid in self.wake_serve_due() {
            if !self.backgrounded() { return; }
            let _ = tokio::time::timeout(WAKE_SERVE_BUDGET, self.serve_key_requests_ungated(&sid)).await;
        }
    }

    async fn wake_pass(&self) -> (Result<()>, bool) {
        // late-notif: first, tell the server what this phone read while it could not (so the user's other devices are right too).
        self.flush_pending_reads().await;
        let dms = async {
            let drained = self.drain().await;
            let pulled = drained.as_ref().map(|d| d.fetched > 0).unwrap_or(false);
            let seeded = if pulled || self.seed_due() { let ok = self.seed_read_states().await; if ok { self.meta_put(SEEDED_KEY, &cl_net::api::now_ms().to_string()); } ok } else { self.read_state_unverified.store(false, Ordering::SeqCst); true };
            (drained, seeded)
        };
        let scan = async { tokio::time::timeout(SCAN_BUDGET, self.wake_scan_servers()).await.unwrap_or(false) };
        // A mute set on another device must be honoured by THIS decision, with the app closed (docs/specs/mute-sync.md): probe the
        // `mutes` slot's revision (one small DB-only request; the blob only when it changed) alongside the other reads, so it adds no
        // latency of its own. Bounded: a slow or failing probe never delays a notification, the pass decides with the last known set.
        let mutes = async { let _ = tokio::time::timeout(MUTES_WAKE_BUDGET, self.run_own_slot(crate::own_sync::OwnSlot::Mutes, false)).await; };
        // A friend request wakes the device with the same generic push: look for new ones.
        let ((drained, seeded), scan_ok, _friends, _) = tokio::join!(dms, scan, self.refresh_friends(), mutes);
        let ok = seeded && scan_ok;
        self.read_state_ok.store(ok, Ordering::SeqCst);
        self.notify_hold_until.store(0, Ordering::SeqCst);
        let complete = ok && drained.is_ok();
        (drained.map(|_| ()), complete)
    }

    fn seed_due(&self) -> bool { self.meta_num(SEEDED_KEY).is_none_or(|t| cl_net::api::now_ms() - t >= SEED_EVERY_MS) }

    // ── servers ────────────────────────────────────────────────────────────────────────

    /// Whether to try the cross-server unread: yes unless a probe said 404 in the last day.
    fn unread_all_supported(&self) -> bool {
        match self.with_read(|s| repo::meta_get(s.conn(), UNREAD_ALL_KEY)).ok().flatten() {
            Some(v) if v.starts_with("no:") => v[3..].parse::<i64>().map_or(true, |t| cl_net::api::now_ms() - t >= UNREAD_ALL_RECHECK_MS),
            _ => true,
        }
    }

    /// `GET /unread?include_system=1`: every server's counts in one request. `None` = not available this time (a missing route is remembered;
    /// any other failure just falls back to per-server reads for this pass).
    async fn fetch_unread_all(&self, expected_servers: usize) -> Option<HashMap<String, Vec<UnreadRow>>> {
        match self.api.request::<Value>(cl_net::reqwest::Method::GET, "/unread?include_system=1", None::<&()>, true).await {
            Ok(v) => {
                let servers = v.as_array()?;
                let map: HashMap<String, Vec<UnreadRow>> = servers.iter().filter_map(|s| Some((s.get("server_id")?.as_str()?.to_owned(), parse_unread_rows(s.get("channels")?)?))).collect();
                // An answer that names none of the servers this phone is in is not this endpoint (a proxy's empty 200): do not ask again today.
                if map.is_empty() && expected_servers > 0 { self.meta_put(UNREAD_ALL_KEY, &format!("no:{}", cl_net::api::now_ms())); return None; }
                self.meta_put(UNREAD_ALL_KEY, "yes");
                Some(map)
            }
            Err(e) if matches!(e.status(), Some(404 | 405)) => { self.meta_put(UNREAD_ALL_KEY, &format!("no:{}", cl_net::api::now_ms())); None }
            Err(_) => None,
        }
    }

    pub(crate) async fn wake_scan_servers(&self) -> bool {
        let servers = self.servers().unwrap_or_default();
        if servers.is_empty() { return true; }
        let all = if self.unread_all_supported() { self.fetch_unread_all(servers.len()).await } else { None };
        let sem = Arc::new(tokio::sync::Semaphore::new(SCAN_CONCURRENCY));
        let tasks: Vec<_> = servers.into_iter().map(|sv| {
            let (e, sem) = (self.arc(), sem.clone());
            // A server the cross-server answer omitted (it could not be computed there) is asked for itself.
            let pre = all.as_ref().and_then(|a| a.get(&sv.server_id).cloned());
            tokio::spawn(async move { let _permit = sem.acquire().await.ok(); e.wake_scan_server(&sv.server_id, pre).await })
        }).collect();
        let mut ok = true;
        for t in tasks { ok &= t.await.unwrap_or(false); }
        ok
    }

    /// One server: its counts, then the channels that may have something new. True when the server was read completely.
    async fn wake_scan_server(&self, server_id: &str, pre: Option<Vec<UnreadRow>>) -> bool {
        let rows = match pre {
            Some(r) => r,
            None => match self.server_unread_rows(server_id).await {
                Some(r) => r,
                None => { crate::diagnostics::record_delivery("unread_fetch", "wake: the server's unread counts could not be read"); return false; }
            },
        };
        // The cached layout carries the counts the app shows and the channel names / kinds a banner needs. Only a channel it does not
        // know (created or shown to us while we were away) or an unreadable cache makes a wake read it.
        if !self.apply_unread_rows(server_id, &rows) {
            self.flag_layout_changed(server_id);
            if self.refresh_server_layout_opts(server_id, false).await.is_err() {
                crate::diagnostics::record_delivery("unread_fetch", "wake: the channel list could not be read");
                return false;
            }
        }
        let Some(layout) = self.server_layout(server_id) else { return false };
        let text: std::collections::HashSet<&str> = layout.channels.iter().filter(|c| c.kind == "text").map(|c| c.channel_id.as_str()).collect();
        let counted: Vec<&UnreadRow> = rows.iter().filter(|r| r.count > 0 && text.contains(r.channel_id.as_str())).collect();
        // A channel that reads zero forgets its memo: the next message at any count is read.
        for r in rows.iter().filter(|r| r.count == 0) {
            if self.with_read(|s| repo::meta_get(s.conn(), &seen_key(&r.channel_id))).ok().flatten().is_some() { self.meta_put(&seen_key(&r.channel_id), ""); }
        }
        if counted.is_empty() { return true; }
        // The server's own proof of "nothing new since you read it": same count AND the same newest counted row as when this phone last read it.
        let todo: Vec<(String, u32)> = counted.into_iter().filter(|r| {
            let proven = match (&r.latest_at, self.wake_seen(&r.channel_id)) { (Some(l), Some((n, seen_l))) => n == r.count && &seen_l == l, _ => false };
            !proven
        }).map(|r| (r.channel_id.clone(), r.count)).collect();
        if todo.is_empty() { return true; }
        // Names and role pings for the banner. A cached roster is good for 30 minutes in a wake pass (a quiet server costs nothing).
        let _ = tokio::time::timeout(Duration::from_secs(4), self.refresh_roster_within(server_id, ROSTER_WAKE_TTL_MS)).await;
        // The same reconcile the foreground uses, in its cheap form: a channel verified at exactly this count is read with a delta page.
        let failed = self.reconcile_server_unread(server_id, &todo).await;
        for (cid, n) in &todo {
            if failed.contains(cid) { continue; }
            let latest = rows.iter().find(|r| &r.channel_id == cid).and_then(|r| r.latest_at.clone());
            self.note_wake_seen(cid, *n, latest.as_deref());
        }
        // bg-wake-4: keys on demand. A message that arrived for a channel whose key this phone lacks is stored as a "waiting for key" row and
        // never rings; the key may already be waiting on the server (distributed while we were away). Only for a server that had something new
        // AND shows such a row, at most once per 5 min per server: ONE `channel-keys/pending` pull, then the waiting rows are re-read.
        let waiting: Vec<String> = todo.iter().filter(|(cid, _)| !failed.contains(cid) && self.channel_waits_for_key(cid)).map(|(c, _)| c.clone()).collect();
        if !waiting.is_empty() && self.key_pull_due(server_id) {
            if self.pull_channel_keys_ungated(server_id).await.is_ok() { for cid in &waiting { let _ = self.heal_channel_placeholders(server_id, cid).await; } }
        }
        failed.is_empty()
    }

    fn channel_waits_for_key(&self, cid: &str) -> bool {
        self.with_read(|s| repo::messages_before(s.conn(), cid, None, 5)).unwrap_or_default().iter().any(|m| m.placeholder && m.content_json.contains("waiting_key"))
    }

    fn key_pull_due(&self, server_id: &str) -> bool {
        let key = format!("wake_keypull:{server_id}");
        let now = cl_net::api::now_ms();
        if self.meta_num(&key).is_some_and(|t| now - t < KEY_PULL_EVERY_MS) { return false; }
        self.meta_put(&key, &now.to_string());
        true
    }

    // ── memo of what was last read ─────────────────────────────────────────────────────

    fn wake_seen(&self, cid: &str) -> Option<(u32, String)> {
        let v = self.with_read(|s| repo::meta_get(s.conn(), &seen_key(cid))).ok().flatten()?;
        let (n, l) = v.split_once('|')?;
        Some((n.parse().ok()?, l.to_owned()))
    }

    /// Remember (count, latest_at) as of this read. Only when the server supplied `latest_at`: without it there is no proof to compare against.
    fn note_wake_seen(&self, cid: &str, n: u32, latest: Option<&str>) {
        if let Some(l) = latest { self.meta_put(&seen_key(cid), &format!("{n}|{l}")); }
    }

    // ── delta page ─────────────────────────────────────────────────────────────────────

    /// The row after which this channel's next read starts (see [`Engine::set_wake_cursor`]).
    pub(crate) fn wake_cursor(&self, cid: &str) -> Option<crate::history_cov::Bound> {
        let v = self.with_read(|s| repo::meta_get(s.conn(), &cursor_key(cid))).ok().flatten()?;
        let (id, ts) = v.rsplit_once('|')?;
        Some(crate::history_cov::Bound { id: id.to_owned(), ts: ts.parse().ok()? })
    }

    /// Called at the END of a newest / after page's ingest with the rows that page returned (id, server time). Everything newer than the
    /// cursor has not been read as part of a complete page; the cursor sits CURSOR_OVERLAP_MS behind the newest row so a row that committed
    /// late (created_at earlier than a row already returned) is read again, never skipped. No row old enough = the cursor is not moved.
    pub(crate) fn set_wake_cursor(&self, cid: &str, rows: &[crate::history_cov::RowRef]) {
        let Some(newest) = rows.iter().map(|r| r.ts).max() else { return };
        let old = self.wake_cursor(cid);
        let candidate = rows.iter().filter(|r| r.ts <= newest - CURSOR_OVERLAP_MS).max_by_key(|r| r.ts);
        if let Some(c) = candidate {
            if old.as_ref().is_none_or(|o| c.ts >= o.ts) { self.meta_put(&cursor_key(cid), &format!("{}|{}", c.id, c.ts)); }
        }
    }

    /// The rows written after the channel's cursor; the newest page when there is no cursor (which also sets one) or the server refuses it
    /// (a cursor row that no longer exists); a full delta page continues from where it ended.
    pub(crate) async fn pull_channel_delta(&self, server_id: &str, channel_id: &str) -> Result<(u32, u32, bool)> {
        use crate::history_cov::{Page, HISTORY_PAGE_SIZE};
        let mut total = 0u32;
        let mut revealed = 0u32;
        for round in 0..DELTA_ROUNDS {
            let Some(b) = self.wake_cursor(channel_id) else { let n = self.sync_channel(server_id, channel_id, None).await?; return Ok((total + n, revealed + take_revealed(channel_id), false)) };
            match self.sync_channel_page(server_id, channel_id, Page::After(b.clone())).await {
                Ok(n) => {
                    total += n;
                    revealed += take_revealed(channel_id);
                    if (n as usize) < HISTORY_PAGE_SIZE { return Ok((total, revealed, round == 0)); }
                    if self.wake_cursor(channel_id).as_ref() == Some(&b) { break; } // a full page that moved nothing: use the newest page
                }
                Err(crate::SyncError::Net(e)) if matches!(e.status(), Some(400 | 404 | 410)) => { self.meta_put(&cursor_key(channel_id), ""); break; }
                Err(e) => return Err(e),
            }
        }
        let n = self.sync_channel(server_id, channel_id, None).await?;
        Ok((total + n, revealed + take_revealed(channel_id), false))
    }

    // ── what a person would call unread, per raw server count ──────────────────────────

    /// `(raw, real)`: the server counted `raw` rows from others; once judged from the newest page, `real` of them are messages.
    pub(crate) fn lowered_memo(&self, cid: &str) -> Option<(u32, u32)> {
        let v = self.with_read(|s| repo::meta_get(s.conn(), &memo_key(cid))).ok().flatten()?;
        let (a, b) = v.split_once('|')?;
        Some((a.parse().ok()?, b.parse().ok()?))
    }
    pub(crate) fn note_lowered_memo(&self, cid: &str, raw: u32, real: u32) { self.meta_put(&memo_key(cid), &format!("{raw}|{}", real.min(raw))); }
    pub(crate) fn drop_lowered_memo(&self, cid: &str) { if self.lowered_memo(cid).is_some() { self.meta_put(&memo_key(cid), ""); } }
    pub(crate) fn memo_matches(&self, cid: &str, raw: u32) -> bool { self.lowered_memo(cid).is_some_and(|(r, _)| r == raw) }
    /// The count to show for a channel the server counts `raw` for: what was judged for exactly that count, else the raw count (a count that
    /// FELL drops the judgement so it can never come back for a coincidentally equal number later; one that GREW keeps it for the incremental judgement).
    pub(crate) fn memo_count(&self, cid: &str, raw: u32) -> u32 {
        match self.lowered_memo(cid) {
            Some((r, real)) if r == raw => real.min(raw),
            // the count fell (something was read elsewhere): the judgement is about rows that are no longer all counted
            Some((r, _)) if raw < r => { self.drop_lowered_memo(cid); raw }
            // the count grew: kept, the reconcile judges only the new rows from it (and replaces or drops it)
            Some(_) => raw,
            None => raw,
        }
    }

    fn flag_layout_changed(&self, server_id: &str) { self.meta_put(&format!("layout_flag:{server_id}"), "1"); }
}
