//! Belt and braces for channel delivery (channel-delivery-2). The live `channel:message_new` frame, the (re)connect layout read
//! and the foreground sweep each cover one way a message reaches the phone; every one of them is a TRIGGER that can be missed
//! (the socket reset or sat half-open, the first request after a network change failed on DNS, the process was frozen) and none
//! of them was retried. This pass compares the SERVER's per-channel unread state with what this phone holds, for every channel of
//! every server, and pulls whatever is behind — with one cheap request per server (`GET /servers/:id/unread`, the same call
//! desktop's reconcile makes) and a page read only for a channel that is actually behind.
//!
//! Triggers: the socket (re)opened, the app came to the foreground, the network came back, and a slow tick while the app is open
//! (`conv_state::reconcile_poll`). A failed request leaves a `delivery_gap` / `unread_fetch` line and is retried on the next trigger
//! (a failed pass also schedules one short retry, so a DNS blip right after a reconnect does not wait for the slow tick).
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use cl_store::repo;

use crate::engine::Engine;

/// How a pass ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PassEnd { Done, Failed, Held }

/// One server's share of a pass.
enum Step { Pulled(u32), Failed, NotTried }

fn retries() -> &'static Mutex<std::collections::HashSet<String>> { static R: OnceLock<Mutex<std::collections::HashSet<String>>> = OnceLock::new(); R.get_or_init(Default::default) }

/// A failed pass is retried once after this long (and never before the shared cool-down ends).
const RETRY_MS: u64 = 6_000;
/// Servers read at the same time (the global throttle is 300 requests a minute per account).
const SERVER_CONCURRENCY: usize = 3;

fn running() -> &'static Mutex<HashMap<String, i64>> { static R: OnceLock<Mutex<HashMap<String, i64>>> = OnceLock::new(); R.get_or_init(Default::default) }

struct Flight(String);
impl Flight {
    fn begin(key: String, now: i64) -> Option<Flight> {
        let mut r = running().lock().unwrap_or_else(|e| e.into_inner());
        // A pass that never finished (a request hung past its timeouts) does not block the next one forever.
        if r.get(&key).is_some_and(|t| now - *t < 120_000) { return None; }
        r.insert(key.clone(), now);
        Some(Flight(key))
    }
}
impl Drop for Flight {
    fn drop(&mut self) { running().lock().unwrap_or_else(|e| e.into_inner()).remove(&self.0); }
}

fn recon_key(channel_id: &str) -> String { format!("delivery_recon:{channel_id}") }

/// What a server channel needs from a pass: pulled when the server counts MORE than this phone shows (the message was missed), or
/// counts something this phone has not read a page for at that number yet (the page never came, or came before the count moved).
pub(crate) fn needs_pull(server_count: u32, local_unread: u32, last_pulled_at_count: Option<u32>) -> bool {
    server_count > 0 && (server_count > local_unread || last_pulled_at_count != Some(server_count))
}

impl Engine {
    /// A page for this channel was read while the server counted `n`: do not read it again at the same number.
    pub(crate) fn note_pulled(&self, channel_id: &str, n: u32) {
        let _ = self.with_store(|s| repo::meta_set(s.conn(), &recon_key(channel_id), &n.to_string()));
    }

    /// One pass. `reason`: "open" | "foreground" | "network" | "tick" | "retry". Returns how many channels were pulled.
    pub async fn reconcile_delivery(&self, reason: &str) -> u32 {
        let (pulled, end) = self.reconcile_pass(reason).await;
        // A pass that could not finish (or never started: the shared cool-down is holding the key / count passes off) is retried ONCE,
        // after the block and a jitter, however many triggers failed meanwhile. A retry that actually tried and failed again is not
        // retried further (the next trigger is): only a retry that found the block still running waits for it.
        if matches!(end, PassEnd::Failed | PassEnd::Held) && (reason != "retry" || end == PassEnd::Held) { self.schedule_reconcile_retry(); }
        pulled
    }

    fn schedule_reconcile_retry(&self) {
        let key = self.stamp_key("delivery_retry");
        if !retries().lock().unwrap_or_else(|e| e.into_inner()).insert(key.clone()) { return; }
        let e = self.arc();
        let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos() as u64).unwrap_or(0);
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(e.follow_up_wait_ms(RETRY_MS + seed % 1_000))).await;
            retries().lock().unwrap_or_else(|x| x.into_inner()).remove(&key);
            e.reconcile_delivery("retry").await;
        });
    }

    /// (channels pulled, how the pass ended).
    async fn reconcile_pass(&self, reason: &str) -> (u32, PassEnd) {
        if !self.is_signed_in() { return (0, PassEnd::Done) }
        let Some(_flight) = Flight::begin(self.stamp_key("delivery"), cl_net::api::now_ms()) else { return (0, PassEnd::Done) };
        // The server (or the link) just said "not now" to a key / count request: asking again is the burst the owner's log shows.
        if self.cooldown_remaining_ms() > 0 { return (0, PassEnd::Held) }
        // The server list itself may have grown (joined on another device); the slow tick leaves it alone.
        if reason != "tick" { let _ = tokio::time::timeout(std::time::Duration::from_secs(8), self.refresh_servers()).await; }
        let servers = self.servers().unwrap_or_default();
        let total = servers.len();
        let sem = std::sync::Arc::new(tokio::sync::Semaphore::new(SERVER_CONCURRENCY));
        let tasks: Vec<_> = servers.into_iter().map(|sv| {
            let (e, sem, reason) = (self.arc(), sem.clone(), reason.to_owned());
            tokio::spawn(async move {
                let _permit = sem.acquire().await.ok();
                // A server before this one already failed (the same 429, or no link): the rest would fail the same way, instantly,
                // one request and one log line each (24 inside 20 ms in the log). Not tried; the one retry covers them.
                if e.cooldown_remaining_ms() > 0 { return Step::NotTried }
                e.reconcile_server_delivery(&sv.server_id, &reason).await
            })
        }).collect();
        let (mut pulled, mut failed, mut not_tried) = (0u32, 0usize, 0usize);
        for t in tasks {
            match t.await { Ok(Step::Pulled(n)) => pulled += n, Ok(Step::NotTried) => not_tried += 1, _ => failed += 1 }
        }
        if failed + not_tried == 0 { return (pulled, PassEnd::Done) }
        // ONE line for the pass, not one per server.
        crate::diagnostics::record_delivery("unread_fetch", &format!("{reason}: the server's unread counts could not be read ({failed} of {total} servers failed, {not_tried} not tried); will retry"));
        (pulled, PassEnd::Failed)
    }

    /// `Failed` = the server's counts (or the channel list they named) could not be read; `Pulled(n)` = channels pulled.
    async fn reconcile_server_delivery(&self, server_id: &str, reason: &str) -> Step {
        let Some(counts) = self.server_unread_counts(server_id).await else { return Step::Failed };
        // A channel this phone's cached layout does not know (created or shown to us while away) has nowhere to hold a count.
        let known = |l: &Option<crate::servers::ServerLayout>, cid: &str| l.as_ref().is_some_and(|l| l.channels.iter().any(|c| c.channel_id == cid));
        let mut layout = self.server_layout(server_id);
        if counts.keys().any(|cid| !known(&layout, cid)) {
            if let Err(e) = self.refresh_server_layout(server_id).await {
                if let crate::SyncError::Net(ne) = &e { self.cooldown_note_error(ne); }
                return Step::Failed;
            }
            layout = self.server_layout(server_id);
        }
        let Some(layout) = layout else { return Step::Failed };
        let mut behind: Vec<(String, u32)> = Vec::new();
        for c in layout.channels.iter().filter(|c| c.kind == "text") {
            let n = counts.get(&c.channel_id).copied().unwrap_or(0);
            let last = self.with_read(|s| repo::meta_get(s.conn(), &recon_key(&c.channel_id))).ok().flatten().and_then(|v| v.parse::<u32>().ok());
            if n == 0 {
                // Nothing counted: forget the memo, so the next message at the same number is pulled again.
                if last.is_some() { let _ = self.with_store(|s| repo::meta_set(s.conn(), &recon_key(&c.channel_id), "0")); }
                continue;
            }
            // bg-wake-4: what this phone shows can be LOWER than the server's raw count on purpose: rows the server counts but a person would not
            // (a reaction, an edit, a delete) were judged once for exactly this count (`unread_memo`). That is not a missed message: it used to be
            // logged as a delivery_gap and the badge was raised back to the raw count on every nudge (and the channel pulled again).
            let shown = if self.memo_matches(&c.channel_id, n) { n } else { c.unread };
            if !needs_pull(n, shown, last) { continue; }
            if n > shown {
                crate::diagnostics::record_delivery("delivery_gap", &format!("{reason}: the server counted {n} new message(s) in a channel but this phone showed {}; pulling it without opening it", c.unread));
                self.patch_channel_unread_floor(server_id, &c.channel_id, n);
            }
            behind.push((c.channel_id.clone(), n));
        }
        if behind.is_empty() { return Step::Pulled(0); }
        let pulled = behind.len().min(crate::server_ext::RECONCILE_MAX_CHANNELS) as u32;
        // Page + lower-to-what-the-page-holds + mentions, one channel at a time (the existing reconcile).
        self.reconcile_server_unread(server_id, &behind).await;
        Step::Pulled(pulled)
    }
}

#[cfg(test)]
pub(crate) fn tests_servers_in_flight() -> usize { SERVER_CONCURRENCY }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_channel_is_pulled_when_the_server_counts_more_or_the_page_was_never_read_at_that_count() {
        assert!(!needs_pull(0, 0, None), "nothing counted: nothing to pull");
        assert!(needs_pull(2, 0, None), "counted, never pulled");
        assert!(needs_pull(2, 2, None), "the badge matches but no page was read for it (the page request failed)");
        assert!(!needs_pull(2, 2, Some(2)), "pulled at this count already: not again every tick");
        assert!(needs_pull(3, 2, Some(2)), "a new message since the last pull");
        assert!(needs_pull(2, 1, Some(2)), "the server counts more than the phone shows even though a page was read at this number");
        assert!(!needs_pull(2, 2, Some(2)));
    }

    #[test]
    fn a_pass_in_flight_blocks_a_second_one_but_not_forever() {
        let a = Flight::begin("k1".into(), 1_000).expect("first");
        assert!(Flight::begin("k1".into(), 2_000).is_none(), "one at a time");
        let b = Flight::begin("k1".into(), 1_000 + 121_000);
        assert!(b.is_some(), "a pass that never finished does not block for good");
        drop(a);
        drop(b);
        assert!(Flight::begin("k1".into(), 200_000).is_some(), "freed when the pass ends");
    }
}
